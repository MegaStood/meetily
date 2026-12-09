//! The hybrid planner: long chunks for context, cuts only where nobody is
//! speaking, overlap only when speech never pauses.
//!
//! 1. Silences of `max_inner_gap_ms` or more always end a chunk and are left
//!    out, so the model is not asked to transcribe dead air.
//! 2. Between such silences, speech is packed into chunks of up to
//!    `target_span_ms`. When a chunk has to end, the planner looks through
//!    the last third of the span for the latest pause that satisfies the
//!    first rung of `pause_ladder_ms`, then the next rung, and so on. If the
//!    last third has no usable pause it repeats the search earlier in the
//!    span.
//! 3. If there is no usable pause at all, the chunk is cut at the full span
//!    and the next chunk starts `overlap_ms` earlier, so no word is lost and
//!    the two texts can be stitched.

use serde::{Deserialize, Serialize};

use super::spans::{gap_between, normalize, split_at_gaps};
use super::{Chunk, ChunkPlanner, ConfigError, Ms, Seam, SpeechSpan};

/// Shortest time span the planner accepts.
pub const MIN_TARGET_SPAN_MS: Ms = 10_000;

/// Longest time span the planner accepts. Qwen3-ForcedAligner, which supplies
/// word timestamps, takes at most 300 s of audio per pass.
pub const MAX_TARGET_SPAN_MS: Ms = 300_000;

/// Settings for [`HybridPlanner`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HybridConfig {
    /// The "time span" setting: no chunk is longer than this.
    pub target_span_ms: Ms,
    /// Pause lengths to look for when a chunk has to end, best first. A pause
    /// shorter than the last rung is never used as a cut.
    pub pause_ladder_ms: Vec<Ms>,
    /// A silence at least this long always ends a chunk and is not sent to
    /// the model.
    pub max_inner_gap_ms: Ms,
    /// Audio shared by two chunks when speech has no usable pause.
    pub overlap_ms: Ms,
    /// Silence kept around speech at a chunk edge so the first and last
    /// sounds are not clipped. Never more than half of the pause it sits in.
    pub edge_pad_ms: Ms,
}

impl Default for HybridConfig {
    fn default() -> Self {
        Self {
            target_span_ms: 60_000,
            pause_ladder_ms: vec![2_000, 500, 200],
            max_inner_gap_ms: 5_000,
            overlap_ms: 4_000,
            edge_pad_ms: 200,
        }
    }
}

impl HybridConfig {
    /// The longest chunk these settings can produce.
    pub fn max_chunk_ms(&self) -> Ms {
        self.target_span_ms
    }

    /// Speech a chunk may hold between its first and last boundary. Edge
    /// padding is added on top, and the sum never exceeds the target span.
    fn budget_ms(&self) -> Ms {
        self.target_span_ms.saturating_sub(2 * self.edge_pad_ms)
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        if !(MIN_TARGET_SPAN_MS..=MAX_TARGET_SPAN_MS).contains(&self.target_span_ms) {
            return Err(ConfigError::new(
                "target_span_ms",
                format!(
                    "must be between {MIN_TARGET_SPAN_MS} and {MAX_TARGET_SPAN_MS} ms, got {}",
                    self.target_span_ms
                ),
            ));
        }
        if self.pause_ladder_ms.is_empty() {
            return Err(ConfigError::new(
                "pause_ladder_ms",
                "needs at least one pause length",
            ));
        }
        if self.pause_ladder_ms.contains(&0) {
            return Err(ConfigError::new(
                "pause_ladder_ms",
                "pause lengths must be greater than zero",
            ));
        }
        if self
            .pause_ladder_ms
            .windows(2)
            .any(|pair| pair[0] <= pair[1])
        {
            return Err(ConfigError::new(
                "pause_ladder_ms",
                "pause lengths must go from longest to shortest",
            ));
        }
        if self.edge_pad_ms * 4 >= self.target_span_ms {
            return Err(ConfigError::new(
                "edge_pad_ms",
                "must be less than a quarter of the time span",
            ));
        }
        if self.max_inner_gap_ms == 0 || self.max_inner_gap_ms < 2 * self.edge_pad_ms {
            return Err(ConfigError::new(
                "max_inner_gap_ms",
                "must be greater than zero and at least twice the edge padding",
            ));
        }
        if self.overlap_ms == 0 || self.overlap_ms > self.budget_ms() / 2 {
            return Err(ConfigError::new(
                "overlap_ms",
                "must be greater than zero and at most half of the time span",
            ));
        }
        Ok(())
    }
}

