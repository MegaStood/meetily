//! Checks how much of a recording the speech detector (VAD) kept, and rescues
//! recordings where it threw away most of the audible sound.
//!
//! Silero VAD is trained on modern, clean speech. On old, noisy or
//! band-limited recordings its speech probability can stay below the
//! threshold for minutes, so file import and re-transcription silently
//! dropped almost everything (a 6 min 50 s Cantonese .ogg kept 3.4 s).
//!
//! After the VAD has run, [`review`] compares the speech it found with the
//! sound actually present (an energy measure relative to the recording's own
//! noise floor):
//!
//! - Most of the sound was kept as speech: nothing changes.
//! - Most of the recording is quiet and the VAD found little speech: nothing
//!   changes, but the caller gets a warning that most audio was skipped.
//! - The VAD kept only a small part of the *audible* sound: the audible
//!   regions themselves become the segments to transcribe (the engines cope
//!   with noise far better than the VAD), with a warning saying so.
//!
//! Everything here is plain data in, plain data out, so it is unit tested
//! without a model.

use log::{info, warn};

use super::vad::SpeechSegment;

/// Sample rate of the audio handed to the VAD.
const SAMPLE_RATE: usize = 16_000;

/// Length of one loudness frame in ms (the VAD's frame).
pub(crate) const FRAME_MS: u64 = 30;

/// Length of one loudness frame in samples.
const FRAME_SAMPLES: usize = SAMPLE_RATE * FRAME_MS as usize / 1000;

/// Limits of the review. [`ReviewConfig::default`] holds the shipped values.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ReviewConfig {
    /// A frame counts as sound when it is this many dB above the noise floor.
    pub above_floor_db: f32,
    /// A frame quieter than this is never sound, whatever the floor.
    pub silence_db: f32,
    /// Percentile of frame levels taken as the noise floor (0..=100).
    pub floor_percentile: usize,
    /// Gaps between sound regions shorter than this are bridged.
    pub bridge_ms: f64,
    /// Sound regions shorter than this are ignored (clicks, crackle).
    pub min_region_ms: f64,
    /// Audio kept before and after each sound region.
    pub pad_ms: f64,
    /// The rescue only runs when at least this much sound was found.
    pub min_sound_ms: f64,
    /// The rescue runs when the VAD kept less than this share of the sound.
    pub rescue_below: f64,
    /// A warning is given when less than this share of the recording is
    /// transcribed.
    pub warn_below: f64,
}

impl Default for ReviewConfig {
    fn default() -> Self {
        Self {
            above_floor_db: 6.0,
            silence_db: -55.0,
            floor_percentile: 10,
            bridge_ms: 1_000.0,
            min_region_ms: 250.0,
            pad_ms: 300.0,
            min_sound_ms: 10_000.0,
            rescue_below: 0.3,
            warn_below: 0.5,
        }
    }
}

/// What the review decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// The VAD result is used as it is.
    Kept,
    /// The VAD missed most of the sound; the sound regions are used instead.
    Rescued,
}

/// Figures behind the decision, for the log and the warning.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Coverage {
    pub duration_ms: f64,
    /// Speech the VAD found.
    pub vad_speech_ms: f64,
    /// Sound above the noise floor.
    pub sound_ms: f64,
    /// What is finally sent to the engine.
    pub kept_ms: f64,
    pub verdict: Verdict,
}

/// A non-fatal message for the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CoverageWarning {
    pub title: String,
    pub details: String,
}

/// Loudness of each 30 ms frame in dBFS (RMS). Silence is -120 dB.
///
/// Measured after a gentle high-pass, so rumble does not count as sound.
/// The filter runs frame by frame, so an hour of audio needs no second copy.
pub(crate) fn frame_levels_db(samples: &[f32]) -> Vec<f32> {
    let mut filter = HighPass::new();
    samples
        .chunks(FRAME_SAMPLES)
        .map(|frame| {
            let mean_square = frame
                .iter()
                .map(|&x| {
                    let y = filter.next(x);
                    y * y
                })
                .sum::<f32>()
                / frame.len().max(1) as f32;
            if mean_square <= 1e-12 {
                -120.0
            } else {
                10.0 * mean_square.log10()
            }
        })
        .collect()
}

/// Cut-off of the high-pass applied before measuring loudness.
const HIGH_PASS_HZ: f32 = 150.0;

