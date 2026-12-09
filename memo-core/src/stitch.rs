//! Joining the text of two chunks.
//!
//! When two chunks share a few seconds of audio the model transcribes those
//! seconds twice. [`stitch`] finds the repeated words at the end of the first
//! text and the start of the second and keeps them once. The first and last
//! word of an overlapped chunk are often cut in half, so the match does not
//! have to touch the very edge of either text: whatever lies beyond it is
//! treated as a damaged fragment and dropped.
//!
//! The approach follows CapsWriter-Offline's text merger. One change makes it
//! safer for mixed-language transcripts: a match must carry a minimum
//! *weight*, where a CJK character counts double, so two stray Latin letters
//! can no longer pass for an overlap.

use crate::chunking::Seam;

/// Settings for [`stitch`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StitchConfig {
    /// How many characters at the end of the first text and the start of the
    /// second are searched for the repeated words.
    pub window_chars: usize,
    /// Smallest match that counts as an overlap. Letters and digits weigh 1,
    /// CJK characters weigh 2, punctuation and spaces weigh nothing.
    pub min_match_weight: usize,
}

impl Default for StitchConfig {
    fn default() -> Self {
        Self {
            window_chars: 100,
            min_match_weight: 4,
        }
    }
}

/// The result of joining two texts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stitched {
    pub text: String,
    /// Length of the repeated passage that was found. Zero means no overlap
    /// was recognised and the texts were simply placed one after the other,
    /// which is worth counting when judging a splitting mode.
    pub matched_chars: usize,
}

/// Joins two texts that are expected to repeat some words at their seam.
pub fn stitch(prev: &str, next: &str, cfg: &StitchConfig) -> Stitched {
    let prev_core = prev.trim_end_matches(is_separator);
    let next_core = next.trim_start_matches(is_separator);

    let tail: Vec<char> = last_chars(prev_core, cfg.window_chars);
    let head: Vec<char> = next_core.chars().take(cfg.window_chars).collect();

    let Some(overlap) = best_overlap(&tail, &head, cfg.min_match_weight) else {
        return Stitched {
            text: join_plain(prev, next),
            matched_chars: 0,
        };
    };

    // Keep the first text up to the end of the match, then continue with the
    // second text right after its copy of the match.
    let prev_chars = prev_core.chars().count();
    let keep_prev = prev_chars - tail.len() + overlap.tail_start + overlap.len;
    let skip_next = overlap.head_start + overlap.len;

    let mut text = prev_core[..byte_offset(prev_core, keep_prev)].to_string();
    text.push_str(&next_core[byte_offset(next_core, skip_next)..]);
    Stitched {
        text,
        matched_chars: overlap.len,
    }
}

/// Adds one chunk's text to a growing transcript, stitching only where the
/// chunk really shares audio with the one before it.
///
/// Returns the length of the repeated passage for an overlapped seam, zero
/// when none was found, and `None` for seams that share no audio.
pub fn append_chunk_text(
    transcript: &mut String,
    text: &str,
    seam: Seam,
    cfg: &StitchConfig,
) -> Option<usize> {
    match seam {
        Seam::Overlap { .. } => {
            let stitched = stitch(transcript, text, cfg);
            *transcript = stitched.text;
            Some(stitched.matched_chars)
        }
        Seam::Start | Seam::Pause { .. } | Seam::HardCut => {
            *transcript = join_plain(transcript, text);
            None
        }
    }
}

/// A repeated passage: where it starts in the tail and in the head, and how
/// many characters it spans.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Overlap {
    tail_start: usize,
    head_start: usize,
    len: usize,
}

/// Finds the common passage most likely to be the real overlap.
///
/// A true overlap ends near the end of the tail and starts near the start of
/// the head, so only matches ending in the tail's last quarter and starting
/// in the head's first quarter qualify. Among those, length dominates and
/// position breaks ties.
fn best_overlap(tail: &[char], head: &[char], min_weight: usize) -> Option<Overlap> {
    let tail_end_after = tail.len() / 4 * 3;
    let head_start_until = head.len() / 4;

    let mut best: Option<(usize, Overlap)> = None;
    // run[j] = length of the common passage ending at tail[i - 1], head[j - 1].
    let mut run = vec![0usize; head.len() + 1];

    for i in 1..=tail.len() {
        let mut next_run = vec![0usize; head.len() + 1];
        for j in 1..=head.len() {
            if !same_char(tail[i - 1], head[j - 1]) {
                continue;
            }
            next_run[j] = run[j - 1] + 1;

            let can_grow = i < tail.len() && j < head.len() && same_char(tail[i], head[j]);
            if can_grow {
                continue;
            }

            let len = next_run[j];
            let overlap = Overlap {
                tail_start: i - len,
                head_start: j - len,
                len,
            };
            let placed_at_the_seam = i > tail_end_after && overlap.head_start <= head_start_until;
            if !placed_at_the_seam || weight(&tail[overlap.tail_start..i]) < min_weight {
                continue;
            }

            // `len * len` lets a long match beat any short one; a later
            // position in the tail and an earlier one in the head break ties.
            let score = len * len + overlap.tail_start + head.len() - overlap.head_start;
            if best.map_or(true, |(best_score, _)| score > best_score) {
                best = Some((score, overlap));
            }
        }
        run = next_run;
    }
    best.map(|(_, overlap)| overlap)
}

