//! The pause-split planner, modelled on Meetily's file import so it can be
//! compared against the other modes.
//!
//! A silence of `redemption_ms` or more ends a segment. A segment longer than
//! `max_segment_ms` is split again near every multiple of that length.
//!
//! Meetily chooses those extra split points by scanning the samples for the
//! quietest 100 ms. A planner sees no samples, so this one uses the longest
//! detected pause inside the same search window instead. When the window has
//! no pause, both make a cut straight through speech with nothing shared
//! between the two pieces, which is reported as [`Seam::HardCut`].

use serde::{Deserialize, Serialize};

use super::spans::{gap_between, normalize, split_at_gaps};
use super::{Chunk, ChunkPlanner, ConfigError, Ms, Seam, SpeechSpan};

/// Meetily never searches for a split point in the first second of a piece.
const MIN_PIECE_MS: Ms = 1_000;

/// Settings for [`PauseSplitPlanner`]. The defaults are the values Meetily's
/// file import uses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PauseSplitConfig {
    /// A silence at least this long ends a segment.
    pub redemption_ms: Ms,
    /// Segments longer than this are split again.
    pub max_segment_ms: Ms,
    /// How far around the ideal split point to look for a pause.
    pub search_radius_ms: Ms,
    /// How far past the ideal split point a cut without a pause is placed.
    pub hard_cut_extension_ms: Ms,
}

impl Default for PauseSplitConfig {
    fn default() -> Self {
        Self {
            redemption_ms: 2_000,
            max_segment_ms: 25_000,
            search_radius_ms: 3_000,
            hard_cut_extension_ms: 1_000,
        }
    }
}

impl PauseSplitConfig {
    /// The longest chunk these settings can produce.
    pub fn max_chunk_ms(&self) -> Ms {
        self.max_segment_ms + self.search_radius_ms.max(self.hard_cut_extension_ms)
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.redemption_ms == 0 {
            return Err(ConfigError::new(
                "redemption_ms",
                "must be greater than zero",
            ));
        }
        if self.max_segment_ms <= self.search_radius_ms + MIN_PIECE_MS {
            return Err(ConfigError::new(
                "max_segment_ms",
                "must be more than one second longer than the search radius",
            ));
        }
        Ok(())
    }
}

/// See the [module documentation](self).
#[derive(Debug, Clone)]
pub struct PauseSplitPlanner {
    cfg: PauseSplitConfig,
}

impl PauseSplitPlanner {
    pub fn new(cfg: PauseSplitConfig) -> Result<Self, ConfigError> {
        cfg.validate()?;
        Ok(Self { cfg })
    }

    fn split_segment(&self, segment: &[SpeechSpan], entry_seam: Seam, out: &mut Vec<Chunk>) {
        let segment_end = segment[segment.len() - 1].end_ms;
        let mut start_ms = segment[0].start_ms;
        let mut seam = entry_seam;

        while segment_end - start_ms > self.cfg.max_segment_ms {
            let ideal_ms = start_ms + self.cfg.max_segment_ms;
            let (cut_ms, next_seam) = match self.pause_near(segment, start_ms, ideal_ms) {
                Some((middle_ms, gap_ms)) => (middle_ms, Seam::Pause { gap_ms }),
                None => (
                    (ideal_ms + self.cfg.hard_cut_extension_ms).min(segment_end),
                    Seam::HardCut,
                ),
            };
            out.push(Chunk {
                start_ms,
                end_ms: cut_ms,
                seam,
            });
            start_ms = cut_ms;
            seam = next_seam;
        }

        if start_ms < segment_end {
            out.push(Chunk {
                start_ms,
                end_ms: segment_end,
                seam,
            });
        }
    }

    /// The longest pause whose middle lies in the search window around
    /// `ideal_ms`, as (middle of the pause, pause length). Of equally long
    /// pauses the one nearest the ideal point wins.
    fn pause_near(&self, segment: &[SpeechSpan], start_ms: Ms, ideal_ms: Ms) -> Option<(Ms, Ms)> {
        let window_start = ideal_ms
            .saturating_sub(self.cfg.search_radius_ms)
            .max(start_ms + MIN_PIECE_MS);
        let window_end = ideal_ms + self.cfg.search_radius_ms;

        segment
            .windows(2)
            .map(|pair| {
                let gap_ms = gap_between(&pair[0], &pair[1]);
                (pair[0].end_ms + gap_ms / 2, gap_ms)
            })
            .filter(|&(middle_ms, _)| (window_start..=window_end).contains(&middle_ms))
            .max_by_key(|&(middle_ms, gap_ms)| {
                (gap_ms, std::cmp::Reverse(middle_ms.abs_diff(ideal_ms)))
            })
    }
}