/// First-order high-pass at [`HIGH_PASS_HZ`]: removes rumble and hum, which
/// swing a lot in level (fans, handling noise) but carry no speech.
struct HighPass {
    alpha: f32,
    prev_x: f32,
    prev_y: f32,
}

impl HighPass {
    fn new() -> Self {
        let rc = 1.0 / (2.0 * std::f32::consts::PI * HIGH_PASS_HZ);
        let dt = 1.0 / SAMPLE_RATE as f32;
        Self {
            alpha: rc / (rc + dt),
            prev_x: 0.0,
            prev_y: 0.0,
        }
    }

    fn next(&mut self, x: f32) -> f32 {
        let y = self.alpha * (self.prev_y + x - self.prev_x);
        self.prev_x = x;
        self.prev_y = y;
        y
    }
}

/// The level that `percentile` per cent of the frames are at or below.
pub(crate) fn noise_floor_db(levels: &[f32], percentile: usize) -> f32 {
    if levels.is_empty() {
        return -120.0;
    }
    let mut sorted = levels.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let index = (sorted.len() - 1) * percentile.min(100) / 100;
    sorted[index]
}

/// Regions of audible sound as `[start, end)` sample ranges, bridged across
/// short gaps, padded and clipped to the recording.
pub(crate) fn sound_regions(samples: &[f32], config: &ReviewConfig) -> Vec<(usize, usize)> {
    let levels = frame_levels_db(samples);
    let threshold = (noise_floor_db(&levels, config.floor_percentile) + config.above_floor_db)
        .max(config.silence_db);

    let bridge_frames = ms_to_samples(config.bridge_ms) / FRAME_SAMPLES;
    let mut frame_runs: Vec<(usize, usize)> = Vec::new();
    for (i, level) in levels.iter().enumerate() {
        if *level < threshold {
            continue;
        }
        match frame_runs.last_mut() {
            Some((_, end)) if i - *end <= bridge_frames => *end = i + 1,
            _ => frame_runs.push((i, i + 1)),
        }
    }

    let min_len = ms_to_samples(config.min_region_ms);
    let pad = ms_to_samples(config.pad_ms);
    let mut regions: Vec<(usize, usize)> = Vec::new();
    for (first, last) in frame_runs {
        let start = first * FRAME_SAMPLES;
        let end = (last * FRAME_SAMPLES).min(samples.len());
        if end - start < min_len {
            continue;
        }
        let start = start.saturating_sub(pad);
        let end = (end + pad).min(samples.len());
        match regions.last_mut() {
            // Padding can make neighbours touch: keep them as one region.
            Some((_, prev_end)) if start <= *prev_end => *prev_end = end,
            _ => regions.push((start, end)),
        }
    }
    regions
}

/// Turns sample ranges into segments the rest of the pipeline understands.
pub(crate) fn regions_to_segments(
    samples: &[f32],
    regions: &[(usize, usize)],
) -> Vec<SpeechSegment> {
    regions
        .iter()
        .map(|&(start, end)| SpeechSegment {
            samples: samples[start..end].to_vec(),
            start_timestamp_ms: samples_to_ms(start),
            end_timestamp_ms: samples_to_ms(end),
            confidence: 0.5,
        })
        .collect()
}

/// Total length of the segments, in ms.
pub(crate) fn speech_ms(segments: &[SpeechSegment]) -> f64 {
    segments
        .iter()
        .map(|s| (s.end_timestamp_ms - s.start_timestamp_ms).max(0.0))
        .sum()
}

/// Pure decision: rescue when there is real sound and the VAD kept only a
/// small share of it.
pub(crate) fn should_rescue(vad_speech_ms: f64, sound_ms: f64, config: &ReviewConfig) -> bool {
    sound_ms >= config.min_sound_ms && vad_speech_ms < config.rescue_below * sound_ms
}

/// Reviews the VAD result for a whole recording (16 kHz mono) and returns
/// the segments to transcribe with the figures behind the choice.
pub(crate) fn review(
    audio: &[f32],
    vad_segments: Vec<SpeechSegment>,
    config: &ReviewConfig,
) -> (Vec<SpeechSegment>, Coverage) {
    let duration_ms = samples_to_ms(audio.len());
    let vad_speech_ms = speech_ms(&vad_segments);
    let regions = sound_regions(audio, config);
    let sound_ms: f64 = regions.iter().map(|&(s, e)| samples_to_ms(e - s)).sum();

    if should_rescue(vad_speech_ms, sound_ms, config) {
        let segments = regions_to_segments(audio, &regions);
        let coverage = Coverage {
            duration_ms,
            vad_speech_ms,
            sound_ms,
            kept_ms: sound_ms,
            verdict: Verdict::Rescued,
        };
        (segments, coverage)
    } else {
        let coverage = Coverage {
            duration_ms,
            vad_speech_ms,
            sound_ms,
            kept_ms: vad_speech_ms,
            verdict: Verdict::Kept,
        };
        (vad_segments, coverage)
    }
}

