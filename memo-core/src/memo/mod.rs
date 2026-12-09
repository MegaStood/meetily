//! Writing a transcript out as a word-for-word memo.
//!
//! A [`Memo`] is a title plus the transcript rows in order. The writers lay
//! it out as Markdown, plain text, SRT subtitles or a Word document. They
//! never reword anything: apart from whitespace at the edges of a row and
//! line breaks inside it, every character of the transcript appears in the
//! output exactly as given.

mod docx;
mod text;
mod zip;

use serde::{Deserialize, Serialize};

use crate::chunking::Ms;

pub use docx::to_docx;
pub use text::{to_markdown, to_plain_text, to_srt};

/// One transcript row.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MemoEntry {
    /// When the row starts and ends in the recording, if known.
    pub start_ms: Option<Ms>,
    pub end_ms: Option<Ms>,
    /// Who is speaking, if known.
    pub speaker: Option<String>,
    pub text: String,
}

impl MemoEntry {
    pub fn new(start_ms: Ms, end_ms: Ms, text: impl Into<String>) -> Self {
        Self {
            start_ms: Some(start_ms),
            end_ms: Some(end_ms),
            speaker: None,
            text: text.into(),
        }
    }

    /// The row's text on one line, without surrounding whitespace.
    fn line(&self) -> String {
        self.text.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    fn speaker(&self) -> Option<&str> {
        self.speaker
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
    }
}

/// A transcript ready to be written out.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Memo {
    pub title: String,
    /// The meeting date as it should be printed. Left out when `None`.
    pub date: Option<String>,
    pub entries: Vec<MemoEntry>,
}

impl Memo {
    /// Rows that have something to print.
    fn spoken(&self) -> impl Iterator<Item = &MemoEntry> {
        self.entries.iter().filter(|e| !e.text.trim().is_empty())
    }

    /// The latest time any row reaches: the length of the transcribed part.
    fn length_ms(&self) -> Option<Ms> {
        self.entries
            .iter()
            .filter_map(|e| e.end_ms.or(e.start_ms))
            .max()
    }
}

/// The file formats a memo can be written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoFormat {
    Markdown,
    Text,
    Srt,
    Docx,
}

impl MemoFormat {
    pub const ALL: [MemoFormat; 4] = [
        MemoFormat::Docx,
        MemoFormat::Markdown,
        MemoFormat::Text,
        MemoFormat::Srt,
    ];

    /// File extension without the dot.
    pub fn extension(self) -> &'static str {
        match self {
            MemoFormat::Markdown => "md",
            MemoFormat::Text => "txt",
            MemoFormat::Srt => "srt",
            MemoFormat::Docx => "docx",
        }
    }

    /// Name for a file-type filter in a save dialog.
    pub fn label(self) -> &'static str {
        match self {
            MemoFormat::Markdown => "Markdown",
            MemoFormat::Text => "Plain text",
            MemoFormat::Srt => "SRT subtitles",
            MemoFormat::Docx => "Word document",
        }
    }
}

/// Layout choices shared by the writers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MemoOptions {
    /// Print the start time in front of each row. SRT always carries times.
    pub timestamps: bool,
}

impl Default for MemoOptions {
    fn default() -> Self {
        Self { timestamps: true }
    }
}

/// Writes `memo` in `format` and returns the bytes of the file.
pub fn render(memo: &Memo, format: MemoFormat, options: &MemoOptions) -> Vec<u8> {
    match format {
        MemoFormat::Markdown => to_markdown(memo, options).into_bytes(),
        MemoFormat::Text => to_plain_text(memo, options).into_bytes(),
        MemoFormat::Srt => to_srt(memo).into_bytes(),
        MemoFormat::Docx => to_docx(memo, options),
    }
}

/// Formats recording times for one memo. Hours are shown in every stamp as
/// soon as the memo runs past one hour, so the stamps line up.
#[derive(Debug, Clone, Copy)]
struct Clock {
    with_hours: bool,
}

impl Clock {
    fn for_memo(memo: &Memo) -> Self {
        Self {
            with_hours: memo.length_ms().unwrap_or(0) >= 3_600_000,
        }
    }

    fn format(self, ms: Ms) -> String {
        let total_secs = ms / 1000;
        let (hours, mins, secs) = (total_secs / 3600, total_secs / 60 % 60, total_secs % 60);
        if self.with_hours {
            format!("{hours}:{mins:02}:{secs:02}")
        } else {
            format!("{mins:02}:{secs:02}")
        }
    }
}

