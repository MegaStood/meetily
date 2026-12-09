//! Planning where a long recording is cut into pieces ("chunks") for a
//! speech model.
//!
//! A planner only looks at *when* speech happens, never at the samples, so it
//! is a pure function from speech spans to chunk boundaries. The caller runs
//! a voice detector to obtain the spans, asks a planner for chunks, and then
//! slices its own sample buffer with [`Chunk::sample_range`].
//!
//! Three planners share the [`ChunkPlanner`] trait:
//!
//! | Mode | Idea | Origin |
//! | --- | --- | --- |
//! | [`SplitMode::Hybrid`] | Pack speech into long chunks, cut only at pauses, overlap as a last resort | this crate |
//! | [`SplitMode::PauseSplit`] | End a chunk at every long pause, split what is still too long | Meetily's file import |
//! | [`SplitMode::FixedOverlap`] | Cut at a fixed stride, share a few seconds between neighbours | CapsWriter-Offline |

mod config;
mod fixed_overlap;
mod hybrid;
mod pause_split;
mod spans;

use std::ops::Range;

use serde::{Deserialize, Serialize};

pub use config::{plan_chunks, ConfigError, SplitMode, SplitterConfig};
pub use fixed_overlap::{FixedOverlapConfig, FixedOverlapPlanner};
pub use hybrid::{HybridConfig, HybridPlanner, MAX_TARGET_SPAN_MS, MIN_TARGET_SPAN_MS};
pub use pause_split::{PauseSplitConfig, PauseSplitPlanner};

/// A point in time or a duration, in milliseconds from the start of the
/// recording. Integers keep boundaries exact and comparisons trivial.
pub type Ms = u64;

/// One stretch of detected speech.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeechSpan {
    pub start_ms: Ms,
    pub end_ms: Ms,
}

impl SpeechSpan {
    pub fn new(start_ms: Ms, end_ms: Ms) -> Self {
        Self { start_ms, end_ms }
    }

    pub fn duration_ms(&self) -> Ms {
        self.end_ms.saturating_sub(self.start_ms)
    }
}

/// How a chunk joins the chunk before it. The text assembler uses this to
/// decide whether repeated words have to be removed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Seam {
    /// First chunk of the recording.
    Start,
    /// The cut fell inside a detected pause. Nothing is shared with the
    /// previous chunk and no word was split.
    Pause { gap_ms: Ms },
    /// No pause was available. This chunk repeats the last `overlap_ms` of
    /// the previous one, so the two texts must be stitched.
    Overlap { overlap_ms: Ms },
    /// The cut fell inside speech without any overlap. A word may be split
    /// across the two chunks and cannot be repaired afterwards.
    HardCut,
}

/// A contiguous piece of the recording to hand to the speech model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chunk {
    pub start_ms: Ms,
    pub end_ms: Ms,
    pub seam: Seam,
}

impl Chunk {
    pub fn duration_ms(&self) -> Ms {
        self.end_ms.saturating_sub(self.start_ms)
    }

    /// The sample indices this chunk covers in a mono buffer recorded at
    /// `sample_rate` Hz.
    pub fn sample_range(&self, sample_rate: u32) -> Range<usize> {
        let to_sample = |ms: Ms| (ms * u64::from(sample_rate) / 1000) as usize;
        to_sample(self.start_ms)..to_sample(self.end_ms)
    }
}

/// Turns detected speech into chunks.
///
/// `speech` may arrive unsorted or overlapping; planners clean it up first.
/// `total_ms` is the length of the recording and bounds every chunk.
pub trait ChunkPlanner {
    fn plan(&self, speech: &[SpeechSpan], total_ms: Ms) -> Vec<Chunk>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_range_converts_milliseconds_at_16_khz() {
        let chunk = Chunk {
            start_ms: 1_500,
            end_ms: 61_500,
            seam: Seam::Start,
        };
        assert_eq!(chunk.sample_range(16_000), 24_000..984_000);
        assert_eq!(chunk.duration_ms(), 60_000);
    }

    #[test]
    fn seam_serializes_with_a_kind_tag() {
        let json = serde_json::to_string(&Seam::Overlap { overlap_ms: 4_000 }).unwrap();
        assert_eq!(json, r#"{"kind":"overlap","overlap_ms":4000}"#);
    }
}