/// Places two texts one after the other, adding a space only where the
/// writing system expects one.
fn join_plain(prev: &str, next: &str) -> String {
    let (Some(last), Some(first)) = (prev.chars().next_back(), next.chars().next()) else {
        return format!("{prev}{next}");
    };
    let needs_space = !last.is_whitespace()
        && !first.is_whitespace()
        && !is_cjk_like(last)
        && !is_cjk_like(first)
        && !first.is_ascii_punctuation();
    if needs_space {
        format!("{prev} {next}")
    } else {
        format!("{prev}{next}")
    }
}

fn same_char(a: char, b: char) -> bool {
    a == b || a.to_lowercase().eq(b.to_lowercase())
}

/// How much evidence a passage gives that two texts really overlap.
fn weight(passage: &[char]) -> usize {
    passage
        .iter()
        .map(|&c| match c {
            c if is_cjk(c) => 2,
            c if c.is_alphanumeric() => 1,
            _ => 0,
        })
        .sum()
}

fn is_separator(c: char) -> bool {
    c.is_whitespace() || c.is_ascii_punctuation() || is_cjk_punctuation(c)
}

fn is_cjk_like(c: char) -> bool {
    is_cjk(c) || is_cjk_punctuation(c)
}

/// Chinese characters, Japanese kana and Korean syllables: scripts written
/// without spaces, where a single character carries about a word of meaning.
fn is_cjk(c: char) -> bool {
    matches!(u32::from(c),
        0x3040..=0x30FF       // Hiragana, Katakana
        | 0x3400..=0x4DBF     // CJK Extension A
        | 0x4E00..=0x9FFF     // CJK Unified Ideographs
        | 0xAC00..=0xD7AF     // Hangul syllables
        | 0xF900..=0xFAFF     // CJK Compatibility Ideographs
        | 0x20000..=0x2FA1F   // Extensions B and later
    )
}

fn is_cjk_punctuation(c: char) -> bool {
    matches!(u32::from(c),
        0x3000..=0x303F       // CJK symbols and punctuation
        | 0xFF00..=0xFF0F     // Fullwidth punctuation
        | 0xFF1A..=0xFF20
        | 0xFF3B..=0xFF40
        | 0xFF5B..=0xFF65
        | 0x2018..=0x201F     // Curly quotes
        | 0x2026              // Ellipsis
        | 0x2014              // Em dash
    )
}

fn last_chars(text: &str, count: usize) -> Vec<char> {
    let mut chars: Vec<char> = text.chars().rev().take(count).collect();
    chars.reverse();
    chars
}

