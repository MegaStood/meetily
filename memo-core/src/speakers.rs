//! Speaker turns and how they shape the pieces sent to the speech model.
//!
//! A transcript row is one piece of audio, so a piece must never hold two
//! people. The diarizer runs first and reports who spoke when; this module
//! then cuts the recording into one region per uninterrupted turn and lets
//! the ordinary planner pack each region on its own. Every resulting chunk
//! carries the speaker of its region.
//!
//! Like the planners, everything here is plain data in, plain data out.

use serde::{Deserialize, Serialize};

use crate::chunking::{plan_chunks, Chunk, ConfigError, Ms, Seam, SpeechSpan, SplitterConfig};

/// One stretch of speech that the diarizer gave to one speaker.
///
/// `speaker` is the diarizer's cluster number. It only tells speakers apart
/// within one recording; [`number_by_first_appearance`] makes it readable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeakerTurn {
    pub start_ms: Ms,
    pub end_ms: Ms,
    pub speaker: u32,
}

impl SpeakerTurn {
    pub fn new(start_ms: Ms, end_ms: Ms, speaker: u32) -> Self {
        Self {
            start_ms,
            end_ms: end_ms.max(start_ms),
            speaker,
        }
    }

    pub fn duration_ms(&self) -> Ms {
        self.end_ms - self.start_ms
    }
}

/// A planned chunk and the speaker it belongs to (`None` when no speaker
/// information was available).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LabelledChunk {
    pub chunk: Chunk,
    pub speaker: Option<u32>,
}

/// How speaker turns are turned into regions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TurnConfig {
    /// A turn shorter than this does not get a piece of its own: it is given
    /// to the speaker before it (or after it, at the very start). Short
    /// acknowledgements ("mm", "對") would otherwise cut a long answer into
    /// small pieces, and small pieces transcribe badly.
    pub min_turn_ms: Ms,
}

impl Default for TurnConfig {
    fn default() -> Self {
        Self { min_turn_ms: 700 }
    }
}

/// One stretch of the recording given to one speaker: `[start_ms, end_ms)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Region {
    pub start_ms: Ms,
    pub end_ms: Ms,
    pub speaker: u32,
}

/// Renumbers speakers 1, 2, 3... in the order they first speak, so the
/// first voice in the recording is always "Speaker 1". Turns come back
/// sorted by start time.
pub fn number_by_first_appearance(turns: &[SpeakerTurn]) -> Vec<SpeakerTurn> {
    let mut sorted = turns.to_vec();
    sorted.sort_by_key(|t| (t.start_ms, t.end_ms));
    let mut order: Vec<u32> = Vec::new();
    sorted
        .into_iter()
        .map(|t| {
            let index = match order.iter().position(|&s| s == t.speaker) {
                Some(i) => i,
                None => {
                    order.push(t.speaker);
                    order.len() - 1
                }
            };
            SpeakerTurn {
                speaker: index as u32 + 1,
                ..t
            }
        })
        .collect()
}

/// Splits `[0, total_ms)` into consecutive regions, one per uninterrupted
/// turn of one speaker. Regions touch: the border between two speakers is
/// the middle of the pause between them, or the moment the second one takes
/// over when they overlap.
///
/// Where two turns overlap, the speaker already talking keeps the floor
/// until their turn ends; a turn lying wholly inside another is dropped.
pub fn regions(turns: &[SpeakerTurn], total_ms: Ms, config: &TurnConfig) -> Vec<Region> {
    let exclusive = exclusive_timeline(turns, total_ms);
    // Join before absorbing: a short first word of a turn ("Agreed.", then a
    // pause, then the rest) belongs to the turn that follows it, not to the
    // speaker before.
    let joined = join_runs(exclusive);
    let runs = join_runs(absorb_short_turns(joined, config.min_turn_ms));

    let mut out = Vec::with_capacity(runs.len());
    for (i, run) in runs.iter().enumerate() {
        let start_ms = match i {
            0 => 0,
            _ => border(&runs[i - 1], run),
        };
        let end_ms = match runs.get(i + 1) {
            Some(next) => border(run, next),
            None => total_ms,
        };
        if end_ms > start_ms {
            out.push(Region {
                start_ms,
                end_ms,
                speaker: run.speaker,
            });
        }
    }
    out
}

