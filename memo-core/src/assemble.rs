//! Turning the text of each chunk into transcript rows.
//!
//! An app that shows one row per chunk cannot simply merge all text into one
//! string. [`TranscriptAssembler`] keeps the rows apart and still removes the
//! words that two overlapped chunks both transcribed: the damaged fragment at
//! the end of the earlier row is dropped, the repeated words stay in one row
//! only, and no row ends in the middle of a word.
//!
//! The assembler knows nothing about time. Each row carries a caller-chosen
//! tag (timestamps, an index, ...) that is handed back untouched.

use crate::chunking::Seam;
use crate::stitch::{stitch_parts, StitchConfig};

/// One transcript row: the text of a chunk and the caller's tag for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row<T> {
    pub text: String,
    pub tag: T,
}

/// What happened at the seams, for judging a splitting mode on real audio.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SeamStats {
    /// Chunks that produced no text and therefore no row.
    pub empty_chunks: usize,
    /// Overlapped seams where the repeated words were found and removed.
    pub overlaps_matched: usize,
    /// Overlapped seams where no repeated words were recognised, so the two
    /// rows were kept as they came. Words may be doubled or cut there.
    pub overlaps_unmatched: usize,
    /// Cuts through speech with no shared audio. A word may be split there.
    pub hard_cuts: usize,
}

/// Collects chunk texts in order and produces the transcript rows.
#[derive(Debug, Clone)]
pub struct TranscriptAssembler<T> {
    cfg: StitchConfig,
    rows: Vec<Row<T>>,
    /// Whether the chunk pushed last produced the last row. Only then can an
    /// overlapped chunk be compared with it.
    last_row_is_previous_chunk: bool,
    stats: SeamStats,
}

impl<T> TranscriptAssembler<T> {
    pub fn new(cfg: StitchConfig) -> Self {
        Self {
            cfg,
            rows: Vec::new(),
            last_row_is_previous_chunk: false,
            stats: SeamStats::default(),
        }
    }

    /// Adds the text the model returned for the next chunk. `seam` says how
    /// the chunk begins relative to the one pushed before it.
    ///
    /// Text is stored exactly as given unless the seam is an overlap and the
    /// repeated words were found. A chunk whose text is blank adds no row.
    pub fn push(&mut self, seam: Seam, text: &str, tag: T) {
        if matches!(seam, Seam::HardCut) {
            self.stats.hard_cuts += 1;
        }
        if text.trim().is_empty() {
            self.stats.empty_chunks += 1;
            self.last_row_is_previous_chunk = false;
            return;
        }

        let text = match seam {
            Seam::Overlap { .. } if self.last_row_is_previous_chunk => self.remove_repeat(text),
            _ => text.to_string(),
        };

        // An overlapped chunk can consist of nothing but repeated words.
        self.last_row_is_previous_chunk = !text.trim().is_empty();
        if self.last_row_is_previous_chunk {
            self.rows.push(Row { text, tag });
        }
    }

    /// Trims the last row and returns `text` without the words both share.
    fn remove_repeat(&mut self, text: &str) -> String {
        let Some(last) = self.rows.last_mut() else {
            return text.to_string();
        };
        let parts = stitch_parts(&last.text, text, &self.cfg);
        if parts.matched_chars == 0 {
            self.stats.overlaps_unmatched += 1;
            return text.to_string();
        }
        self.stats.overlaps_matched += 1;
        last.text = parts.prev;
        parts.next
    }

    pub fn stats(&self) -> SeamStats {
        self.stats
    }

    pub fn rows(&self) -> &[Row<T>] {
        &self.rows
    }

    pub fn into_rows(self) -> Vec<Row<T>> {
        self.rows
    }
}