/// Byte position of the `char_index`-th character, or the end of the text.
fn byte_offset(text: &str, char_index: usize) -> usize {
    text.char_indices()
        .nth(char_index)
        .map_or(text.len(), |(offset, _)| offset)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stitched(prev: &str, next: &str) -> Stitched {
        stitch(prev, next, &StitchConfig::default())
    }

    #[test]
    fn repeated_chinese_words_are_kept_once() {
        let result = stitched(
            "今天我们讨论一下第三季度的销售目标，首先看一下华东区的数",
            "看一下华东区的数据，然后再看华南区。",
        );
        assert_eq!(
            result.text,
            "今天我们讨论一下第三季度的销售目标，首先看一下华东区的数据，然后再看华南区。"
        );
        assert_eq!(result.matched_chars, 8);
    }

    #[test]
    fn repeated_english_words_are_kept_once() {
        let result = stitched(
            "so the main point is that we need to ship the release before the end of the mon",
            "eed to ship the release before the end of the month, and then start planning.",
        );
        assert_eq!(
            result.text,
            "so the main point is that we need to ship the release before the end of the month, \
             and then start planning."
        );
    }

    #[test]
    fn a_misheard_fragment_at_the_cut_is_dropped() {
        // The first chunk ended mid-word and the model guessed "mun".
        let result = stitched(
            "we need to ship the release before the end of the mun",
            "ship the release before the end of the month, and then start planning.",
        );
        assert_eq!(
            result.text,
            "we need to ship the release before the end of the month, and then start planning."
        );
    }

    #[test]
    fn language_switches_inside_the_overlap_are_handled() {
        let result = stitched(
            "这个 feature 我们下个 sprint 再做，因为 backend 还没 rea",
            "backend 还没 ready，所以先做 UI。",
        );
        assert_eq!(
            result.text,
            "这个 feature 我们下个 sprint 再做，因为 backend 还没 ready，所以先做 UI。"
        );
    }

    #[test]
    fn matching_ignores_letter_case_and_keeps_the_first_spelling() {
        let result = stitched(
            "We agreed on the budget. Next, the timeline",
            "the Timeline is tight.",
        );
        assert_eq!(
            result.text,
            "We agreed on the budget. Next, the timeline is tight."
        );
    }

    #[test]
    fn two_chinese_characters_are_enough_to_match() {
        let result = stitched("我们明天开会", "开会的时候讨论预算");
        assert_eq!(result.text, "我们明天开会的时候讨论预算");
        assert_eq!(result.matched_chars, 2);
    }

    #[test]
    fn two_stray_latin_letters_are_not_an_overlap() {
        // "ob" ends one text and starts the other by coincidence.
        let result = stitched("send it to Bob", "obviously we should wait");
        assert_eq!(result.text, "send it to Bob obviously we should wait");
        assert_eq!(result.matched_chars, 0);
    }

    #[test]
    fn texts_without_common_words_are_placed_side_by_side() {
        let result = stitched("The budget is approved.", "Moving on to hiring.");
        assert_eq!(result.text, "The budget is approved. Moving on to hiring.");
        assert_eq!(result.matched_chars, 0);
    }

    #[test]
    fn a_phrase_repeated_far_from_the_seam_is_not_an_overlap() {
        let prev = "the budget is fine and after that we spent a long while on staffing, \
                    office space and the travel policy";
        let next = "the budget is fine for next year too";
        let result = stitched(prev, next);
        assert_eq!(result.matched_chars, 0);
        assert_eq!(result.text, format!("{prev} {next}"));
    }

    #[test]
    fn only_the_end_of_a_long_transcript_is_searched() {
        let earlier = "word ".repeat(500);
        let result = stitched(
            &format!("{earlier}and we close with the action items for next wee"),
            "the action items for next week are listed below",
        );
        assert!(result
            .text
            .ends_with("we close with the action items for next week are listed below"));
        assert!(result.text.starts_with("word word"));
    }

    #[test]
    fn empty_texts_are_harmless() {
        assert_eq!(stitched("", "hello").text, "hello");
        assert_eq!(stitched("hello", "").text, "hello");
        assert_eq!(stitched("", "").text, "");
    }

    #[test]
    fn spaces_are_added_only_where_the_script_uses_them() {
        assert_eq!(join_plain("Hello.", "World"), "Hello. World");
        assert_eq!(join_plain("hello", ", world"), "hello, world");
        assert_eq!(join_plain("你好。", "世界"), "你好。世界");
        assert_eq!(join_plain("OK", "好的"), "OK好的");
        assert_eq!(join_plain("line one\n", "line two"), "line one\nline two");
    }

    #[test]
    fn a_transcript_is_assembled_according_to_each_seam() {
        let cfg = StitchConfig::default();
        let mut transcript = String::new();

        assert_eq!(
            append_chunk_text(&mut transcript, "Good morning everyone.", Seam::Start, &cfg),
            None
        );
        assert_eq!(
            append_chunk_text(
                &mut transcript,
                "Let's begin with the sales figures for the last quar",
                Seam::Pause { gap_ms: 1_200 },
                &cfg
            ),
            None
        );
        assert_eq!(
            append_chunk_text(
                &mut transcript,
                "figures for the last quarter, which were strong.",
                Seam::Overlap { overlap_ms: 4_000 },
                &cfg
            ),
            Some(25)
        );
        assert_eq!(
            append_chunk_text(&mut transcript, "谢谢大家。", Seam::HardCut, &cfg),
            None
        );

        assert_eq!(
            transcript,
            "Good morning everyone. Let's begin with the sales figures for the last quarter, \
             which were strong.谢谢大家。"
        );
    }
}