/// See the [module documentation](self).
#[derive(Debug, Clone)]
pub struct HybridPlanner {
    cfg: HybridConfig,
    budget_ms: Ms,
    /// Start of the zone, measured from a chunk's start, where a cut is
    /// preferred: the last third of the span.
    preferred_from_ms: Ms,
    /// A pause this early in a chunk is never used as a cut, so continuous
    /// speech is not shredded into tiny chunks.
    min_span_ms: Ms,
}

impl HybridPlanner {
    pub fn new(cfg: HybridConfig) -> Result<Self, ConfigError> {
        cfg.validate()?;
        let budget_ms = cfg.budget_ms();
        Ok(Self {
            preferred_from_ms: budget_ms * 2 / 3,
            min_span_ms: budget_ms / 6,
            budget_ms,
            cfg,
        })
    }

    /// Plans one run of speech that contains no silence long enough to force
    /// a cut. `pad_before` and `pad_after` are the silence the run may keep
    /// at its outer edges.
    fn plan_run(
        &self,
        run: &[SpeechSpan],
        entry_seam: Seam,
        pad_before: Ms,
        pad_after: Ms,
        out: &mut Vec<Chunk>,
    ) {
        let run_end = run[run.len() - 1].end_ms;
        let mut open = OpenChunk {
            start_ms: run[0].start_ms,
            pad_ms: pad_before,
            seam: entry_seam,
        };

        loop {
            if run_end - open.start_ms <= self.budget_ms {
                out.push(open.close_at(run_end + pad_after));
                return;
            }

            open = match self.best_pause(run, open.start_ms) {
                Some(before_pause) => {
                    let gap_ms = gap_between(&run[before_pause], &run[before_pause + 1]);
                    let pad_ms = self.cfg.edge_pad_ms.min(gap_ms / 2);
                    out.push(open.close_at(run[before_pause].end_ms + pad_ms));
                    OpenChunk {
                        start_ms: run[before_pause + 1].start_ms,
                        pad_ms,
                        seam: Seam::Pause { gap_ms },
                    }
                }
                None => {
                    let cut_ms = open.start_ms + self.budget_ms;
                    out.push(open.close_at(cut_ms));
                    OpenChunk {
                        start_ms: cut_ms - self.cfg.overlap_ms,
                        pad_ms: 0,
                        seam: Seam::Overlap {
                            overlap_ms: self.cfg.overlap_ms,
                        },
                    }
                }
            };
        }
    }

    /// Picks the pause to cut at for a chunk starting at `chunk_start_ms`.
    /// Returns the index of the span just before that pause.
    fn best_pause(&self, run: &[SpeechSpan], chunk_start_ms: Ms) -> Option<usize> {
        let earliest = chunk_start_ms + self.min_span_ms;
        let preferred = chunk_start_ms + self.preferred_from_ms;
        let latest = chunk_start_ms + self.budget_ms;

        // Every pause that would give a chunk of acceptable length, as
        // (index of the span before it, where that span ends, pause length).
        let candidates: Vec<(usize, Ms, Ms)> = run
            .windows(2)
            .enumerate()
            .map(|(i, pair)| (i, pair[0].end_ms, gap_between(&pair[0], &pair[1])))
            .skip_while(|&(_, end_ms, _)| end_ms < earliest)
            .take_while(|&(_, end_ms, _)| end_ms <= latest)
            .collect();

        let latest_in = |in_zone: &dyn Fn(Ms) -> bool| {
            self.cfg.pause_ladder_ms.iter().find_map(|&rung_ms| {
                candidates
                    .iter()
                    .rev()
                    .find(|&&(_, end_ms, gap_ms)| in_zone(end_ms) && gap_ms >= rung_ms)
                    .map(|&(index, _, _)| index)
            })
        };

        latest_in(&|end_ms| end_ms >= preferred).or_else(|| latest_in(&|end_ms| end_ms < preferred))
    }
}