impl<T> Default for TranscriptAssembler<T> {
    fn default() -> Self {
        Self::new(StitchConfig::default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OVERLAP: Seam = Seam::Overlap { overlap_ms: 4_000 };
    const PAUSE: Seam = Seam::Pause { gap_ms: 800 };

    fn texts<T>(assembler: &TranscriptAssembler<T>) -> Vec<&str> {
        assembler.rows().iter().map(|r| r.text.as_str()).collect()
    }

    #[test]
    fn rows_at_pauses_and_hard_cuts_are_kept_exactly_as_given() {
        let mut assembler = TranscriptAssembler::default();
        assembler.push(Seam::Start, " Good morning everyone. ", 0);
        assembler.push(PAUSE, "morning everyone, let's start.", 1);
        assembler.push(Seam::HardCut, "start with the budget", 2);

        assert_eq!(
            assembler.into_rows(),
            vec![
                Row {
                    text: " Good morning everyone. ".to_string(),
                    tag: 0
                },
                Row {
                    text: "morning everyone, let's start.".to_string(),
                    tag: 1
                },
                Row {
                    text: "start with the budget".to_string(),
                    tag: 2
                },
            ]
        );
    }

    #[test]
    fn an_overlapped_row_loses_the_repeated_words_and_the_row_before_its_fragment() {
        let mut assembler = TranscriptAssembler::default();
        assembler.push(
            Seam::Start,
            "Let's begin with the sales figures for the last quar",
            "a",
        );
        assembler.push(
            OVERLAP,
            "figures for the last quarter, which were strong.",
            "b",
        );

        assert_eq!(
            texts(&assembler),
            vec![
                "Let's begin with the sales figures for the last ",
                "quarter, which were strong."
            ]
        );
        assert_eq!(assembler.rows()[1].tag, "b");
        assert_eq!(assembler.stats().overlaps_matched, 1);
    }

    #[test]
    fn joined_rows_read_like_the_stitched_transcript() {
        let mut assembler = TranscriptAssembler::default();
        assembler.push(
            Seam::Start,
            "这个 feature 我们下个 sprint 再做，因为 backend 还没 rea",
            (),
        );
        assembler.push(OVERLAP, "backend 还没 ready，所以先做 UI。", ());

        let joined: String = texts(&assembler).concat();
        assert_eq!(
            joined,
            "这个 feature 我们下个 sprint 再做，因为 backend 还没 ready，所以先做 UI。"
        );
    }

    #[test]
    fn an_overlap_without_repeated_words_keeps_both_rows_and_is_counted() {
        let mut assembler = TranscriptAssembler::default();
        assembler.push(Seam::Start, "The budget is approved.", ());
        assembler.push(OVERLAP, "Moving on to hiring.", ());

        assert_eq!(
            texts(&assembler),
            vec!["The budget is approved.", "Moving on to hiring."]
        );
        assert_eq!(assembler.stats().overlaps_unmatched, 1);
        assert_eq!(assembler.stats().overlaps_matched, 0);
    }

    #[test]
    fn blank_chunks_add_no_row_and_break_the_link_to_the_row_before() {
        let mut assembler = TranscriptAssembler::default();
        assembler.push(Seam::Start, "we should review the timeline", 0);
        assembler.push(PAUSE, "   ", 1);
        // Shares words with row 0 by coincidence, but its overlap is with the
        // blank chunk, so nothing may be removed.
        assembler.push(OVERLAP, "the timeline is tight", 2);

        assert_eq!(
            texts(&assembler),
            vec!["we should review the timeline", "the timeline is tight"]
        );
        assert_eq!(assembler.stats().empty_chunks, 1);
        assert_eq!(assembler.stats().overlaps_matched, 0);
    }

    #[test]
    fn a_chunk_that_only_repeats_the_previous_one_adds_no_row() {
        let mut assembler = TranscriptAssembler::default();
        assembler.push(Seam::Start, "we should review the timeline", 0);
        assembler.push(OVERLAP, "review the timeline", 1);
        assembler.push(OVERLAP, "the timeline again", 2);

        // Chunk 1 vanished, so chunk 2 has no previous chunk row to compare
        // with and is kept whole.
        assert_eq!(
            texts(&assembler),
            vec!["we should review the timeline", "the timeline again"]
        );
    }

    #[test]
    fn hard_cuts_are_counted() {
        let mut assembler = TranscriptAssembler::default();
        assembler.push(Seam::Start, "one", ());
        assembler.push(Seam::HardCut, "two", ());
        assembler.push(Seam::HardCut, "", ());
        assert_eq!(assembler.stats().hard_cuts, 2);
    }
}