/// The warning to show for this result, if any.
pub(crate) fn warning_for(coverage: &Coverage, config: &ReviewConfig) -> Option<CoverageWarning> {
    let total = format_duration(coverage.duration_ms);
    match coverage.verdict {
        Verdict::Rescued => Some(CoverageWarning {
            title: "Speech detection missed most of this recording".to_string(),
            details: format!(
                "It recognised only {} of {} as speech, probably because of noise or old \
                 recording quality, so all {} of audible sound was transcribed instead. \
                 Check noisy or quiet parts for words that were not said.",
                format_duration(coverage.vad_speech_ms),
                total,
                format_duration(coverage.sound_ms),
            ),
        }),
        Verdict::Kept
            if coverage.duration_ms > 0.0
                && coverage.kept_ms < config.warn_below * coverage.duration_ms =>
        {
            Some(CoverageWarning {
                title: "Most of this recording was skipped".to_string(),
                details: format!(
                    "Only {} of {} was recognised as speech; the rest sounded like silence \
                     or noise and was not transcribed.",
                    format_duration(coverage.kept_ms),
                    total,
                ),
            })
        }
        Verdict::Kept => None,
    }
}

/// What the batch paths (import, re-transcription) call after the VAD: the
/// review with the shipped limits, logged, and the warning to show when
/// segments remain. With no segments at all the callers already say that no
/// speech was found.
pub(crate) fn review_vad_result(
    audio: &[f32],
    vad_segments: Vec<SpeechSegment>,
) -> (Vec<SpeechSegment>, Option<CoverageWarning>) {
    let config = ReviewConfig::default();
    let (segments, coverage) = review(audio, vad_segments, &config);
    let share = |ms: f64| {
        if coverage.duration_ms > 0.0 {
            100.0 * ms / coverage.duration_ms
        } else {
            0.0
        }
    };
    info!(
        "Speech coverage: VAD {:.1}s ({:.0}%), sound {:.1}s ({:.0}%), of {:.1}s -> {:?}",
        coverage.vad_speech_ms / 1000.0,
        share(coverage.vad_speech_ms),
        coverage.sound_ms / 1000.0,
        share(coverage.sound_ms),
        coverage.duration_ms / 1000.0,
        coverage.verdict
    );
    if coverage.verdict == Verdict::Rescued {
        warn!(
            "VAD kept too little of the audible sound; transcribing {} sound regions instead",
            segments.len()
        );
    }
    let warning = if segments.is_empty() {
        None
    } else {
        warning_for(&coverage, &config)
    };
    (segments, warning)
}

/// "3.4 s", "6 min 50 s", "1 h 2 min".
pub(crate) fn format_duration(ms: f64) -> String {
    let seconds = (ms.max(0.0) / 1000.0).round() as u64;
    if ms < 60_000.0 {
        return format!("{:.1} s", ms.max(0.0) / 1000.0);
    }
    let (h, m, s) = (seconds / 3600, (seconds % 3600) / 60, seconds % 60);
    if h > 0 {
        format!("{h} h {m} min")
    } else if s == 0 {
        format!("{m} min")
    } else {
        format!("{m} min {s} s")
    }
}

fn ms_to_samples(ms: f64) -> usize {
    (ms * SAMPLE_RATE as f64 / 1000.0) as usize
}