impl ChunkPlanner for HybridPlanner {
    fn plan(&self, speech: &[SpeechSpan], total_ms: Ms) -> Vec<Chunk> {
        let spans = normalize(speech, total_ms);
        let runs = split_at_gaps(&spans, self.cfg.max_inner_gap_ms);
        let pad_ms = self.cfg.edge_pad_ms;
        let mut chunks = Vec::new();

        for (i, run) in runs.iter().enumerate() {
            let first = run[0];
            let last = run[run.len() - 1];

            // The silence around a run is shared evenly with its neighbours.
            let (entry_seam, room_before) = match i.checked_sub(1).map(|prev| runs[prev]) {
                None => (Seam::Start, first.start_ms),
                Some(prev) => {
                    let gap_ms = gap_between(&prev[prev.len() - 1], &first);
                    (Seam::Pause { gap_ms }, gap_ms / 2)
                }
            };
            let room_after = match runs.get(i + 1) {
                None => total_ms - last.end_ms,
                Some(next) => gap_between(&last, &next[0]) / 2,
            };

            self.plan_run(
                run,
                entry_seam,
                room_before.min(pad_ms),
                room_after.min(pad_ms),
                &mut chunks,
            );
        }
        chunks
    }
}

/// A chunk whose start is fixed and whose end is still being decided.
struct OpenChunk {
    /// Where the chunk's own content starts, before padding.
    start_ms: Ms,
    pad_ms: Ms,
    seam: Seam,
}

