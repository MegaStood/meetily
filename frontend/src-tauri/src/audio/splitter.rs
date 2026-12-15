//! Cutting a decoded recording into the pieces that are sent to the
//! transcription engine. Shared by file import and re-transcription.
//!
//! Two paths sit behind one interface:
//!
//! - Without a splitter setting the pieces are what Meetily has always
//!   produced: padded VAD segments, with anything over 25 s cut at its
//!   quietest point.
//! - With a [`SplitterConfig`] a `memo-core` planner decides the cuts. The
//!   VAD then only reports where the pauses are, and the pieces are sliced
//!   from the full recording.
//!
//! Everything here is plain data in, plain data out, so it is unit tested
//! without a model or an audio device.

use anyhow::{anyhow, Result};
use log::info;
use memo_core::assemble::TranscriptAssembler;
use memo_core::chunking::{plan_chunks, Chunk, Ms, Seam, SpeechSpan};
use memo_core::speakers::{plan_chunks_by_speaker, LabelledChunk, SpeakerTurn, TurnConfig};

pub use memo_core::chunking::SplitterConfig;

use super::batch_engine::BatchEngine;
use super::common::split_segment_at_silence;
use super::quiet_moments::{split_at_quiet_moments, QuietConfig};
use super::speech_coverage::frame_levels_db;
use super::vad::{SpeechSegment, VadTuning};

/// Sample rate of the audio handed to the VAD and the engines.
const SAMPLE_RATE: u32 = 16_000;

/// Longest segment the original path sends to an engine in one go.
const LEGACY_MAX_SEGMENT_SAMPLES: usize = 25 * SAMPLE_RATE as usize;

/// Shortest pause the VAD is asked to report to a planner. Below this,
/// ordinary gaps between syllables would be reported as pauses.
const MIN_PLANNER_PAUSE_MS: Ms = 100;

/// Confidence recorded for planned pieces, the value the VAD reports for a
/// segment it closed normally.
const PLANNED_PIECE_CONFIDENCE: f32 = 0.9;

/// One piece of audio to transcribe, and how it begins relative to the piece
/// before it.
#[derive(Debug, Clone)]
pub(crate) struct Piece {
    pub audio: SpeechSegment,
    pub seam: Seam,
    /// Speaker number (1, 2, ...) when speaker labels are being made.
    pub speaker: Option<u32>,
}

/// One finished transcript row.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TranscriptRow {
    pub text: String,
    pub start_ms: f64,
    pub end_ms: f64,
    /// "Speaker 1", "Speaker 2", ... when speaker labels were made.
    pub speaker: Option<String>,
}

/// The name a speaker gets until the user renames them.
pub(crate) fn speaker_label(number: u32) -> String {
    format!("Speaker {number}")
}

/// Speaker labels need the pieces cut at changes of speaker, which only a
/// planner does. When labels are wanted and no splitting setting was given,
/// the default planner is used.
pub(crate) fn splitter_for_speakers(
    requested: Option<SplitterConfig>,
    speaker_labels: bool,
) -> Option<SplitterConfig> {
    match requested {
        None if speaker_labels => Some(SplitterConfig::default()),
        other => other,
    }
}

/// Checks a requested splitter setting and fits it to the engine.
///
/// `None` stays `None`: the original path needs no settings.
pub(crate) fn resolve_for_engine(
    requested: Option<SplitterConfig>,
    engine: BatchEngine,
) -> Result<Option<SplitterConfig>> {
    let Some(requested) = requested else {
        return Ok(None);
    };

    let resolved = match engine.max_piece_ms() {
        Some(limit_ms) => requested.limited_to(limit_ms),
        None => requested.clone(),
    };
    // Building the planner validates the settings.
    resolved
        .planner()
        .map_err(|e| anyhow!("Audio splitting settings cannot be used: {}", e))?;

    if resolved != requested {
        info!(
            "Splitter: pieces limited to {:.0}s for this engine (requested up to {:.0}s)",
            resolved.max_chunk_ms() as f64 / 1000.0,
            requested.max_chunk_ms() as f64 / 1000.0
        );
    }
    Ok(Some(resolved))
}

/// How the VAD should shape its segments for this run.
///
/// `original_redemption_ms` is the silence that ends a segment on the
/// caller's original path.
pub(crate) fn vad_tuning(
    splitter: Option<&SplitterConfig>,
    original_redemption_ms: u32,
) -> VadTuning {
    match splitter {
        None => VadTuning::padded(original_redemption_ms),
        // A planner wants the bare speech boundaries and every pause it can
        // use. It adds its own padding where it cuts.
        Some(config) => VadTuning::unpadded(config.min_pause_ms().max(MIN_PLANNER_PAUSE_MS) as u32),
    }
}

