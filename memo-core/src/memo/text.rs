//! The text formats: Markdown, plain text and SRT subtitles.

use super::{entry_label, header_lines, Clock, Memo, MemoOptions};
use crate::chunking::Ms;

/// How long a subtitle stays up when its row has no end time and no row
/// follows it.
const SRT_FALLBACK_MS: Ms = 2_000;

/// Markdown: a heading, the date and length, then one paragraph per row with
/// its time (and speaker) in bold.
pub fn to_markdown(memo: &Memo, options: &MemoOptions) -> String {
    let clock = Clock::for_memo(memo);
    let mut out = format!("# {}\n", one_line(&memo.title));

    let header = header_lines(memo);
    if !header.is_empty() {
        // Two trailing spaces keep the lines apart inside one paragraph.
        out.push_str(&format!("\n{}\n", header.join("  \n")));
    }

    for entry in memo.spoken() {
        out.push('\n');
        if let Some(label) = entry_label(entry, clock, options) {
            out.push_str(&format!("**{label}** "));
        }
        out.push_str(&entry.line());
        out.push('\n');
    }
    out
}

/// Plain text: the title, the date and length, then one line per row.
pub fn to_plain_text(memo: &Memo, options: &MemoOptions) -> String {
    let clock = Clock::for_memo(memo);
    let mut out = format!("{}\n", one_line(&memo.title));
    for line in header_lines(memo) {
        out.push_str(&format!("{line}\n"));
    }

    for entry in memo.spoken() {
        out.push('\n');
        if let Some(label) = entry_label(entry, clock, options) {
            out.push_str(&format!("{label} "));
        }
        out.push_str(&entry.line());
        out.push('\n');
    }
    out
}

/// SRT subtitles: one numbered cue per row that has a start time. A row
/// without an end time stays up until the next row starts.
pub fn to_srt(memo: &Memo) -> String {
    let timed: Vec<_> = memo
        .spoken()
        .filter_map(|entry| entry.start_ms.map(|start_ms| (start_ms, entry)))
        .collect();

    let mut out = String::new();
    for (index, &(start_ms, entry)) in timed.iter().enumerate() {
        let next_start_ms = timed.get(index + 1).map(|&(next, _)| next);
        let end_ms = entry
            .end_ms
            .filter(|&end_ms| end_ms > start_ms)
            .or(next_start_ms.filter(|&next| next > start_ms))
            .unwrap_or(start_ms + SRT_FALLBACK_MS);

        if index > 0 {
            out.push('\n');
        }
        out.push_str(&format!(
            "{}\n{} --> {}\n",
            index + 1,
            srt_time(start_ms),
            srt_time(end_ms)
        ));
        if let Some(speaker) = entry.speaker() {
            out.push_str(&format!("{speaker}: "));
        }
        out.push_str(&entry.line());
        out.push('\n');
    }
    out
}

fn srt_time(ms: Ms) -> String {
    format!(
        "{:02}:{:02}:{:02},{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memo::{sample_memo, MemoEntry};

    #[test]
    fn markdown_has_a_heading_a_header_and_one_paragraph_per_row() {
        let markdown = to_markdown(&sample_memo(), &MemoOptions::default());
        assert_eq!(
            markdown,
            "# Weekly sync\n\
             \n\
             Date: 2026-12-10  \n\
             Length: 01:35\n\
             \n\
             **[00:05]** Good morning everyone.\n\
             \n\
             **[01:03]** 这个 feature 我们下个 sprint 再做，因为 backend 还没 ready。\n\
             \n\
             **[01:21] Alice:** 我哋聽日再傾 budget 嘅問題。 OK?\n"
        );
    }

    #[test]
    fn plain_text_has_one_line_per_row() {
        let text = to_plain_text(&sample_memo(), &MemoOptions::default());
        assert_eq!(
            text,
            "Weekly sync\n\
             Date: 2026-12-10\n\
             Length: 01:35\n\
             \n\
             [00:05] Good morning everyone.\n\
             \n\
             [01:03] 这个 feature 我们下个 sprint 再做，因为 backend 还没 ready。\n\
             \n\
             [01:21] Alice: 我哋聽日再傾 budget 嘅問題。 OK?\n"
        );
    }

    #[test]
    fn times_can_be_left_out_of_the_text_formats() {
        let options = MemoOptions { timestamps: false };
        let text = to_plain_text(&sample_memo(), &options);
        assert!(!text.contains('['));
        assert!(text.contains("\nGood morning everyone.\n"));
        assert!(text.contains("\nAlice: 我哋聽日再傾"));

        let markdown = to_markdown(&sample_memo(), &options);
        assert!(markdown.contains("\nGood morning everyone.\n"));
        assert!(markdown.contains("\n**Alice:** 我哋聽日再傾"));
    }

    #[test]
    fn the_words_of_every_row_appear_unchanged_in_every_text_format() {
        let memo = sample_memo();
        let outputs = [
            to_markdown(&memo, &MemoOptions::default()),
            to_plain_text(&memo, &MemoOptions::default()),
            to_srt(&memo),
        ];
        for output in &outputs {
            for entry in memo.spoken() {
                assert!(output.contains(&entry.line()), "{output}");
            }
        }
    }

    #[test]
    fn srt_numbers_the_cues_and_uses_millisecond_times() {
        assert_eq!(
            to_srt(&sample_memo()),
            "1\n\
             00:00:05,000 --> 00:00:12,300\n\
             Good morning everyone.\n\
             \n\
             2\n\
             00:01:03,000 --> 00:01:10,000\n\
             这个 feature 我们下个 sprint 再做，因为 backend 还没 ready。\n\
             \n\
             3\n\
             00:01:21,000 --> 00:01:35,250\n\
             Alice: 我哋聽日再傾 budget 嘅問題。 OK?\n"
        );
    }

    #[test]
    fn srt_fills_in_missing_end_times_and_skips_rows_without_a_start() {
        let memo = Memo {
            title: "t".to_string(),
            date: None,
            entries: vec![
                MemoEntry {
                    start_ms: Some(1_000),
                    text: "first".to_string(),
                    ..MemoEntry::default()
                },
                MemoEntry {
                    text: "no time at all".to_string(),
                    ..MemoEntry::default()
                },
                MemoEntry {
                    start_ms: Some(4_500),
                    text: "last".to_string(),
                    ..MemoEntry::default()
                },
            ],
        };
        assert_eq!(
            to_srt(&memo),
            "1\n00:00:01,000 --> 00:00:04,500\nfirst\n\n2\n00:00:04,500 --> 00:00:06,500\nlast\n"
        );
    }

    #[test]
    fn srt_times_roll_over_into_hours() {
        assert_eq!(srt_time(3_723_456), "01:02:03,456");
    }

    #[test]
    fn a_memo_without_rows_still_has_its_title() {
        let memo = Memo {
            title: "Empty  meeting\n".to_string(),
            ..Memo::default()
        };
        assert_eq!(
            to_markdown(&memo, &MemoOptions::default()),
            "# Empty meeting\n"
        );
        assert_eq!(
            to_plain_text(&memo, &MemoOptions::default()),
            "Empty meeting\n"
        );
        assert_eq!(to_srt(&memo), "");
    }
}