impl OpenChunk {
    fn close_at(&self, end_ms: Ms) -> Chunk {
        Chunk {
            start_ms: self.start_ms.saturating_sub(self.pad_ms),
            end_ms,
            seam: self.seam,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(start_s: Ms, end_s: Ms) -> SpeechSpan {
        SpeechSpan::new(start_s * 1000, end_s * 1000)
    }

    fn planner() -> HybridPlanner {
        HybridPlanner::new(HybridConfig::default()).unwrap()
    }

    fn planner_with_span(span_secs: Ms) -> HybridPlanner {
        HybridPlanner::new(HybridConfig {
            target_span_ms: span_secs * 1000,
            ..HybridConfig::default()
        })
        .unwrap()
    }

    #[test]
    fn no_speech_gives_no_chunks() {
        assert!(planner().plan(&[], 600_000).is_empty());
    }

    #[test]
    fn a_short_recording_is_one_padded_chunk() {
        let chunks = planner().plan(&[span(2, 20), span(21, 40)], 45_000);
        assert_eq!(
            chunks,
            vec![Chunk {
                start_ms: 1_800,
                end_ms: 40_200,
                seam: Seam::Start
            }]
        );
    }

    #[test]
    fn padding_never_leaves_the_recording() {
        let chunks = planner().plan(&[SpeechSpan::new(100, 30_000)], 30_050);
        assert_eq!(chunks[0].start_ms, 0);
        assert_eq!(chunks[0].end_ms, 30_050);
    }

    #[test]
    fn a_long_silence_ends_the_chunk_and_is_left_out() {
        // 20 s of speech, 30 s of silence, 20 s of speech: 70 s in total, yet
        // two chunks, because the silence is not worth sending to the model.
        let chunks = planner().plan(&[span(0, 20), span(50, 70)], 70_000);
        assert_eq!(
            chunks,
            vec![
                Chunk {
                    start_ms: 0,
                    end_ms: 20_200,
                    seam: Seam::Start
                },
                Chunk {
                    start_ms: 49_800,
                    end_ms: 70_000,
                    seam: Seam::Pause { gap_ms: 30_000 }
                },
            ]
        );
    }

    #[test]
    fn a_long_pause_beats_a_later_short_one_in_the_last_third() {
        // Pauses end at 45 s (2.5 s long) and 55 s (0.6 s long). Both sit in
        // the last third of a 60 s span; the first ladder rung picks the
        // longer one even though it comes earlier.
        let speech = [
            SpeechSpan::new(0, 45_000),
            SpeechSpan::new(47_500, 55_000),
            SpeechSpan::new(55_600, 90_000),
        ];
        let chunks = planner().plan(&speech, 90_000);
        assert_eq!(chunks[0].end_ms, 45_200);
        assert_eq!(chunks[1].start_ms, 47_300);
        assert_eq!(chunks[1].seam, Seam::Pause { gap_ms: 2_500 });
    }

    #[test]
    fn among_equally_good_pauses_the_latest_wins() {
        // Two 0.6 s pauses in the last third: cutting later keeps more
        // context in the chunk.
        let speech = [
            SpeechSpan::new(0, 45_000),
            SpeechSpan::new(45_600, 55_000),
            SpeechSpan::new(55_600, 90_000),
        ];
        let chunks = planner().plan(&speech, 90_000);
        assert_eq!(chunks[0].end_ms, 55_200);
        assert_eq!(chunks[1].seam, Seam::Pause { gap_ms: 600 });
    }

    #[test]
    fn a_breath_sized_pause_is_used_when_nothing_longer_exists() {
        let speech = [SpeechSpan::new(0, 50_000), SpeechSpan::new(50_250, 90_000)];
        let chunks = planner().plan(&speech, 90_000);
        assert_eq!(chunks.len(), 2);
        // Padding is capped at half the pause so the chunks meet, not overlap.
        assert_eq!(chunks[0].end_ms, 50_125);
        assert_eq!(chunks[1].start_ms, 50_125);
        assert_eq!(chunks[1].seam, Seam::Pause { gap_ms: 250 });
    }

    #[test]
    fn an_earlier_pause_is_used_when_the_last_third_has_none() {
        // The only pause ends at 25 s, before the preferred zone (40 s on).
        // A clean cut there is better than an overlap at 60 s.
        let speech = [span(0, 25), span(26, 90)];
        let chunks = planner().plan(&speech, 90_000);
        assert_eq!(chunks[0].end_ms, 25_200);
        assert_eq!(chunks[1].seam, Seam::Pause { gap_ms: 1_000 });
    }

    #[test]
    fn a_pause_right_at_the_start_of_a_chunk_is_not_a_cut() {
        // Cutting at 3 s would leave a 3 s chunk with almost no context.
        let speech = [span(0, 3), span(4, 90)];
        let chunks = planner().plan(&speech, 90_000);
        assert_eq!(chunks[0].end_ms, 59_600);
        assert_eq!(chunks[1].seam, Seam::Overlap { overlap_ms: 4_000 });
    }

    #[test]
    fn pauses_shorter_than_the_last_rung_are_ignored() {
        let speech = [SpeechSpan::new(0, 50_000), SpeechSpan::new(50_100, 90_000)];
        let chunks = planner().plan(&speech, 90_000);
        assert_eq!(chunks[1].seam, Seam::Overlap { overlap_ms: 4_000 });
    }

    #[test]
    fn nonstop_speech_is_cut_with_overlap_so_nothing_is_lost() {
        let chunks = planner().plan(&[span(0, 150)], 150_000);
        let bounds: Vec<(Ms, Ms)> = chunks.iter().map(|c| (c.start_ms, c.end_ms)).collect();
        assert_eq!(
            bounds,
            vec![(0, 59_600), (55_600, 115_200), (111_200, 150_000)]
        );
        assert_eq!(chunks[0].seam, Seam::Start);
        for pair in chunks.windows(2) {
            assert_eq!(pair[1].seam, Seam::Overlap { overlap_ms: 4_000 });
            assert_eq!(pair[0].end_ms - pair[1].start_ms, 4_000);
        }
    }

    #[test]
    fn the_time_span_is_adjustable() {
        // Speech with a 1 s pause every 10 s, for 10 minutes.
        let speech: Vec<SpeechSpan> = (0..60).map(|i| span(i * 10, i * 10 + 9)).collect();
        for (span_secs, expected_chunks) in [(30, 20), (60, 10), (120, 5)] {
            let chunks = planner_with_span(span_secs).plan(&speech, 600_000);
            assert_eq!(chunks.len(), expected_chunks, "{span_secs} s span");
            assert!(
                chunks.iter().all(|c| c.duration_ms() <= span_secs * 1000),
                "{span_secs} s span"
            );
            assert!(
                chunks
                    .iter()
                    .skip(1)
                    .all(|c| c.seam == Seam::Pause { gap_ms: 1_000 }),
                "{span_secs} s span"
            );
        }
    }

    #[test]
    fn invalid_settings_are_rejected() {
        let rejects = |cfg: HybridConfig, field: &str| {
            assert_eq!(HybridPlanner::new(cfg).err().unwrap().field, field);
        };
        let base = HybridConfig::default;

        rejects(
            HybridConfig {
                target_span_ms: 9_999,
                ..base()
            },
            "target_span_ms",
        );
        rejects(
            HybridConfig {
                target_span_ms: 300_001,
                ..base()
            },
            "target_span_ms",
        );
        rejects(
            HybridConfig {
                pause_ladder_ms: vec![],
                ..base()
            },
            "pause_ladder_ms",
        );
        rejects(
            HybridConfig {
                pause_ladder_ms: vec![500, 2_000],
                ..base()
            },
            "pause_ladder_ms",
        );
        rejects(
            HybridConfig {
                pause_ladder_ms: vec![500, 0],
                ..base()
            },
            "pause_ladder_ms",
        );
        rejects(
            HybridConfig {
                edge_pad_ms: 15_000,
                ..base()
            },
            "edge_pad_ms",
        );
        rejects(
            HybridConfig {
                max_inner_gap_ms: 300,
                ..base()
            },
            "max_inner_gap_ms",
        );
        rejects(
            HybridConfig {
                overlap_ms: 40_000,
                ..base()
            },
            "overlap_ms",
        );
        rejects(
            HybridConfig {
                overlap_ms: 0,
                ..base()
            },
            "overlap_ms",
        );
    }

    #[test]
    fn the_whole_accepted_range_of_time_spans_works_with_default_settings() {
        for span_secs in [10, 30, 60, 120, 300] {
            let chunks = planner_with_span(span_secs).plan(&[span(0, 1_000)], 1_000_000);
            assert!(chunks.len() > 1);
        }
    }

    /// Small deterministic generator so the layouts below are reproducible
    /// without a dependency on a random-number crate.
    struct Lcg(u64);

    impl Lcg {
        fn below(&mut self, bound: u64) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 33) % bound
        }
    }