/// Plans the pieces of a recording with speaker turns: one region per turn,
/// each planned on its own, so no chunk spans two speakers.
///
/// With no turns at all this is exactly [`plan_chunks`] with every chunk
/// unlabelled, so a failed or empty diarization changes nothing else.
pub fn plan_chunks_by_speaker(
    config: &SplitterConfig,
    speech: &[SpeechSpan],
    turns: &[SpeakerTurn],
    total_ms: Ms,
    turn_config: &TurnConfig,
) -> Result<Vec<LabelledChunk>, ConfigError> {
    let regions = regions(turns, total_ms, turn_config);
    if regions.is_empty() {
        return Ok(plan_chunks(config, speech, total_ms)?
            .into_iter()
            .map(|chunk| LabelledChunk {
                chunk,
                speaker: None,
            })
            .collect());
    }

    let mut out: Vec<LabelledChunk> = Vec::new();
    for region in &regions {
        let local: Vec<SpeechSpan> = speech
            .iter()
            .filter_map(|s| {
                let start = s.start_ms.max(region.start_ms);
                let end = s.end_ms.min(region.end_ms);
                (end > start)
                    .then(|| SpeechSpan::new(start - region.start_ms, end - region.start_ms))
            })
            .collect();
        if local.is_empty() {
            continue;
        }
        let length = region.end_ms - region.start_ms;
        for mut chunk in plan_chunks(config, &local, length)? {
            chunk.start_ms += region.start_ms;
            chunk.end_ms += region.start_ms;
            // The planner sees each region as a recording of its own, so its
            // first chunk claims to be the start. Across regions the pieces
            // never share audio: the seam is a pause (possibly of 0 ms).
            if chunk.seam == Seam::Start {
                if let Some(prev) = out.last() {
                    chunk.seam = Seam::Pause {
                        gap_ms: chunk.start_ms.saturating_sub(prev.chunk.end_ms),
                    };
                }
            }
            out.push(LabelledChunk {
                chunk,
                speaker: Some(region.speaker),
            });
        }
    }
    Ok(out)
}

/// Sorted turns that never overlap, clipped to the recording.
fn exclusive_timeline(turns: &[SpeakerTurn], total_ms: Ms) -> Vec<SpeakerTurn> {
    let mut sorted: Vec<SpeakerTurn> = turns
        .iter()
        .map(|t| SpeakerTurn::new(t.start_ms.min(total_ms), t.end_ms.min(total_ms), t.speaker))
        .filter(|t| t.duration_ms() > 0)
        .collect();
    sorted.sort_by_key(|t| (t.start_ms, std::cmp::Reverse(t.end_ms)));

    let mut out: Vec<SpeakerTurn> = Vec::with_capacity(sorted.len());
    for mut t in sorted {
        if let Some(last) = out.last() {
            if t.end_ms <= last.end_ms {
                continue; // wholly inside the turn already running
            }
            t.start_ms = t.start_ms.max(last.end_ms);
        }
        out.push(t);
    }
    out
}

/// Gives every turn shorter than `min_turn_ms` to its neighbour: the turn
/// before it, or the one after it when it comes first.
fn absorb_short_turns(turns: Vec<SpeakerTurn>, min_turn_ms: Ms) -> Vec<SpeakerTurn> {
    if turns.iter().all(|t| t.duration_ms() < min_turn_ms) {
        return turns; // nothing long enough to absorb into; keep what we have
    }
    let first_long = turns
        .iter()
        .find(|t| t.duration_ms() >= min_turn_ms)
        .map(|t| t.speaker);
    let mut current = first_long;
    turns
        .into_iter()
        .map(|t| {
            if t.duration_ms() >= min_turn_ms {
                current = Some(t.speaker);
                t
            } else {
                SpeakerTurn {
                    speaker: current.unwrap_or(t.speaker),
                    ..t
                }
            }
        })
        .collect()
}

/// Joins consecutive turns of the same speaker, across the pauses between them.
fn join_runs(turns: Vec<SpeakerTurn>) -> Vec<SpeakerTurn> {
    let mut runs: Vec<SpeakerTurn> = Vec::with_capacity(turns.len());
    for t in turns {
        match runs.last_mut() {
            Some(last) if last.speaker == t.speaker => last.end_ms = last.end_ms.max(t.end_ms),
            _ => runs.push(t),
        }
    }
    runs
}

