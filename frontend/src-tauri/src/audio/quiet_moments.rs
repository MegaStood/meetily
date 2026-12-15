//! Quiet moments inside detected speech, found from loudness, so that a long
//! recording can be cut cleanly where the speech detector reports no pause.
//!
//! A planner cuts only at the gaps between the speech spans it is given.
//! When a span runs on for longer than a piece may last, the planner has to
//! overlap two pieces, and the shared seconds are transcribed twice. If the
//! model writes those seconds differently in the two pieces (other kanji,
//! kana for kanji, a misheard word), the repeat cannot be recognised in the
//! text and stays in the transcript.
//!
//! Long spans without gaps are common in two cases:
//!
//! - the rescue in `speech_coverage` bridges every gap shorter than a second
//!   and pads each sound region, so a noisy recording arrives as a few very
//!   long spans;
//! - the VAD can hear continuous speech in steady noise.
//!
//! [`split_at_quiet_moments`] looks inside each span for stretches that are
//! quiet for long enough to cut at (a breath, the gap between two sentences)
//! and reports them as short gaps. The pieces still cover the same audio:
//! the gaps are far shorter than the silence that makes a planner leave
//! audio out.
//!
//! Plain data in, plain data out: the loudness of each 30 ms frame comes from
//! `speech_coverage::frame_levels_db`.

use memo_core::chunking::{Ms, SpeechSpan};

use super::speech_coverage::{noise_floor_db, FRAME_MS};

/// Limits of the search. [`QuietConfig::default`] holds the shipped values.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct QuietConfig {
    /// Shortest quiet stretch that counts. The hybrid planner's smallest
    /// usable pause is 200 ms.
    pub min_quiet_ms: Ms,
    /// A frame is quiet when it is no louder than this share of the span's
    /// frames (a percentile, 0..=100) ...
    pub span_percentile: usize,
    /// ... or no louder than the recording's noise floor plus this many dB.
    pub above_floor_db: f32,
    /// And in either case at least this many dB below the span's median,
    /// so steady sound without dips never counts as quiet.
    pub min_drop_db: f32,
    /// Percentile of all frame levels taken as the noise floor.
    pub floor_percentile: usize,
    /// Longest gap reported for one quiet stretch. Longer stretches are
    /// reported by their middle part, so no planner treats them as silence
    /// to leave out.
    pub max_gap_ms: Ms,
    /// Spans shorter than this are left alone: a planner never needs to cut
    /// them.
    pub min_span_ms: Ms,
}

impl Default for QuietConfig {
    fn default() -> Self {
        Self {
            min_quiet_ms: 210,
            span_percentile: 15,
            above_floor_db: 6.0,
            min_drop_db: 3.0,
            floor_percentile: 10,
            max_gap_ms: 1_000,
            min_span_ms: 5_000,
        }
    }
}

/// Splits each long span at its quiet moments. `levels_db` is the loudness
/// of every 30 ms frame of the whole recording.
///
/// The result covers the same time as `spans`, minus the reported gaps.
pub(crate) fn split_at_quiet_moments(
    spans: &[SpeechSpan],
    levels_db: &[f32],
    config: &QuietConfig,
) -> Vec<SpeechSpan> {
    let floor_threshold =
        noise_floor_db(levels_db, config.floor_percentile) + config.above_floor_db;

    let mut out = Vec::with_capacity(spans.len());
    for span in spans {
        if span.duration_ms() < config.min_span_ms {
            out.push(*span);
            continue;
        }
        let gaps = quiet_gaps(span, levels_db, floor_threshold, config);
        let mut start_ms = span.start_ms;
        for (gap_start, gap_end) in gaps {
            out.push(SpeechSpan::new(start_ms, gap_start));
            start_ms = gap_end;
        }
        out.push(SpeechSpan::new(start_ms, span.end_ms));
    }
    out
}

/// The quiet stretches strictly inside `span`, as `(start_ms, end_ms)`,
/// in order. Stretches touching the span's edges are not cuts and are
/// ignored.
fn quiet_gaps(
    span: &SpeechSpan,
    levels_db: &[f32],
    floor_threshold: f32,
    config: &QuietConfig,
) -> Vec<(Ms, Ms)> {
    // Frames lying wholly inside the span.
    let first = span.start_ms.div_ceil(FRAME_MS) as usize;
    let last = ((span.end_ms / FRAME_MS) as usize).min(levels_db.len());
    if last <= first + 2 {
        return Vec::new();
    }
    let frames = &levels_db[first..last];
    let threshold = floor_threshold
        .max(noise_floor_db(frames, config.span_percentile))
        .min(noise_floor_db(frames, 50) - config.min_drop_db);
    let min_frames = config.min_quiet_ms.div_ceil(FRAME_MS) as usize;

    let mut gaps = Vec::new();
    let mut run_start: Option<usize> = None;
    for (i, level) in frames.iter().enumerate() {
        match (*level <= threshold, run_start) {
            (true, None) => run_start = Some(i),
            (false, Some(start)) => {
                // A run that starts at the span's first frame is an edge.
                if start > 0 && i - start >= min_frames {
                    gaps.push(to_gap(first + start, first + i, config.max_gap_ms));
                }
                run_start = None;
            }
            _ => {}
        }
    }
    // A run still open at the end touches the span's edge: not a cut.
    gaps
}