    /// A recording made of speech bursts and silences of very mixed lengths.
    fn random_speech(seed: u64) -> (Vec<SpeechSpan>, Ms) {
        let mut rng = Lcg(seed);
        let mut spans = Vec::new();
        let mut now: Ms = rng.below(3_000);
        for _ in 0..rng.below(80) + 1 {
            let speech_ms = match rng.below(10) {
                0 => 60_000 + rng.below(240_000), // a monologue
                _ => 300 + rng.below(15_000),
            };
            spans.push(SpeechSpan::new(now, now + speech_ms));
            now += speech_ms;
            now += match rng.below(10) {
                0 => 5_000 + rng.below(60_000), // dead air
                1..=3 => 500 + rng.below(4_000),
                _ => 50 + rng.below(450),
            };
        }
        (spans, now)
    }

    #[test]
    fn invariants_hold_for_many_random_recordings() {
        for seed in 0..300 {
            let (speech, total_ms) = random_speech(seed);
            for span_secs in [15, 60, 180] {
                let cfg = HybridConfig {
                    target_span_ms: span_secs * 1000,
                    ..HybridConfig::default()
                };
                let chunks = HybridPlanner::new(cfg.clone())
                    .unwrap()
                    .plan(&speech, total_ms);
                let context = format!("seed {seed}, {span_secs} s span");

                assert_eq!(chunks[0].seam, Seam::Start, "{context}");
                for chunk in &chunks {
                    assert!(chunk.start_ms < chunk.end_ms, "{context}");
                    assert!(chunk.end_ms <= total_ms, "{context}");
                    assert!(chunk.duration_ms() <= cfg.target_span_ms, "{context}");
                }

                // Neighbours share audio exactly when the seam says so.
                for pair in chunks.windows(2) {
                    match pair[1].seam {
                        Seam::Overlap { overlap_ms } => {
                            assert_eq!(pair[0].end_ms - pair[1].start_ms, overlap_ms, "{context}")
                        }
                        Seam::Pause { .. } => {
                            assert!(pair[0].end_ms <= pair[1].start_ms, "{context}")
                        }
                        other => panic!("unexpected seam {other:?} ({context})"),
                    }
                }

                // Every millisecond of speech reaches the model.
                for s in &speech {
                    let mut covered_to = s.start_ms;
                    for chunk in &chunks {
                        if chunk.start_ms <= covered_to && chunk.end_ms > covered_to {
                            covered_to = chunk.end_ms;
                        }
                    }
                    assert!(
                        covered_to >= s.end_ms,
                        "speech {s:?} not covered ({context})"
                    );
                }

                // No chunk swallows a silence long enough to force a cut.
                for pair in speech.windows(2) {
                    if gap_between(&pair[0], &pair[1]) >= cfg.max_inner_gap_ms {
                        assert!(
                            !chunks
                                .iter()
                                .any(|c| c.start_ms <= pair[0].end_ms
                                    && c.end_ms >= pair[1].start_ms),
                            "{context}"
                        );
                    }
                }
            }
        }
    }
}