/// Where one speaker's region ends and the next one's begins.
fn border(before: &SpeakerTurn, after: &SpeakerTurn) -> Ms {
    if after.start_ms > before.end_ms {
        before.end_ms + (after.start_ms - before.end_ms) / 2
    } else {
        after.start_ms
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(start_s: f64, end_s: f64, speaker: u32) -> SpeakerTurn {
        SpeakerTurn::new((start_s * 1000.0) as Ms, (end_s * 1000.0) as Ms, speaker)
    }

    fn span(start_s: f64, end_s: f64) -> SpeechSpan {
        SpeechSpan::new((start_s * 1000.0) as Ms, (end_s * 1000.0) as Ms)
    }

    fn region(start_s: f64, end_s: f64, speaker: u32) -> Region {
        Region {
            start_ms: (start_s * 1000.0) as Ms,
            end_ms: (end_s * 1000.0) as Ms,
            speaker,
        }
    }

    // ---- numbering ------------------------------------------------------

    #[test]
    fn speakers_are_numbered_in_the_order_they_first_speak() {
        let turns = [
            turn(10.0, 12.0, 7),
            turn(0.0, 5.0, 3),
            turn(5.0, 9.0, 7),
            turn(13.0, 14.0, 0),
        ];
        let numbered = number_by_first_appearance(&turns);
        let speakers: Vec<u32> = numbered.iter().map(|t| t.speaker).collect();
        assert_eq!(speakers, vec![1, 2, 2, 3]);
        assert_eq!(numbered[0].start_ms, 0);
    }

    // ---- regions --------------------------------------------------------

    #[test]
    fn regions_cover_the_recording_and_meet_in_the_middle_of_pauses() {
        let turns = [turn(1.0, 10.0, 1), turn(12.0, 20.0, 2), turn(21.0, 30.0, 1)];
        let got = regions(&turns, 40_000, &TurnConfig::default());
        assert_eq!(
            got,
            vec![
                region(0.0, 11.0, 1),
                region(11.0, 20.5, 2),
                region(20.5, 40.0, 1)
            ]
        );
    }

    #[test]
    fn consecutive_turns_of_one_speaker_form_one_region() {
        let turns = [turn(0.0, 5.0, 1), turn(6.0, 9.0, 1), turn(10.0, 15.0, 2)];
        let got = regions(&turns, 15_000, &TurnConfig::default());
        assert_eq!(got, vec![region(0.0, 9.5, 1), region(9.5, 15.0, 2)]);
    }

    #[test]
    fn the_speaker_already_talking_keeps_the_floor_in_an_overlap() {
        // Speaker 2 starts at 8 s while speaker 1 talks until 10 s.
        let turns = [turn(0.0, 10.0, 1), turn(8.0, 20.0, 2)];
        let got = regions(&turns, 20_000, &TurnConfig::default());
        assert_eq!(got, vec![region(0.0, 10.0, 1), region(10.0, 20.0, 2)]);
    }

    #[test]
    fn a_turn_inside_another_turn_is_dropped() {
        let turns = [turn(0.0, 30.0, 1), turn(10.0, 12.0, 2)];
        let got = regions(&turns, 30_000, &TurnConfig::default());
        assert_eq!(got, vec![region(0.0, 30.0, 1)]);
    }

    #[test]
    fn a_short_interjection_does_not_cut_a_long_answer() {
        let turns = [turn(0.0, 20.0, 1), turn(20.5, 21.0, 2), turn(21.5, 40.0, 1)];
        let got = regions(&turns, 40_000, &TurnConfig::default());
        assert_eq!(got, vec![region(0.0, 40.0, 1)]);
    }

    #[test]
    fn a_short_first_word_after_a_pause_stays_with_its_own_turn() {
        // Seen on Windows: speaker 2 says "Agreed." (0.6 s), pauses, then goes on.
        // The short word must open speaker 2's region, not end speaker 1's.
        let turns = [
            turn(0.0, 10.0, 1),
            turn(10.6, 11.2, 2),
            turn(11.6, 16.0, 2),
            turn(16.8, 25.0, 1),
        ];
        let got = regions(&turns, 25_000, &TurnConfig::default());
        assert_eq!(
            got,
            vec![
                region(0.0, 10.3, 1),
                region(10.3, 16.4, 2),
                region(16.4, 25.0, 1)
            ]
        );
    }

    #[test]
    fn a_short_turn_at_the_start_goes_to_the_next_speaker() {
        let turns = [turn(0.0, 0.4, 2), turn(1.0, 10.0, 1)];
        let got = regions(&turns, 10_000, &TurnConfig::default());
        assert_eq!(got, vec![region(0.0, 10.0, 1)]);
    }

    #[test]
    fn short_turns_are_kept_when_every_turn_is_short() {
        let turns = [turn(0.0, 0.5, 1), turn(1.0, 1.5, 2)];
        let got = regions(&turns, 2_000, &TurnConfig::default());
        assert_eq!(got, vec![region(0.0, 0.75, 1), region(0.75, 2.0, 2)]);
    }

    #[test]
    fn turns_past_the_end_of_the_recording_are_clipped() {
        let turns = [turn(0.0, 5.0, 1), turn(6.0, 50.0, 2)];
        let got = regions(&turns, 10_000, &TurnConfig::default());
        assert_eq!(got, vec![region(0.0, 5.5, 1), region(5.5, 10.0, 2)]);
    }

    // ---- planning -------------------------------------------------------

    #[test]
    fn without_turns_planning_is_unchanged_and_unlabelled() {
        let config = SplitterConfig::default();
        let speech = [span(1.0, 20.0), span(22.0, 50.0)];
        let plain = plan_chunks(&config, &speech, 60_000).unwrap();
        let labelled =
            plan_chunks_by_speaker(&config, &speech, &[], 60_000, &TurnConfig::default()).unwrap();
        assert_eq!(labelled.iter().map(|c| c.chunk).collect::<Vec<_>>(), plain);
        assert!(labelled.iter().all(|c| c.speaker.is_none()));
    }

    #[test]
    fn no_chunk_crosses_a_change_of_speaker() {
        // Two people alternate every 10 s with short pauses; the 60 s
        // planner alone would pack everything into one chunk.
        let config = SplitterConfig::default();
        let mut speech = Vec::new();
        let mut turns = Vec::new();
        for i in 0..5u32 {
            let start = f64::from(i) * 10.0;
            speech.push(span(start + 0.3, start + 9.7));
            turns.push(turn(start + 0.3, start + 9.7, i % 2 + 1));
        }
        let chunks =
            plan_chunks_by_speaker(&config, &speech, &turns, 50_000, &TurnConfig::default())
                .unwrap();
        assert_eq!(chunks.len(), 5);
        for (i, c) in chunks.iter().enumerate() {
            assert_eq!(c.speaker, Some(i as u32 % 2 + 1));
            let t = &turns[i];
            assert!(
                c.chunk.start_ms <= t.start_ms && c.chunk.end_ms >= t.end_ms,
                "{c:?} vs {t:?}"
            );
            if let Some(next) = turns.get(i + 1) {
                assert!(c.chunk.end_ms <= next.start_ms, "{c:?} runs into {next:?}");
            }
        }
        assert_eq!(chunks[0].chunk.seam, Seam::Start);
        assert!(chunks[1..]
            .iter()
            .all(|c| matches!(c.chunk.seam, Seam::Pause { .. })));
    }

    #[test]
    fn a_long_turn_is_still_split_by_the_planner() {
        let config = SplitterConfig::hybrid_with_span_secs(30);
        // 70 s monologue with a pause every 5 s, then a reply.
        let mut speech: Vec<SpeechSpan> = (0..14)
            .map(|i| span(f64::from(i) * 5.0, f64::from(i) * 5.0 + 4.5))
            .collect();
        speech.push(span(71.0, 75.0));
        let turns = [turn(0.0, 69.5, 1), turn(71.0, 75.0, 2)];
        let chunks =
            plan_chunks_by_speaker(&config, &speech, &turns, 76_000, &TurnConfig::default())
                .unwrap();
        let first: Vec<_> = chunks.iter().filter(|c| c.speaker == Some(1)).collect();
        assert!(first.len() >= 3, "{chunks:?}");
        assert!(first.iter().all(|c| c.chunk.duration_ms() <= 30_000));
        assert_eq!(chunks.last().unwrap().speaker, Some(2));
    }

    #[test]
    fn speech_the_diarizer_missed_goes_to_the_nearest_speaker() {
        let config = SplitterConfig::default();
        // The diarizer saw nothing between 10 s and 14 s, but the VAD did.
        let speech = [span(0.0, 10.0), span(11.0, 13.0), span(15.0, 25.0)];
        let turns = [turn(0.0, 10.0, 1), turn(15.0, 25.0, 2)];
        let chunks =
            plan_chunks_by_speaker(&config, &speech, &turns, 25_000, &TurnConfig::default())
                .unwrap();
        // Border at 12.5 s: 11-12.5 s goes with speaker 1, 12.5-13 s with 2.
        assert_eq!(chunks.len(), 2);
        assert_eq!(chunks[0].speaker, Some(1));
        assert!(chunks[0].chunk.end_ms <= 12_500);
        assert!(chunks[1].chunk.start_ms >= 12_500);
    }
}