/// Turns the VAD result into the pieces to transcribe, in order.
///
/// `audio` is the full recording the VAD ran on (16 kHz mono). `turns` are
/// the speaker turns, numbered from 1, when speaker labels are being made;
/// they need a splitter setting (see [`splitter_for_speakers`]).
pub(crate) fn plan_pieces(
    splitter: Option<&SplitterConfig>,
    vad_segments: Vec<SpeechSegment>,
    audio: &[f32],
    turns: Option<&[SpeakerTurn]>,
) -> Result<Vec<Piece>> {
    let pieces = match splitter {
        None => legacy_pieces(vad_segments),
        Some(config) => planned_pieces(config, &vad_segments, audio, turns)?,
    };
    log_plan(splitter, &pieces);
    Ok(pieces)
}

/// The original behaviour: every VAD segment is a piece, and segments over
/// 25 s are split at their quietest point.
fn legacy_pieces(vad_segments: Vec<SpeechSegment>) -> Vec<Piece> {
    let mut audio_pieces: Vec<SpeechSegment> = Vec::with_capacity(vad_segments.len());
    for segment in vad_segments {
        if segment.samples.len() > LEGACY_MAX_SEGMENT_SAMPLES {
            audio_pieces.extend(split_segment_at_silence(
                &segment,
                LEGACY_MAX_SEGMENT_SAMPLES,
            ));
        } else {
            audio_pieces.push(segment);
        }
    }

    let mut previous_end_ms: Option<f64> = None;
    audio_pieces
        .into_iter()
        .map(|audio| {
            // These pieces never share audio, which is all a seam has to say
            // about them.
            let seam = match previous_end_ms {
                None => Seam::Start,
                Some(end_ms) => Seam::Pause {
                    gap_ms: (audio.start_timestamp_ms - end_ms).max(0.0).round() as Ms,
                },
            };
            previous_end_ms = Some(audio.end_timestamp_ms);
            Piece {
                audio,
                seam,
                speaker: None,
            }
        })
        .collect()
}

/// Lets a `memo-core` planner cut the recording and slices the pieces out
/// of it.
fn planned_pieces(
    config: &SplitterConfig,
    vad_segments: &[SpeechSegment],
    audio: &[f32],
    turns: Option<&[SpeakerTurn]>,
) -> Result<Vec<Piece>> {
    // Not every planner looks at the speech, but without any there is
    // nothing to transcribe.
    if vad_segments.is_empty() {
        return Ok(Vec::new());
    }

    let speech: Vec<SpeechSpan> = vad_segments
        .iter()
        .map(|s| {
            SpeechSpan::new(
                s.start_timestamp_ms.max(0.0).round() as Ms,
                s.end_timestamp_ms.max(0.0).round() as Ms,
            )
        })
        .collect();
    let total_ms = audio.len() as Ms * 1000 / Ms::from(SAMPLE_RATE);

    let plan = |speech: &[SpeechSpan]| plan_labelled(config, speech, turns, total_ms);
    let mut chunks = plan(&speech)?;

    // An overlap makes the engine transcribe the shared seconds twice, and
    // the repeat is only removed when both texts spell it alike. Where the
    // detected speech offers no pause, a quiet moment in the audio is a
    // better place to cut.
    let overlaps = count_overlaps(&chunks);
    if overlaps > 0 {
        let refined =
            split_at_quiet_moments(&speech, &frame_levels_db(audio), &QuietConfig::default());
        if refined.len() > speech.len() {
            let replanned = plan(&refined)?;
            let remaining = count_overlaps(&replanned);
            info!(
                "Splitter: {} overlapped seams without quiet moments, {} with them",
                overlaps, remaining
            );
            if remaining <= overlaps {
                chunks = replanned;
            }
        }
    }

    Ok(chunks
        .iter()
        .map(|labelled| Piece {
            audio: slice_chunk(&labelled.chunk, audio),
            seam: labelled.chunk.seam,
            speaker: labelled.speaker,
        })
        .collect())
}