fn samples_to_ms(samples: usize) -> f64 {
    samples as f64 * 1000.0 / SAMPLE_RATE as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: usize = SAMPLE_RATE;

    /// Deterministic noise in [-amp, amp] (no rand dependency needed).
    fn noise(len: usize, amp: f32, seed: u32) -> Vec<f32> {
        let mut x = seed.max(1);
        (0..len)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                (x as f32 / u32::MAX as f32 * 2.0 - 1.0) * amp
            })
            .collect()
    }

    fn tone(len: usize, amp: f32) -> Vec<f32> {
        (0..len)
            .map(|i| (i as f32 * 2.0 * std::f32::consts::PI * 220.0 / SR as f32).sin() * amp)
            .collect()
    }

    fn add(a: &mut [f32], b: &[f32], at: usize) {
        for (i, v) in b.iter().enumerate() {
            a[at + i] += v;
        }
    }

    fn segment(start_s: f64, end_s: f64) -> SpeechSegment {
        SpeechSegment {
            samples: vec![0.0; ((end_s - start_s) * SR as f64) as usize],
            start_timestamp_ms: start_s * 1000.0,
            end_timestamp_ms: end_s * 1000.0,
            confidence: 0.9,
        }
    }

    #[test]
    fn levels_of_silence_and_full_scale() {
        let levels = frame_levels_db(&[0.0; FRAME_SAMPLES * 2]);
        assert_eq!(levels, vec![-120.0, -120.0]);
        // A full-scale 1 kHz sine has an RMS of -3 dBFS.
        let sine: Vec<f32> = (0..FRAME_SAMPLES * 4)
            .map(|i| (i as f32 * 2.0 * std::f32::consts::PI * 1000.0 / SR as f32).sin())
            .collect();
        let loud = frame_levels_db(&sine);
        assert!((loud[3] + 3.0).abs() < 0.5, "{loud:?}");
    }

    #[test]
    fn steady_rumbling_noise_is_not_sound() {
        // Brown (integrated) noise, like a fan or air conditioning: it swings
        // a lot in level below 150 Hz, which the high-pass takes out.
        let white = noise(60 * SR, 0.05, 9);
        let mut level = 0.0f32;
        let audio: Vec<f32> = white
            .iter()
            .map(|w| {
                level = level * 0.999 + w;
                level * 0.05
            })
            .collect();
        assert!(sound_regions(&audio, &ReviewConfig::default()).is_empty());
    }

    #[test]
    fn noise_floor_is_a_low_percentile() {
        let levels: Vec<f32> = (0..100).map(|i| -100.0 + i as f32).collect();
        assert_eq!(noise_floor_db(&levels, 10), -91.0);
        assert_eq!(noise_floor_db(&levels, 0), -100.0);
        assert_eq!(noise_floor_db(&[], 10), -120.0);
    }

    #[test]
    fn sound_regions_find_bursts_in_silence() {
        // 10 s silence with loud bursts at 2-4 s and 6-7 s.
        let mut audio = vec![0.0; 10 * SR];
        add(&mut audio, &tone(2 * SR, 0.3), 2 * SR);
        add(&mut audio, &tone(SR, 0.3), 6 * SR);
        let config = ReviewConfig::default();
        let regions = sound_regions(&audio, &config);
        assert_eq!(regions.len(), 2);
        let (s, e) = regions[0];
        // Padded by 300 ms each side.
        assert!((s as f64 / SR as f64 - 1.7).abs() < 0.05, "start {s}");
        assert!((e as f64 / SR as f64 - 4.3).abs() < 0.05, "end {e}");
    }

    #[test]
    fn short_gaps_are_bridged_and_clicks_ignored() {
        let mut audio = vec![0.0; 10 * SR];
        add(&mut audio, &tone(SR, 0.3), SR);
        add(&mut audio, &tone(SR, 0.3), SR * 5 / 2); // 0.5 s gap: bridged
        add(&mut audio, &tone(SR / 20, 0.9), 8 * SR); // 50 ms click: ignored
        let regions = sound_regions(&audio, &ReviewConfig::default());
        assert_eq!(regions.len(), 1, "{regions:?}");
    }

    #[test]
    fn steady_noise_with_louder_speech_like_parts() {
        // Constant hiss (floor) with louder bursts: only the bursts are sound.
        let mut audio = noise(20 * SR, 0.02, 7);
        add(&mut audio, &tone(3 * SR, 0.3), 5 * SR);
        add(&mut audio, &tone(3 * SR, 0.3), 12 * SR);
        let regions = sound_regions(&audio, &ReviewConfig::default());
        assert_eq!(regions.len(), 2, "{regions:?}");
    }

    #[test]
    fn noise_that_is_digital_silence_level_is_never_sound() {
        let audio = noise(20 * SR, 0.0005, 3); // about -72 dBFS
        assert!(sound_regions(&audio, &ReviewConfig::default()).is_empty());
    }

    #[test]
    fn rescue_decision() {
        let c = ReviewConfig::default();
        assert!(should_rescue(3_400.0, 400_000.0, &c)); // the reported case
        assert!(!should_rescue(300_000.0, 400_000.0, &c)); // VAD fine
        assert!(!should_rescue(0.0, 5_000.0, &c)); // too little sound to matter
    }

    #[test]
    fn review_keeps_a_good_vad_result() {
        let mut audio = vec![0.0; 30 * SR];
        add(&mut audio, &tone(20 * SR, 0.3), 5 * SR);
        let vad = vec![segment(5.0, 25.0)];
        let (segments, coverage) = review(&audio, vad, &ReviewConfig::default());
        assert_eq!(coverage.verdict, Verdict::Kept);
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].start_timestamp_ms, 5_000.0);
        assert!(warning_for(&coverage, &ReviewConfig::default()).is_none());
    }

    #[test]
    fn review_rescues_when_vad_drops_audible_audio() {
        // 60 s of loud "speech" in hiss; the VAD kept 3 s of it.
        let mut audio = noise(60 * SR, 0.02, 11);
        add(&mut audio, &tone(50 * SR, 0.3), 5 * SR);
        let vad = vec![segment(10.0, 13.0)];
        let config = ReviewConfig::default();
        let (segments, coverage) = review(&audio, vad, &config);
        assert_eq!(coverage.verdict, Verdict::Rescued);
        assert!(coverage.kept_ms > 49_000.0, "{coverage:?}");
        assert_eq!(segments.len(), 1);
        let s = &segments[0];
        assert_eq!(
            s.samples.len(),
            ((s.end_timestamp_ms - s.start_timestamp_ms) * SR as f64 / 1000.0).round() as usize
        );
        let warning = warning_for(&coverage, &config).unwrap();
        assert!(warning.title.contains("missed"));
        assert!(
            warning.details.contains("3.0 s of 1 min"),
            "{}",
            warning.details
        );
    }

    #[test]
    fn review_rescues_when_vad_found_nothing() {
        let mut audio = noise(30 * SR, 0.02, 5);
        add(&mut audio, &tone(20 * SR, 0.3), 5 * SR);
        let (segments, coverage) = review(&audio, Vec::new(), &ReviewConfig::default());
        assert_eq!(coverage.verdict, Verdict::Rescued);
        assert!(!segments.is_empty());
    }

    #[test]
    fn mostly_silent_recording_warns_without_rescue() {
        // 60 s, 10 s of sound, VAD found all of it: kept, but most is skipped.
        let mut audio = vec![0.0; 60 * SR];
        add(&mut audio, &tone(10 * SR, 0.3), 20 * SR);
        let vad = vec![segment(20.0, 30.0)];
        let config = ReviewConfig::default();
        let (_, coverage) = review(&audio, vad, &config);
        assert_eq!(coverage.verdict, Verdict::Kept);
        let warning = warning_for(&coverage, &config).unwrap();
        assert!(warning.title.contains("skipped"));
        assert!(
            warning.details.contains("10.0 s of 1 min"),
            "{}",
            warning.details
        );
    }

    #[test]
    fn empty_audio_is_harmless() {
        let (segments, coverage) = review(&[], Vec::new(), &ReviewConfig::default());
        assert!(segments.is_empty());
        assert_eq!(coverage.verdict, Verdict::Kept);
        assert!(warning_for(&coverage, &ReviewConfig::default()).is_none());
    }

    /// End to end with the real Silero model: loud audible sound in hiss
    /// must reach the engine, whether the VAD accepts it or the review
    /// rescues it.
    #[test]
    fn audible_sound_in_hiss_survives_vad_and_review() {
        let mut audio = noise(40 * SR, 0.02, 13);
        add(&mut audio, &tone(30 * SR, 0.3), 5 * SR);
        let vad = crate::audio::vad::get_speech_chunks_with_tuning(
            &audio,
            crate::audio::vad::VadTuning::padded(2000),
            |_, _| true,
        )
        .unwrap();
        let (segments, _) = review_vad_result(&audio, vad);
        assert!(
            speech_ms(&segments) >= 24_000.0,
            "kept {} ms",
            speech_ms(&segments)
        );
    }

    #[test]
    fn durations_read_naturally() {
        assert_eq!(format_duration(3_400.0), "3.4 s");
        assert_eq!(format_duration(410_000.0), "6 min 50 s");
        assert_eq!(format_duration(120_000.0), "2 min");
        assert_eq!(format_duration(3_720_000.0), "1 h 2 min");
    }
}