impl ChunkPlanner for PauseSplitPlanner {
    fn plan(&self, speech: &[SpeechSpan], total_ms: Ms) -> Vec<Chunk> {
        let spans = normalize(speech, total_ms);
        let segments = split_at_gaps(&spans, self.cfg.redemption_ms);
        let mut chunks = Vec::new();

        for (i, segment) in segments.iter().enumerate() {
            let entry_seam = match i.checked_sub(1).map(|prev| segments[prev]) {
                None => Seam::Start,
                Some(prev) => Seam::Pause {
                    gap_ms: gap_between(&prev[prev.len() - 1], &segment[0]),
                },
            };
            self.split_segment(segment, entry_seam, &mut chunks);
        }
        chunks
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(start_s: Ms, end_s: Ms) -> SpeechSpan {
        SpeechSpan::new(start_s * 1000, end_s * 1000)
    }

    fn planner() -> PauseSplitPlanner {
        PauseSplitPlanner::new(PauseSplitConfig::default()).unwrap()
    }

    #[test]
    fn a_two_second_silence_ends_a_segment_and_a_shorter_one_does_not() {
        let speech = [
            span(0, 5),
            SpeechSpan::new(6_000, 10_000),  // 1 s gap: same segment
            SpeechSpan::new(12_000, 15_000), // 2 s gap: new segment
        ];
        let chunks = planner().plan(&speech, 15_000);
        assert_eq!(
            chunks,
            vec![
                Chunk {
                    start_ms: 0,
                    end_ms: 10_000,
                    seam: Seam::Start
                },
                Chunk {
                    start_ms: 12_000,
                    end_ms: 15_000,
                    seam: Seam::Pause { gap_ms: 2_000 }
                },
            ]
        );
    }

    #[test]
    fn a_long_segment_is_split_in_the_middle_of_the_longest_nearby_pause() {
        // Pauses of 0.4 s (ending 23.4 s) and 1 s (ending 27 s) both lie
        // within 3 s of the 25 s mark. The longer one wins.
        let speech = [
            SpeechSpan::new(0, 23_000),
            SpeechSpan::new(23_400, 26_000),
            SpeechSpan::new(27_000, 40_000),
        ];
        let chunks = planner().plan(&speech, 40_000);
        assert_eq!(
            chunks,
            vec![
                Chunk {
                    start_ms: 0,
                    end_ms: 26_500,
                    seam: Seam::Start
                },
                Chunk {
                    start_ms: 26_500,
                    end_ms: 40_000,
                    seam: Seam::Pause { gap_ms: 1_000 }
                },
            ]
        );
    }

    #[test]
    fn nonstop_speech_is_cut_through_with_nothing_shared() {
        let chunks = planner().plan(&[span(0, 60)], 60_000);
        assert_eq!(
            chunks,
            vec![
                Chunk {
                    start_ms: 0,
                    end_ms: 26_000,
                    seam: Seam::Start
                },
                Chunk {
                    start_ms: 26_000,
                    end_ms: 52_000,
                    seam: Seam::HardCut
                },
                Chunk {
                    start_ms: 52_000,
                    end_ms: 60_000,
                    seam: Seam::HardCut
                },
            ]
        );
    }

    #[test]
    fn a_hard_cut_never_produces_an_empty_chunk() {
        // 25.5 s: the hard cut would land at 26 s, past the end.
        let chunks = planner().plan(&[SpeechSpan::new(0, 25_500)], 25_500);
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].end_ms, 25_500);
    }

    #[test]
    fn invalid_settings_are_rejected() {
        let zero_redemption = PauseSplitConfig {
            redemption_ms: 0,
            ..PauseSplitConfig::default()
        };
        assert_eq!(
            PauseSplitPlanner::new(zero_redemption).err().unwrap().field,
            "redemption_ms"
        );

        let tiny_segment = PauseSplitConfig {
            max_segment_ms: 4_000,
            ..PauseSplitConfig::default()
        };
        assert_eq!(
            PauseSplitPlanner::new(tiny_segment).err().unwrap().field,
            "max_segment_ms"
        );
    }
}
