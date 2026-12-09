//! Cleaning up the raw speech spans a voice detector reports.

use super::{Ms, SpeechSpan};

/// Sorts spans, clamps them to the recording, drops empty ones and merges
/// any that touch or overlap. Planners can then rely on a strictly
/// increasing list in which every neighbouring pair is separated by a gap.
pub(crate) fn normalize(speech: &[SpeechSpan], total_ms: Ms) -> Vec<SpeechSpan> {
    let mut spans: Vec<SpeechSpan> = speech
        .iter()
        .map(|s| SpeechSpan::new(s.start_ms.min(total_ms), s.end_ms.min(total_ms)))
        .filter(|s| s.end_ms > s.start_ms)
        .collect();
    spans.sort_by_key(|s| (s.start_ms, s.end_ms));

    let mut merged: Vec<SpeechSpan> = Vec::with_capacity(spans.len());
    for span in spans {
        match merged.last_mut() {
            Some(last) if span.start_ms <= last.end_ms => {
                last.end_ms = last.end_ms.max(span.end_ms);
            }
            _ => merged.push(span),
        }
    }
    merged
}

/// Splits normalized spans into runs separated by silences of at least
/// `min_gap_ms`. Shorter silences stay inside a run.
pub(crate) fn split_at_gaps(spans: &[SpeechSpan], min_gap_ms: Ms) -> Vec<&[SpeechSpan]> {
    let mut runs = Vec::new();
    let mut from = 0;
    for i in 1..spans.len() {
        if gap_between(&spans[i - 1], &spans[i]) >= min_gap_ms {
            runs.push(&spans[from..i]);
            from = i;
        }
    }
    if from < spans.len() {
        runs.push(&spans[from..]);
    }
    runs
}

/// Silence between two neighbouring normalized spans.
pub(crate) fn gap_between(earlier: &SpeechSpan, later: &SpeechSpan) -> Ms {
    later.start_ms.saturating_sub(earlier.end_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(start_ms: Ms, end_ms: Ms) -> SpeechSpan {
        SpeechSpan::new(start_ms, end_ms)
    }

    #[test]
    fn normalize_sorts_merges_clamps_and_drops_empty_spans() {
        let raw = [
            span(5_000, 6_000),
            span(1_000, 2_000),
            span(1_500, 3_000),   // overlaps the previous one
            span(3_000, 3_500),   // touches it
            span(4_000, 4_000),   // empty
            span(9_000, 12_000),  // runs past the end
            span(20_000, 21_000), // entirely past the end
        ];
        assert_eq!(
            normalize(&raw, 10_000),
            vec![span(1_000, 3_500), span(5_000, 6_000), span(9_000, 10_000)]
        );
    }

    #[test]
    fn split_at_gaps_keeps_short_silences_inside_a_run() {
        let spans = [
            span(0, 1_000),
            span(1_200, 2_000), // 200 ms gap: same run
            span(7_000, 8_000), // 5 s gap: new run
        ];
        let runs = split_at_gaps(&spans, 5_000);
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0], &spans[..2]);
        assert_eq!(runs[1], &spans[2..]);
    }

    #[test]
    fn split_at_gaps_of_nothing_is_nothing() {
        assert!(split_at_gaps(&[], 1_000).is_empty());
    }
}
