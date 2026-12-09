//! One settings object for every splitting mode, plus the factory that turns
//! it into a planner.

use std::fmt;

use serde::{Deserialize, Serialize};

use super::{
    Chunk, ChunkPlanner, FixedOverlapConfig, FixedOverlapPlanner, HybridConfig, HybridPlanner, Ms,
    PauseSplitConfig, PauseSplitPlanner, SpeechSpan,
};

/// A setting that cannot be used, with the reason in plain words so it can be
/// shown next to the field in a settings screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError {
    pub field: &'static str,
    pub reason: String,
}

impl ConfigError {
    pub(crate) fn new(field: &'static str, reason: impl Into<String>) -> Self {
        Self {
            field,
            reason: reason.into(),
        }
    }
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "invalid splitter setting `{}`: {}",
            self.field, self.reason
        )
    }
}

impl std::error::Error for ConfigError {}

/// Which planner cuts the recording.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SplitMode {
    #[default]
    Hybrid,
    PauseSplit,
    FixedOverlap,
}

/// Everything needed to split a recording. Each mode keeps its own settings,
/// so switching modes for a comparison never loses the other modes' values.
/// Missing fields fall back to their defaults when deserializing.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SplitterConfig {
    pub mode: SplitMode,
    pub hybrid: HybridConfig,
    pub pause_split: PauseSplitConfig,
    pub fixed_overlap: FixedOverlapConfig,
}

impl SplitterConfig {
    /// Hybrid mode with the given time span in seconds and every other
    /// setting at its default.
    pub fn hybrid_with_span_secs(span_secs: u32) -> Self {
        Self {
            mode: SplitMode::Hybrid,
            hybrid: HybridConfig {
                target_span_ms: Ms::from(span_secs) * 1000,
                ..HybridConfig::default()
            },
            ..Self::default()
        }
    }

    /// Builds the planner for the selected mode, validating its settings.
    pub fn planner(&self) -> Result<Box<dyn ChunkPlanner>, ConfigError> {
        Ok(match self.mode {
            SplitMode::Hybrid => Box::new(HybridPlanner::new(self.hybrid.clone())?),
            SplitMode::PauseSplit => Box::new(PauseSplitPlanner::new(self.pause_split.clone())?),
            SplitMode::FixedOverlap => {
                Box::new(FixedOverlapPlanner::new(self.fixed_overlap.clone())?)
            }
        })
    }

    /// The longest chunk the selected mode can produce. Use it to size the
    /// model's context window before transcription starts.
    pub fn max_chunk_ms(&self) -> Ms {
        match self.mode {
            SplitMode::Hybrid => self.hybrid.max_chunk_ms(),
            SplitMode::PauseSplit => self.pause_split.max_chunk_ms(),
            SplitMode::FixedOverlap => self.fixed_overlap.max_chunk_ms(),
        }
    }

    /// The shortest pause the selected mode can make use of. The voice
    /// detector feeding the planner should report pauses down to this length,
    /// otherwise the planner never sees them.
    pub fn min_pause_ms(&self) -> Ms {
        match self.mode {
            SplitMode::Hybrid => self
                .hybrid
                .pause_ladder_ms
                .iter()
                .copied()
                .min()
                .unwrap_or(DEFAULT_MIN_PAUSE_MS),
            SplitMode::PauseSplit | SplitMode::FixedOverlap => DEFAULT_MIN_PAUSE_MS,
        }
    }

    /// The same settings, with the selected mode's chunk length reduced where
    /// needed so that no chunk is longer than `max_chunk_ms`. Use it for a
    /// model with a fixed input window. Settings that already fit are
    /// returned unchanged. A limit too small for the mode yields settings
    /// that [`SplitterConfig::planner`] rejects.
    pub fn limited_to(&self, max_chunk_ms: Ms) -> Self {
        let mut limited = self.clone();
        if self.max_chunk_ms() <= max_chunk_ms {
            return limited;
        }
        match self.mode {
            SplitMode::Hybrid => limited.hybrid.target_span_ms = max_chunk_ms,
            SplitMode::PauseSplit => {
                let extra = self.pause_split.max_chunk_ms() - self.pause_split.max_segment_ms;
                limited.pause_split.max_segment_ms = max_chunk_ms.saturating_sub(extra);
            }
            SplitMode::FixedOverlap => {
                let extra = self.fixed_overlap.max_chunk_ms() - self.fixed_overlap.stride_ms;
                limited.fixed_overlap.stride_ms = max_chunk_ms.saturating_sub(extra);
            }
        }
        limited
    }
}

/// Pause length requested from the voice detector by modes that have no
/// setting for it.
const DEFAULT_MIN_PAUSE_MS: Ms = 200;