/// Plans the chunks, one region per speaker turn when there are turns.
fn plan_labelled(
    config: &SplitterConfig,
    speech: &[SpeechSpan],
    turns: Option<&[SpeakerTurn]>,
    total_ms: Ms,
) -> Result<Vec<LabelledChunk>> {
    let unusable = |e| anyhow!("Audio splitting settings cannot be used: {}", e);
    Ok(match turns {
        Some(turns) => {
            plan_chunks_by_speaker(config, speech, turns, total_ms, &TurnConfig::default())
                .map_err(unusable)?
        }
        None => plan_chunks(config, speech, total_ms)
            .map_err(unusable)?
            .into_iter()
            .map(|chunk| LabelledChunk {
                chunk,
                speaker: None,
            })
            .collect(),
    })
}

fn count_overlaps(chunks: &[LabelledChunk]) -> usize {
    chunks
        .iter()
        .filter(|c| matches!(c.chunk.seam, Seam::Overlap { .. }))
        .count()
}

fn slice_chunk(chunk: &Chunk, audio: &[f32]) -> SpeechSegment {
    let range = chunk.sample_range(SAMPLE_RATE);
    let end = range.end.min(audio.len());
    let start = range.start.min(end);
    SpeechSegment {
        samples: audio[start..end].to_vec(),
        start_timestamp_ms: chunk.start_ms as f64,
        end_timestamp_ms: chunk.end_ms as f64,
        confidence: PLANNED_PIECE_CONFIDENCE,
    }
}

/// One summary line per run. Individual pieces are not logged.
fn log_plan(splitter: Option<&SplitterConfig>, pieces: &[Piece]) {
    let count = |wanted: fn(&Seam) -> bool| pieces.iter().filter(|p| wanted(&p.seam)).count();
    let audio_s: f64 = pieces
        .iter()
        .map(|p| p.audio.samples.len() as f64 / f64::from(SAMPLE_RATE))
        .sum();
    let longest_s = pieces
        .iter()
        .map(|p| p.audio.samples.len() as f64 / f64::from(SAMPLE_RATE))
        .fold(0.0, f64::max);
    info!(
        "Splitter ({}): {} pieces, {:.1}s of audio, longest {:.1}s, {} overlapped seams, {} hard cuts",
        match splitter {
            None => "original".to_string(),
            Some(config) => format!("{:?}", config.mode),
        },
        pieces.len(),
        audio_s,
        longest_s,
        count(|s| matches!(s, Seam::Overlap { .. })),
        count(|s| matches!(s, Seam::HardCut)),
    );
}

/// Collects the text of each piece and produces the transcript rows as
/// `(text, start_ms, end_ms)`, with words that two overlapped pieces both
/// contain kept once.
pub(crate) struct TranscriptCollector {
    assembler: TranscriptAssembler<(f64, f64, Option<u32>)>,
}

impl TranscriptCollector {
    pub(crate) fn new() -> Self {
        Self {
            assembler: TranscriptAssembler::default(),
        }
    }

    /// Adds the engine's text for `piece`. Pieces must be added in order,
    /// including those that were skipped or came back empty (pass `""`).
    pub(crate) fn push(&mut self, piece: &Piece, text: &str) {
        self.assembler.push(
            piece.seam,
            text,
            (
                piece.audio.start_timestamp_ms,
                piece.audio.end_timestamp_ms,
                piece.speaker,
            ),
        );
    }