/// A quiet run of frames `[start, end)` as a gap in ms, centred and capped.
fn to_gap(start_frame: usize, end_frame: usize, max_gap_ms: Ms) -> (Ms, Ms) {
    let start_ms = start_frame as Ms * FRAME_MS;
    let end_ms = end_frame as Ms * FRAME_MS;
    let excess = (end_ms - start_ms).saturating_sub(max_gap_ms);
    (start_ms + excess / 2, end_ms - (excess - excess / 2))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOUD: f32 = -20.0;
    const QUIET: f32 = -45.0;
    const NOISE: f32 = -50.0;

    /// Frame levels for a recording described as (level, milliseconds)
    /// stretches. Lengths must be multiples of 30 ms.
    fn levels(parts: &[(f32, u64)]) -> Vec<f32> {
        parts
            .iter()
            .flat_map(|&(level, ms)| {
                assert_eq!(ms % FRAME_MS, 0, "{ms} ms is not whole frames");
                std::iter::repeat(level).take((ms / FRAME_MS) as usize)
            })
            .collect()
    }

    fn span(start_ms: Ms, end_ms: Ms) -> SpeechSpan {
        SpeechSpan::new(start_ms, end_ms)
    }

    fn total_ms(spans: &[SpeechSpan]) -> Ms {
        spans.iter().map(|s| s.duration_ms()).sum()
    }

    #[test]
    fn a_breath_inside_a_long_span_becomes_a_gap() {
        // 9 s of speech, a 300 ms breath, 9 s of speech; the span covers all.
        let levels = levels(&[(LOUD, 9_000), (QUIET, 300), (LOUD, 9_000)]);
        let spans = split_at_quiet_moments(&[span(0, 18_300)], &levels, &QuietConfig::default());
        assert_eq!(spans, vec![span(0, 9_000), span(9_300, 18_300)]);
    }

    #[test]
    fn a_bridged_gap_in_a_rescued_noisy_region_becomes_a_gap() {
        // The rescue joined these two sentences over a 600 ms gap of noise.
        let levels = levels(&[
            (NOISE, 3_000),
            (LOUD, 12_000),
            (NOISE, 600),
            (LOUD, 12_000),
            (NOISE, 3_000),
        ]);
        let spans =
            split_at_quiet_moments(&[span(2_700, 27_900)], &levels, &QuietConfig::default());
        assert_eq!(spans, vec![span(2_700, 15_000), span(15_600, 27_900)]);
    }

    #[test]
    fn gaps_between_words_are_too_short_to_count() {
        // Words of 300 ms separated by 90 ms dips, for 12 s.
        let pattern: Vec<(f32, u64)> = (0..30).flat_map(|_| [(LOUD, 300), (QUIET, 90)]).collect();
        let levels = levels(&pattern);
        let original = [span(0, 11_700)];
        let spans = split_at_quiet_moments(&original, &levels, &QuietConfig::default());
        assert_eq!(spans, original);
    }

    #[test]
    fn quiet_at_the_edges_of_a_span_is_not_a_cut() {
        let levels = levels(&[(QUIET, 600), (LOUD, 9_000), (QUIET, 600)]);
        let original = [span(0, 10_200)];
        let spans = split_at_quiet_moments(&original, &levels, &QuietConfig::default());
        assert_eq!(spans, original);
    }

    #[test]
    fn short_spans_are_left_alone() {
        let levels = levels(&[(LOUD, 2_010), (QUIET, 300), (LOUD, 2_010)]);
        let original = [span(0, 4_320)];
        let spans = split_at_quiet_moments(&original, &levels, &QuietConfig::default());
        assert_eq!(spans, original);
    }

    #[test]
    fn a_long_quiet_stretch_is_reported_by_its_middle_second() {
        let levels = levels(&[(LOUD, 6_000), (NOISE, 3_000), (LOUD, 6_000)]);
        let spans = split_at_quiet_moments(&[span(0, 15_000)], &levels, &QuietConfig::default());
        assert_eq!(spans, vec![span(0, 7_000), span(8_000, 15_000)]);
    }

    #[test]
    fn steady_sound_without_any_dip_stays_one_span() {
        let levels = levels(&[(LOUD, 30_000)]);
        let original = [span(0, 30_000)];
        let spans = split_at_quiet_moments(&original, &levels, &QuietConfig::default());
        assert_eq!(spans, original);
    }

    #[test]
    fn the_quietest_moments_count_even_above_the_noise_floor() {
        // Loud background (a cafe): the pauses never get near the floor of
        // the quiet start, but they are the quietest part of the speech.
        let mut parts = vec![(NOISE - 20.0, 3_000)];
        for _ in 0..6 {
            parts.push((LOUD, 4_500));
            parts.push((LOUD - 8.0, 300));
        }
        let levels = levels(&parts);
        let spans =
            split_at_quiet_moments(&[span(3_000, 31_800)], &levels, &QuietConfig::default());
        assert_eq!(spans.len(), 6, "{spans:?}");
        assert_eq!(total_ms(&spans), 28_800 - 5 * 300);
    }

    #[test]
    fn spans_without_levels_are_kept() {
        let original = [span(0, 20_000), span(25_000, 26_000)];
        assert_eq!(
            split_at_quiet_moments(&original, &[], &QuietConfig::default()),
            original
        );
    }
}