/// Convenience wrapper: validate `config`, build its planner and plan.
pub fn plan_chunks(
    config: &SplitterConfig,
    speech: &[SpeechSpan],
    total_ms: Ms,
) -> Result<Vec<Chunk>, ConfigError> {
    Ok(config.planner()?.plan(speech, total_ms))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chunking::Seam;

    #[test]
    fn defaults_are_hybrid_with_a_60_second_span() {
        let config = SplitterConfig::default();
        assert_eq!(config.mode, SplitMode::Hybrid);
        assert_eq!(config.hybrid.target_span_ms, 60_000);
        assert_eq!(config.max_chunk_ms(), 60_000);
    }

    #[test]
    fn empty_json_gives_defaults_and_partial_json_overrides_one_field() {
        let from_empty: SplitterConfig = serde_json::from_str("{}").unwrap();
        assert_eq!(from_empty, SplitterConfig::default());

        let partial: SplitterConfig =
            serde_json::from_str(r#"{"hybrid":{"target_span_ms":120000}}"#).unwrap();
        assert_eq!(partial, SplitterConfig::hybrid_with_span_secs(120));
    }

    #[test]
    fn config_round_trips_through_json() {
        let config = SplitterConfig {
            mode: SplitMode::FixedOverlap,
            ..SplitterConfig::hybrid_with_span_secs(30)
        };
        let json = serde_json::to_string(&config).unwrap();
        assert!(json.contains(r#""mode":"fixed_overlap""#));
        assert_eq!(
            serde_json::from_str::<SplitterConfig>(&json).unwrap(),
            config
        );
    }

    #[test]
    fn every_mode_plans_the_same_recording() {
        // 150 s of unbroken speech: each mode must cover it in its own way.
        let speech = [SpeechSpan::new(0, 150_000)];
        for mode in [
            SplitMode::Hybrid,
            SplitMode::PauseSplit,
            SplitMode::FixedOverlap,
        ] {
            let config = SplitterConfig {
                mode,
                ..SplitterConfig::default()
            };
            let chunks = plan_chunks(&config, &speech, 150_000).unwrap();
            assert_eq!(chunks[0].seam, Seam::Start, "{mode:?}");
            assert_eq!(chunks[0].start_ms, 0, "{mode:?}");
            assert_eq!(chunks.last().unwrap().end_ms, 150_000, "{mode:?}");
            assert!(
                chunks
                    .iter()
                    .all(|c| c.duration_ms() <= config.max_chunk_ms()),
                "{mode:?}"
            );
        }
    }

    #[test]
    fn the_shortest_useful_pause_comes_from_the_hybrid_ladder() {
        let mut config = SplitterConfig::default();
        assert_eq!(config.min_pause_ms(), 200);

        config.hybrid.pause_ladder_ms = vec![1_500, 350];
        assert_eq!(config.min_pause_ms(), 350);

        config.mode = SplitMode::FixedOverlap;
        assert_eq!(config.min_pause_ms(), 200);
    }

    #[test]
    fn limiting_shortens_chunks_in_every_mode_and_keeps_the_settings_valid() {
        let speech = [SpeechSpan::new(0, 200_000)]; // 200 s without a pause
        for mode in [
            SplitMode::Hybrid,
            SplitMode::PauseSplit,
            SplitMode::FixedOverlap,
        ] {
            let config = SplitterConfig {
                mode,
                ..SplitterConfig::default()
            };
            let limited = config.limited_to(20_000);
            assert!(limited.max_chunk_ms() <= 20_000, "{mode:?}");

            let chunks = plan_chunks(&limited, &speech, 200_000).unwrap();
            assert!(chunks.iter().all(|c| c.duration_ms() <= 20_000), "{mode:?}");
        }
    }

    #[test]
    fn limiting_leaves_settings_that_already_fit_untouched() {
        let config = SplitterConfig::hybrid_with_span_secs(20);
        assert_eq!(config.limited_to(30_000), config);

        // Only the selected mode is adjusted.
        let limited = SplitterConfig::default().limited_to(30_000);
        assert_eq!(limited.hybrid.target_span_ms, 30_000);
        assert_eq!(limited.fixed_overlap, FixedOverlapConfig::default());
    }

    #[test]
    fn a_limit_too_small_for_the_mode_is_rejected_by_the_planner() {
        let limited = SplitterConfig::default().limited_to(5_000);
        assert_eq!(limited.planner().err().unwrap().field, "target_span_ms");
    }

    #[test]
    fn invalid_settings_are_reported_with_the_field_name() {
        let config = SplitterConfig::hybrid_with_span_secs(1);
        let error = config.planner().err().unwrap();
        assert_eq!(error.field, "target_span_ms");
        assert!(error.to_string().contains("target_span_ms"));
    }
}