/// The text printed in front of a row: its time, its speaker, both or none.
/// `None` when there is nothing to print.
fn entry_label(entry: &MemoEntry, clock: Clock, options: &MemoOptions) -> Option<String> {
    let stamp = entry
        .start_ms
        .filter(|_| options.timestamps)
        .map(|ms| format!("[{}]", clock.format(ms)));
    match (stamp, entry.speaker()) {
        (Some(stamp), Some(speaker)) => Some(format!("{stamp} {speaker}:")),
        (Some(stamp), None) => Some(stamp),
        (None, Some(speaker)) => Some(format!("{speaker}:")),
        (None, None) => None,
    }
}

/// The lines printed under the title: date and length, when known.
fn header_lines(memo: &Memo) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some(date) = memo
        .date
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty())
    {
        lines.push(format!("Date: {date}"));
    }
    if let Some(length_ms) = memo.length_ms() {
        lines.push(format!(
            "Length: {}",
            Clock::for_memo(memo).format(length_ms)
        ));
    }
    lines
}

#[cfg(test)]
pub(crate) fn sample_memo() -> Memo {
    Memo {
        title: "Weekly sync".to_string(),
        date: Some("2026-12-10".to_string()),
        entries: vec![
            MemoEntry::new(5_000, 12_300, " Good morning everyone. "),
            MemoEntry::new(
                63_000,
                70_000,
                "这个 feature 我们下个 sprint 再做，因为 backend 还没 ready。",
            ),
            MemoEntry::new(75_500, 80_000, "   "),
            MemoEntry {
                speaker: Some("Alice".to_string()),
                ..MemoEntry::new(81_000, 95_250, "我哋聽日再傾 budget 嘅問題。\nOK?")
            },
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_have_distinct_extensions_and_json_names() {
        let extensions: Vec<_> = MemoFormat::ALL.iter().map(|f| f.extension()).collect();
        assert_eq!(extensions, ["docx", "md", "txt", "srt"]);

        let parsed: MemoFormat = serde_json::from_str(r#""docx""#).unwrap();
        assert_eq!(parsed, MemoFormat::Docx);
        assert_eq!(
            serde_json::to_string(&MemoFormat::Markdown).unwrap(),
            r#""markdown""#
        );
    }

    #[test]
    fn stamps_show_hours_only_for_memos_longer_than_an_hour() {
        let short = Clock { with_hours: false };
        assert_eq!(short.format(5_000), "00:05");
        assert_eq!(short.format(3_599_999), "59:59");

        let long = Clock { with_hours: true };
        assert_eq!(long.format(5_000), "0:00:05");
        assert_eq!(long.format(3_723_000), "1:02:03");

        let mut memo = sample_memo();
        assert!(!Clock::for_memo(&memo).with_hours);
        memo.entries
            .push(MemoEntry::new(3_600_000, 3_605_000, "late"));
        assert!(Clock::for_memo(&memo).with_hours);
    }

    #[test]
    fn the_header_gives_date_and_length_when_they_are_known() {
        assert_eq!(
            header_lines(&sample_memo()),
            ["Date: 2026-12-10", "Length: 01:35"]
        );
        assert!(header_lines(&Memo::default()).is_empty());
    }

    #[test]
    fn labels_combine_time_and_speaker_as_available() {
        let clock = Clock { with_hours: false };
        let with_times = MemoOptions::default();
        let without_times = MemoOptions { timestamps: false };
        let plain = MemoEntry::new(5_000, 6_000, "hi");
        let named = MemoEntry {
            speaker: Some(" Alice ".to_string()),
            ..plain.clone()
        };

        assert_eq!(entry_label(&plain, clock, &with_times).unwrap(), "[00:05]");
        assert_eq!(
            entry_label(&named, clock, &with_times).unwrap(),
            "[00:05] Alice:"
        );
        assert_eq!(
            entry_label(&named, clock, &without_times).unwrap(),
            "Alice:"
        );
        assert_eq!(entry_label(&plain, clock, &without_times), None);
    }

    #[test]
    fn every_format_renders_to_a_non_empty_file() {
        for format in MemoFormat::ALL {
            assert!(
                !render(&sample_memo(), format, &MemoOptions::default()).is_empty(),
                "{format:?}"
            );
        }
    }
}