    pub(crate) fn finish(self) -> Vec<TranscriptRow> {
        let stats = self.assembler.stats();
        if stats.overlaps_matched + stats.overlaps_unmatched > 0 {
            info!(
                "Splitter: repeated words removed at {} overlapped seams, not found at {}",
                stats.overlaps_matched, stats.overlaps_unmatched
            );
        }
        self.assembler
            .into_rows()
            .into_iter()
            .map(|row| TranscriptRow {
                text: row.text,
                start_ms: row.tag.0,
                end_ms: row.tag.1,
                speaker: row.tag.2.map(speaker_label),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use memo_core::chunking::SplitMode;

    const RATE: usize = SAMPLE_RATE as usize;

    /// A recording whose every sample holds its own index, so a slice shows
    /// where it was taken from. (f32 is exact for indices up to 2^24, about
    /// 17 minutes at 16 kHz.)
    fn ramp(seconds: usize) -> Vec<f32> {
        (0..seconds * RATE).map(|i| i as f32).collect()
    }

    /// A VAD segment as the unpadded tuning reports it: bare boundaries.
    fn span(start_ms: u64, end_ms: u64) -> SpeechSegment {
        SpeechSegment {
            samples: Vec::new(),
            start_timestamp_ms: start_ms as f64,
            end_timestamp_ms: end_ms as f64,
            confidence: 0.9,
        }
    }

    /// A VAD segment as the padded tuning reports it: it carries its audio.
    fn padded_segment(start_ms: u64, end_ms: u64, sample: f32) -> SpeechSegment {
        SpeechSegment {
            samples: vec![sample; (end_ms - start_ms) as usize * RATE / 1000],
            start_timestamp_ms: start_ms as f64,
            end_timestamp_ms: end_ms as f64,
            confidence: 0.9,
        }
    }

    fn hybrid(span_secs: u32) -> SplitterConfig {
        SplitterConfig::hybrid_with_span_secs(span_secs)
    }

    // ---- settings -------------------------------------------------------

    #[test]
    fn no_setting_means_the_original_vad_tuning() {
        assert_eq!(
            vad_tuning(None, 2000),
            VadTuning {
                redemption_time_ms: 2000,
                pre_speech_pad_ms: 300,
                post_speech_pad_ms: 400
            }
        );
    }

    #[test]
    fn a_planner_gets_bare_boundaries_and_its_shortest_pause() {
        assert_eq!(
            vad_tuning(Some(&hybrid(60)), 2000),
            VadTuning {
                redemption_time_ms: 200,
                pre_speech_pad_ms: 0,
                post_speech_pad_ms: 0
            }
        );

        let mut fine = hybrid(60);
        fine.hybrid.pause_ladder_ms = vec![1_000, 20];
        assert_eq!(vad_tuning(Some(&fine), 2000), VadTuning::unpadded(100));
    }

    #[test]
    fn whisper_pieces_are_limited_to_its_window_and_parakeet_pieces_are_not() {
        let for_whisper = resolve_for_engine(Some(hybrid(60)), BatchEngine::Whisper)
            .unwrap()
            .unwrap();
        assert_eq!(for_whisper.max_chunk_ms(), 30_000);

        let for_parakeet = resolve_for_engine(Some(hybrid(60)), BatchEngine::Parakeet)
            .unwrap()
            .unwrap();
        assert_eq!(for_parakeet, hybrid(60));

        // A span that already fits is left alone.
        let short = resolve_for_engine(Some(hybrid(20)), BatchEngine::Whisper)
            .unwrap()
            .unwrap();
        assert_eq!(short, hybrid(20));
    }

    #[test]
    fn qwen_pieces_keep_the_default_span_and_stop_at_two_minutes() {
        let default_span = resolve_for_engine(Some(hybrid(60)), BatchEngine::QwenAsr)
            .unwrap()
            .unwrap();
        assert_eq!(default_span, hybrid(60));

        let long = resolve_for_engine(Some(hybrid(300)), BatchEngine::QwenAsr)
            .unwrap()
            .unwrap();
        assert_eq!(long.max_chunk_ms(), 120_000);
    }

    #[test]
    fn the_settings_the_dialogs_send_are_understood() {
        // Exactly what `toSplitterConfig` in frontend/src/lib/audio-splitter.ts produces.
        let from_dialog: SplitterConfig =
            serde_json::from_str(r#"{"mode":"hybrid","hybrid":{"target_span_ms":90000}}"#).unwrap();
        assert_eq!(from_dialog, hybrid(90));

        let nothing: Option<SplitterConfig> = serde_json::from_str("null").unwrap();
        assert!(nothing.is_none());
    }

    #[test]
    fn no_setting_resolves_to_no_setting() {
        for engine in [
            BatchEngine::Whisper,
            BatchEngine::Parakeet,
            BatchEngine::QwenAsr,
        ] {
            assert!(resolve_for_engine(None, engine).unwrap().is_none());
        }
    }

    #[test]
    fn unusable_settings_are_refused_before_any_work_starts() {
        let error = resolve_for_engine(Some(hybrid(1)), BatchEngine::Parakeet).unwrap_err();
        assert!(error.to_string().contains("target_span_ms"), "{error}");
    }

    // ---- original path --------------------------------------------------

    #[test]
    fn the_original_path_passes_short_segments_through_untouched() {
        let segments = vec![
            padded_segment(1_000, 4_000, 0.1),
            padded_segment(7_500, 9_000, 0.2),
        ];
        let pieces = plan_pieces(None, segments.clone(), &[], None).unwrap();

        assert_eq!(pieces.len(), 2);
        for (piece, segment) in pieces.iter().zip(&segments) {
            assert_eq!(piece.audio.samples, segment.samples);
            assert_eq!(piece.audio.start_timestamp_ms, segment.start_timestamp_ms);
            assert_eq!(piece.audio.end_timestamp_ms, segment.end_timestamp_ms);
        }
        assert_eq!(pieces[0].seam, Seam::Start);
        assert_eq!(pieces[1].seam, Seam::Pause { gap_ms: 3_500 });
    }

    #[test]
    fn the_original_path_splits_long_segments_exactly_as_before() {
        // 60 s of constant signal: no quiet point, so the 25 s rule decides.
        let long = padded_segment(2_000, 62_000, 0.5);
        let expected = split_segment_at_silence(&long, 25 * RATE);
        assert!(expected.len() > 1);

        let pieces = plan_pieces(None, vec![long], &[], None).unwrap();

        assert_eq!(pieces.len(), expected.len());
        for (piece, wanted) in pieces.iter().zip(&expected) {
            assert_eq!(piece.audio.samples.len(), wanted.samples.len());
            assert_eq!(piece.audio.start_timestamp_ms, wanted.start_timestamp_ms);
            assert_eq!(piece.audio.end_timestamp_ms, wanted.end_timestamp_ms);
        }
        // None of the original pieces share audio.
        assert!(pieces
            .iter()
            .all(|p| !matches!(p.seam, Seam::Overlap { .. })));
    }

    // ---- planned path ---------------------------------------------------

    #[test]
    fn planned_pieces_are_slices_of_the_recording_at_the_chunk_times() {
        let audio = ramp(120);
        // Speech with a 1 s pause at 40 s and a 3 s pause at 78 s.
        let vad = vec![
            span(500, 40_000),
            span(41_000, 78_000),
            span(81_000, 118_000),
        ];

        let pieces = plan_pieces(Some(&hybrid(60)), vad, &audio, None).unwrap();

        assert!(pieces.len() >= 2);
        for piece in &pieces {
            let start = (piece.audio.start_timestamp_ms as usize) * RATE / 1000;
            let end = (piece.audio.end_timestamp_ms as usize) * RATE / 1000;
            assert_eq!(piece.audio.samples.len(), end - start);
            assert_eq!(piece.audio.samples[0], start as f32);
            assert_eq!(*piece.audio.samples.last().unwrap(), (end - 1) as f32);
            assert!(piece.audio.samples.len() <= 60 * RATE);
        }
        assert_eq!(pieces[0].seam, Seam::Start);
        assert!(pieces[1..]
            .iter()
            .all(|p| matches!(p.seam, Seam::Pause { .. })));
    }

    #[test]
    fn planned_pieces_cover_all_detected_speech() {
        let audio = ramp(200);
        let vad = vec![
            span(1_000, 55_000),
            span(55_400, 100_000),
            span(100_300, 150_000),
            span(158_000, 197_000),
        ];
        let pieces = plan_pieces(Some(&hybrid(60)), vad.clone(), &audio, None).unwrap();

        for speech in &vad {
            let mut covered_until = speech.start_timestamp_ms;
            for piece in &pieces {
                if piece.audio.start_timestamp_ms <= covered_until {
                    covered_until = covered_until.max(piece.audio.end_timestamp_ms);
                }
            }
            assert!(
                covered_until >= speech.end_timestamp_ms,
                "speech {}..{} ms is not fully covered",
                speech.start_timestamp_ms,
                speech.end_timestamp_ms
            );
        }
    }

    #[test]
    fn nonstop_speech_is_planned_with_overlapped_seams() {
        let audio = ramp(150);
        let pieces = plan_pieces(Some(&hybrid(60)), vec![span(0, 150_000)], &audio, None).unwrap();

        assert!(pieces.len() >= 3);
        for pair in pieces.windows(2) {
            assert!(matches!(pair[1].seam, Seam::Overlap { .. }));
            // The later piece starts before the earlier one ends.
            assert!(pair[1].audio.start_timestamp_ms < pair[0].audio.end_timestamp_ms);
        }
    }

    /// A noisy recording of sentences separated by short breaths, as the
    /// speech coverage rescue hands it over: one long span, because the
    /// rescue bridges every gap shorter than a second. Returns the audio and
    /// the breaths as `(start_ms, end_ms)`.
    fn sentences_in_noise(
        seconds: u64,
        sentence_ms: u64,
        breath_ms: u64,
    ) -> (Vec<f32>, Vec<(u64, u64)>) {
        let mut seed: u32 = 12_345;
        let mut noise = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5
        };
        let total = seconds as usize * RATE;
        let mut breaths = Vec::new();
        let mut at_ms = 0;
        while at_ms + sentence_ms < seconds * 1000 {
            at_ms += sentence_ms;
            breaths.push((at_ms, at_ms + breath_ms));
            at_ms += breath_ms;
        }
        let in_breath = |i: usize| {
            let ms = (i * 1000 / RATE) as u64;
            breaths.iter().any(|&(a, b)| ms >= a && ms < b)
        };
        let audio = (0..total)
            .map(|i| {
                let background = 0.01 * noise();
                if in_breath(i) {
                    background
                } else {
                    let t = i as f32 / RATE as f32;
                    background + 0.3 * (2.0 * std::f32::consts::PI * 440.0 * t).sin()
                }
            })
            .collect();
        (audio, breaths)
    }

    #[test]
    fn rescued_noisy_speech_is_cut_at_its_breaths_instead_of_overlapped() {
        // The 15-minute memo case: the rescue gave one span for everything,
        // so every 30 s Whisper piece overlapped the next by 4 s, and the
        // shared seconds came back twice in the transcript.
        let (audio, breaths) = sentences_in_noise(120, 6_500, 600);
        let whole = vec![span(0, 120_000)];
        let whisper = resolve_for_engine(Some(hybrid(60)), BatchEngine::Whisper)
            .unwrap()
            .unwrap();

        let pieces = plan_pieces(Some(&whisper), whole, &audio, None).unwrap();

        assert!(pieces.len() >= 4, "{} pieces", pieces.len());
        for pair in pieces.windows(2) {
            assert!(
                matches!(pair[1].seam, Seam::Pause { .. }),
                "seam {:?} at {} ms",
                pair[1].seam,
                pair[1].audio.start_timestamp_ms
            );
            // No audio is shared, and every cut lies in a breath.
            let (end, start) = (
                pair[0].audio.end_timestamp_ms,
                pair[1].audio.start_timestamp_ms,
            );
            assert!(end <= start, "pieces share {end}..{start} ms");
            assert!(
                breaths
                    .iter()
                    .any(|&(a, b)| end >= a as f64 && start <= b as f64),
                "cut {end}..{start} ms is not in a breath"
            );
        }
        for piece in &pieces {
            assert!(piece.audio.samples.len() <= 30 * RATE);
        }
        // Nothing but the middle of some breaths is left out.
        let kept_ms: f64 = pieces
            .iter()
            .map(|p| p.audio.end_timestamp_ms - p.audio.start_timestamp_ms)
            .sum();
        assert!(
            kept_ms >= 120_000.0 - 600.0 * pieces.len() as f64,
            "kept {kept_ms} ms"
        );
    }

    #[test]
    fn rescued_noisy_speech_with_speaker_turns_is_cut_at_its_breaths_too() {
        let (audio, _) = sentences_in_noise(120, 6_500, 600);
        let turns = vec![
            SpeakerTurn::new(0, 70_000, 1),
            SpeakerTurn::new(70_000, 120_000, 2),
        ];
        let pieces = plan_pieces(
            Some(&hybrid(60)),
            vec![span(0, 120_000)],
            &audio,
            Some(&turns),
        )
        .unwrap();

        assert!(pieces.len() >= 3);
        assert!(pieces
            .iter()
            .all(|p| !matches!(p.seam, Seam::Overlap { .. })));
        assert_eq!(pieces.first().unwrap().speaker, Some(1));
        assert_eq!(pieces.last().unwrap().speaker, Some(2));
    }

    #[test]
    fn a_piece_reaching_past_the_recording_is_clamped_to_it() {
        // The VAD can report an end a frame beyond the last sample.
        let audio = ramp(10);
        let pieces =
            plan_pieces(Some(&hybrid(60)), vec![span(1_000, 10_030)], &audio, None).unwrap();

        assert_eq!(pieces.len(), 1);
        assert_eq!(
            *pieces[0].audio.samples.last().unwrap(),
            (10 * RATE - 1) as f32
        );
    }

    #[test]
    fn no_speech_gives_no_pieces_on_any_path() {
        let audio = ramp(130);
        assert!(plan_pieces(None, Vec::new(), &audio, None)
            .unwrap()
            .is_empty());
        for mode in [
            SplitMode::Hybrid,
            SplitMode::PauseSplit,
            SplitMode::FixedOverlap,
        ] {
            let config = SplitterConfig {
                mode,
                ..SplitterConfig::default()
            };
            assert!(
                plan_pieces(Some(&config), Vec::new(), &audio, None)
                    .unwrap()
                    .is_empty(),
                "{mode:?}"
            );
        }
    }

    #[test]
    fn every_mode_can_be_planned_within_the_whisper_window() {
        let audio = ramp(300);
        let vad = vec![span(0, 140_000), span(141_000, 299_000)];
        for mode in [
            SplitMode::Hybrid,
            SplitMode::PauseSplit,
            SplitMode::FixedOverlap,
        ] {
            let requested = SplitterConfig {
                mode,
                ..SplitterConfig::default()
            };
            let config = resolve_for_engine(Some(requested), BatchEngine::Whisper)
                .unwrap()
                .unwrap();
            let pieces = plan_pieces(Some(&config), vad.clone(), &audio, None).unwrap();

            assert!(!pieces.is_empty(), "{mode:?}");
            assert!(
                pieces.iter().all(|p| p.audio.samples.len() <= 30 * RATE),
                "{mode:?}"
            );
        }
    }

    // ---- real audio (manual) --------------------------------------------

    /// Runs the VAD and every splitting mode on a real recording and prints
    /// where the cuts fall. Nothing is transcribed and no words are printed.
    /// Run with:
    /// `TEST_AUDIO_PATH=/path/to/audio.mp4 cargo test splitter_report -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn splitter_report_for_a_real_recording() {
        let audio_path = std::env::var("TEST_AUDIO_PATH")
            .expect("Set TEST_AUDIO_PATH to run this integration test");
        let decoded = crate::audio::decoder::decode_audio_file(std::path::Path::new(&audio_path))
            .expect("Failed to decode audio file");
        let audio = decoded.to_whisper_format();
        let total_s = audio.len() as f64 / RATE as f64;
        println!("Recording: {total_s:.1}s");

        let mut runs: Vec<(String, Option<SplitterConfig>)> = vec![("original".into(), None)];
        for (mode, engine) in [
            (SplitMode::Hybrid, BatchEngine::Parakeet),
            (SplitMode::Hybrid, BatchEngine::Whisper),
            (SplitMode::PauseSplit, BatchEngine::Parakeet),
            (SplitMode::FixedOverlap, BatchEngine::Parakeet),
        ] {
            let requested = SplitterConfig {
                mode,
                ..SplitterConfig::default()
            };
            let config = resolve_for_engine(Some(requested), engine).unwrap();
            let limit = match engine.max_piece_ms() {
                Some(limit_ms) => format!("{} s limit", limit_ms / 1000),
                None => "no limit".to_string(),
            };
            runs.push((format!("{mode:?}, {limit}"), config));
        }

        for (name, config) in runs {
            let tuning = vad_tuning(config.as_ref(), 2000);
            let vad = crate::audio::vad::get_speech_chunks_with_tuning(&audio, tuning, |_, _| true)
                .expect("VAD failed");
            let speech_s: f64 = vad
                .iter()
                .map(|s| (s.end_timestamp_ms - s.start_timestamp_ms) / 1000.0)
                .sum();
            let vad_count = vad.len();
            let max_ms = config.as_ref().map(|c| c.max_chunk_ms());

            let pieces = plan_pieces(config.as_ref(), vad, &audio, None).unwrap();
            let sent_s: f64 = pieces
                .iter()
                .map(|p| p.audio.samples.len() as f64 / RATE as f64)
                .sum();

            println!(
                "\n=== {name} (VAD redemption {} ms, padding {}/{} ms) ===",
                tuning.redemption_time_ms, tuning.pre_speech_pad_ms, tuning.post_speech_pad_ms
            );
            println!(
                "VAD: {vad_count} segments, {speech_s:.1}s of speech. Pieces: {}, {sent_s:.1}s sent ({:.0}% of the recording)",
                pieces.len(),
                sent_s / total_s * 100.0
            );
            for piece in &pieces {
                println!(
                    "  {:8.2}s .. {:8.2}s  {:6.2}s  {:?}",
                    piece.audio.start_timestamp_ms / 1000.0,
                    piece.audio.end_timestamp_ms / 1000.0,
                    piece.audio.samples.len() as f64 / RATE as f64,
                    piece.seam
                );
            }

            assert!(pieces.iter().all(|p| !p.audio.samples.is_empty()));
            assert!(pieces
                .windows(2)
                .all(|w| w[0].audio.start_timestamp_ms < w[1].audio.start_timestamp_ms));
            if let Some(max_ms) = max_ms {
                assert!(pieces
                    .iter()
                    .all(|p| p.audio.samples.len() as u64 * 1000 / RATE as u64 <= max_ms));
            }
        }
    }

    // ---- transcript rows ------------------------------------------------

    fn piece(start_ms: u64, end_ms: u64, seam: Seam) -> Piece {
        Piece {
            audio: span(start_ms, end_ms),
            seam,
            speaker: None,
        }
    }

    #[test]
    fn rows_of_the_original_path_are_the_texts_with_their_segment_times() {
        let pieces = plan_pieces(
            None,
            vec![
                padded_segment(1_000, 4_000, 0.1),
                padded_segment(7_500, 9_000, 0.2),
                padded_segment(12_000, 13_000, 0.3),
            ],
            &[],
            None,
        )
        .unwrap();

        let mut collector = TranscriptCollector::new();
        collector.push(&pieces[0], " Hello there. ");
        collector.push(&pieces[1], "  ");
        collector.push(&pieces[2], "there. Hello again.");

        assert_eq!(
            collector.finish(),
            vec![
                row(" Hello there. ", 1_000.0, 4_000.0, None),
                row("there. Hello again.", 12_000.0, 13_000.0, None),
            ]
        );
    }

    #[test]
    fn words_repeated_across_an_overlapped_seam_appear_once() {
        let first = piece(0, 60_000, Seam::Start);
        let second = piece(56_000, 116_000, Seam::Overlap { overlap_ms: 4_000 });

        let mut collector = TranscriptCollector::new();
        collector.push(
            &first,
            "so the plan is to ship the release before the end of the mon",
        );
        collector.push(
            &second,
            "before the end of the month, and then we plan the next one.",
        );
        let rows = collector.finish();

        assert_eq!(rows.len(), 2);
        assert_eq!(
            rows[0].text,
            "so the plan is to ship the release before the end of the "
        );
        assert_eq!(rows[1].text, "month, and then we plan the next one.");
        assert_eq!((rows[1].start_ms, rows[1].end_ms), (56_000.0, 116_000.0));
    }

    fn row(text: &str, start_ms: f64, end_ms: f64, speaker: Option<&str>) -> TranscriptRow {
        TranscriptRow {
            text: text.to_string(),
            start_ms,
            end_ms,
            speaker: speaker.map(str::to_string),
        }
    }

    // ---- speakers -------------------------------------------------------

    #[test]
    fn labels_need_a_planner_and_get_the_default_one() {
        assert_eq!(splitter_for_speakers(None, false), None);
        assert_eq!(
            splitter_for_speakers(None, true),
            Some(SplitterConfig::default())
        );
        assert_eq!(
            splitter_for_speakers(Some(hybrid(30)), true),
            Some(hybrid(30))
        );
    }

    #[test]
    fn pieces_follow_the_speakers_and_rows_carry_their_names() {
        let audio = ramp(30);
        // One stretch of speech from 1 s to 29 s, two people taking turns.
        let vad = vec![span(1_000, 29_000)];
        let turns = [
            SpeakerTurn::new(1_000, 12_000, 1),
            SpeakerTurn::new(12_000, 29_000, 2),
        ];
        let pieces = plan_pieces(Some(&hybrid(60)), vad, &audio, Some(&turns)).unwrap();

        assert_eq!(pieces.len(), 2);
        assert_eq!(pieces[0].speaker, Some(1));
        assert_eq!(pieces[1].speaker, Some(2));
        assert!(pieces[0].audio.end_timestamp_ms <= 12_000.0);
        assert!(pieces[1].audio.start_timestamp_ms >= 12_000.0);
        // The slices come from the right place in the recording.
        assert_eq!(
            pieces[1].audio.samples[0],
            (pieces[1].audio.start_timestamp_ms as usize * RATE / 1000) as f32
        );

        let mut collector = TranscriptCollector::new();
        collector.push(&pieces[0], "Shall we start?");
        collector.push(&pieces[1], "Yes, let's.");
        let rows = collector.finish();
        assert_eq!(rows[0].speaker.as_deref(), Some("Speaker 1"));
        assert_eq!(rows[1].speaker.as_deref(), Some("Speaker 2"));
    }

    #[test]
    fn empty_turns_plan_as_without_speakers() {
        let audio = ramp(30);
        let vad = vec![span(1_000, 29_000)];
        let with = plan_pieces(Some(&hybrid(60)), vad.clone(), &audio, Some(&[])).unwrap();
        let without = plan_pieces(Some(&hybrid(60)), vad, &audio, None).unwrap();
        assert_eq!(with.len(), without.len());
        assert!(with.iter().all(|p| p.speaker.is_none()));
    }
}
