//! The fixed-overlap planner, modelled on CapsWriter-Offline's file
//! transcription so it can be compared against the other modes.
//!
//! The recording is cut every `stride_ms` no matter what is being said, and
//! each chunk runs `overlap_ms` into the next one. Speech spans are ignored:
//! every second of audio, silence included, is sent to the model, and every
//! seam has to be stitched.

use serde::{Deserialize, Serialize};

use super::{Chunk, ChunkPlanner, ConfigError, Ms, Seam, SpeechSpan};

/// Settings for [`FixedOverlapPlanner`]. The defaults are CapsWriter's
/// `file_seg_duration` and `file_seg_overlap`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FixedOverlapConfig {
    /// Distance between the starts of two neighbouring chunks.
    pub stride_ms: Ms,
    /// Audio shared by two neighbouring chunks.
    pub overlap_ms: Ms,
}

impl Default for FixedOverlapConfig {
    fn default() -> Self {
        Self {
            stride_ms: 60_000,
            overlap_ms: 4_000,
        }
    }
}

impl FixedOverlapConfig {
    /// The longest chunk these settings can produce. The final chunk absorbs
    /// a remainder too short to stand alone, so it can exceed the others.
    pub fn max_chunk_ms(&self) -> Ms {
        self.stride_ms + 2 * self.overlap_ms
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.stride_ms == 0 {
            return Err(ConfigError::new("stride_ms", "must be greater than zero"));
        }
        if self.overlap_ms >= self.stride_ms {
            return Err(ConfigError::new(
                "overlap_ms",
                "must be shorter than the stride",
            ));
        }
        Ok(())
    }
}

/// See the [module documentation](self).
#[derive(Debug, Clone)]
pub struct FixedOverlapPlanner {
    cfg: FixedOverlapConfig,
}

impl FixedOverlapPlanner {
    pub fn new(cfg: FixedOverlapConfig) -> Result<Self, ConfigError> {
        cfg.validate()?;
        Ok(Self { cfg })
    }
}

impl ChunkPlanner for FixedOverlapPlanner {
    fn plan(&self, _speech: &[SpeechSpan], total_ms: Ms) -> Vec<Chunk> {
        let FixedOverlapConfig {
            stride_ms,
            overlap_ms,
        } = self.cfg;
        let mut chunks = Vec::new();
        let mut start_ms: Ms = 0;
        let mut seam = Seam::Start;

        // CapsWriter emits a full chunk only while enough audio remains for
        // the following chunk to have an overlap of its own.
        while total_ms - start_ms >= stride_ms + 2 * overlap_ms {
            chunks.push(Chunk {
                start_ms,
                end_ms: start_ms + stride_ms + overlap_ms,
                seam,
            });
            start_ms += stride_ms;
            seam = Seam::Overlap { overlap_ms };
        }

        if start_ms < total_ms {
            chunks.push(Chunk {
                start_ms,
                end_ms: total_ms,
                seam,
            });
        }
        chunks
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn planner() -> FixedOverlapPlanner {
        FixedOverlapPlanner::new(FixedOverlapConfig::default()).unwrap()
    }

    fn bounds(chunks: &[Chunk]) -> Vec<(Ms, Ms)> {
        chunks.iter().map(|c| (c.start_ms, c.end_ms)).collect()
    }

    #[test]
    fn chunks_start_every_stride_and_share_the_overlap() {
        let chunks = planner().plan(&[], 150_000);
        assert_eq!(
            bounds(&chunks),
            vec![(0, 64_000), (60_000, 124_000), (120_000, 150_000)]
        );
        assert_eq!(chunks[0].seam, Seam::Start);
        assert_eq!(chunks[1].seam, Seam::Overlap { overlap_ms: 4_000 });
        assert_eq!(chunks[2].seam, Seam::Overlap { overlap_ms: 4_000 });
    }

    #[test]
    fn a_recording_just_under_the_threshold_stays_whole() {
        // 67.999 s is less than stride + 2 x overlap, so there is no split.
        assert_eq!(bounds(&planner().plan(&[], 67_999)), vec![(0, 67_999)]);
        assert_eq!(
            bounds(&planner().plan(&[], 68_000)),
            vec![(0, 64_000), (60_000, 68_000)]
        );
    }

    #[test]
    fn silence_is_sent_too_because_speech_spans_are_ignored() {
        let with_speech = planner().plan(&[SpeechSpan::new(0, 1_000)], 150_000);
        let without = planner().plan(&[], 150_000);
        assert_eq!(with_speech, without);
    }

    #[test]
    fn an_empty_recording_gives_no_chunks() {
        assert!(planner().plan(&[], 0).is_empty());
    }

    #[test]
    fn invalid_settings_are_rejected() {
        let zero_stride = FixedOverlapConfig {
            stride_ms: 0,
            overlap_ms: 0,
        };
        assert_eq!(
            FixedOverlapPlanner::new(zero_stride).err().unwrap().field,
            "stride_ms"
        );

        let big_overlap = FixedOverlapConfig {
            stride_ms: 10_000,
            overlap_ms: 10_000,
        };
        assert_eq!(
            FixedOverlapPlanner::new(big_overlap).err().unwrap().field,
            "overlap_ms"
        );
    }
}
