//! Joining the text of two chunks.
//!
//! When two chunks share a few seconds of audio the model transcribes those
//! seconds twice. [`stitch`] finds the repeated words at the end of the first
//! text and the start of the second and keeps them once. The first and last
//! word of an overlapped chunk are often cut in half, so the match does not
//! have to touch the very edge of either text: whatever lies beyond it is
//! treated as a damaged fragment and dropped.
//!
//! The approach follows CapsWriter-Offline's text merger, with two changes:
//!
//! - A match must carry a minimum *weight*, where a Chinese character or a
//!   Korean syllable counts double, so two stray Latin letters or two kana
//!   can no longer pass for an overlap.
//! - The texts are compared without punctuation, with katakana read as
//!   hiragana and full-width letters as ordinary ones, because a model often
//!   writes the same seconds differently at the two edges of a cut.

use crate::chunking::Seam;

/// Settings for [`stitch`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StitchConfig {
    /// How many characters at the end of the first text and the start of the
    /// second are searched for the repeated words, counting only the
    /// characters that are compared (punctuation is left out).
    pub window_chars: usize,
    /// Smallest match that counts as an overlap. Letters, digits and kana
    /// weigh 1, Chinese characters and Korean syllables weigh 2, spaces
    /// weigh nothing.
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

/// The two sides of a seam with the repeated words kept on one side only,
/// for callers that keep the texts apart (one transcript row per chunk).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StitchedParts {
    /// The first text, ending inside or at the end of the repeated passage.
    /// Anything it had after that passage was a fragment damaged by the cut.
    pub prev: String,
    /// The second text from the point where the first one stops.
    pub next: String,
    /// Length of the repeated passage. Zero means no overlap was recognised
    /// and both texts are returned unchanged.
    pub matched_chars: usize,
}

/// Joins two texts that are expected to repeat some words at their seam.
pub fn stitch(prev: &str, next: &str, cfg: &StitchConfig) -> Stitched {
    let Some(found) = find_repeat(prev, next, cfg) else {
        return Stitched {
            text: join_plain(prev, next),
            matched_chars: 0,
        };
    };
    // Keep the first text up to the end of the match, then continue with the
    // second text right after its copy of the match.
    let (kept, rest) = found.split_after(found.len());
    Stitched {
        text: format!("{kept}{rest}"),
        matched_chars: found.chars_in_prev(),
    }
}

/// Removes the words two texts repeat at their seam, keeping the texts apart.
///
/// Read one after the other, the two parts give the same transcript as
/// [`stitch`]. The difference is where the first part stops: a repeated
/// passage often ends in the middle of a word ("...the last quar" followed by
/// "...the last quarter"), and a row should not end with half a word. So the
/// parts are divided at the last place inside the passage that is not within
/// a word. Scripts written without spaces have no such places to look for
/// and are divided at the end of the passage.
pub fn stitch_parts(prev: &str, next: &str, cfg: &StitchConfig) -> StitchedParts {
    let Some(found) = find_repeat(prev, next, cfg) else {
        return StitchedParts {
            prev: prev.to_string(),
            next: next.to_string(),
            matched_chars: 0,
        };
    };
    let (kept, rest) = found.split_after(found.word_boundary());
    StitchedParts {
        prev: kept.to_string(),
        next: rest.to_string(),
        matched_chars: found.chars_in_prev(),
    }
}

/// A repeated passage located in both texts.
///
/// The two texts may write the passage differently (punctuation, spaces,
/// katakana for hiragana), so it is kept as the positions of its matched
/// characters in each text: `prev_at[k]` and `next_at[k]` are the character
/// indices of the `k`-th matched character in the first and second text.
struct Repeat<'a> {
    prev_core: &'a str,
    next_core: &'a str,
    prev_at: Vec<usize>,
    next_at: Vec<usize>,
}

impl<'a> Repeat<'a> {
    /// Number of matched characters.
    fn len(&self) -> usize {
        self.prev_at.len()
    }

    /// Length of the passage as the first text writes it, punctuation and
    /// spaces included.
    fn chars_in_prev(&self) -> usize {
        match (self.prev_at.first(), self.prev_at.last()) {
            (Some(first), Some(last)) => last - first + 1,
            _ => 0,
        }
    }

    /// Divides the texts after the `taken`-th matched character: the first
    /// text up to that point and the second text from that point on. Spaces
    /// both texts have right there stay with the first part.
    fn split_after(&self, taken: usize) -> (&'a str, &'a str) {
        let prev_chars: Vec<char> = self.prev_core.chars().collect();
        let next_chars: Vec<char> = self.next_core.chars().collect();
        let mut keep_to = self.prev_at[taken - 1] + 1;
        let mut rest_from = self.next_at[taken - 1] + 1;
        while prev_chars.get(keep_to).is_some_and(|c| c.is_whitespace())
            && next_chars.get(rest_from).is_some_and(|c| c.is_whitespace())
        {
            keep_to += 1;
            rest_from += 1;
        }
        (
            &self.prev_core[..byte_offset(self.prev_core, keep_to)],
            &self.next_core[byte_offset(self.next_core, rest_from)..],
        )
    }

    /// The largest number of matched characters the first text can keep
    /// without the division falling inside a word. Falls back to the whole
    /// passage when every position is inside a word.
    fn word_boundary(&self) -> usize {
        let next_chars: Vec<char> = self.next_core.chars().collect();
        (1..=self.len())
            .rev()
            .find(|&taken| {
                let at = self.next_at[taken - 1];
                let inside_a_word = is_word_char(next_chars[at])
                    && next_chars.get(at + 1).is_some_and(|&c| is_word_char(c));
                !inside_a_word
            })
            .unwrap_or(self.len())
    }
}

fn find_repeat<'a>(prev: &'a str, next: &'a str, cfg: &StitchConfig) -> Option<Repeat<'a>> {
    let prev_core = prev.trim_end_matches(is_separator);
    let next_core = next.trim_start_matches(is_separator);

    let prev_chars = matchable(prev_core);
    let next_chars = matchable(next_core);
    let tail = &prev_chars[prev_chars.len().saturating_sub(cfg.window_chars)..];
    let head = &next_chars[..next_chars.len().min(cfg.window_chars)];

    let tail_text: Vec<char> = tail.iter().map(|m| m.c).collect();
    let head_text: Vec<char> = head.iter().map(|m| m.c).collect();
    let overlap = best_overlap(&tail_text, &head_text, cfg.min_match_weight)?;

    let positions = |side: &[Matchable], start: usize| {
        side[start..start + overlap.len]
            .iter()
            .map(|m| m.at)
            .collect::<Vec<usize>>()
    };
    Some(Repeat {
        prev_core,
        next_core,
        prev_at: positions(tail, overlap.tail_start),
        next_at: positions(head, overlap.head_start),
    })
}

/// One character as the matcher compares it, and its index in the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Matchable {
    c: char,
    at: usize,
}

/// The characters of `text` that carry the words, in the form used for
/// comparing two transcriptions of the same audio.
///
/// A model that hears the same seconds twice often writes them differently
/// at the edges of a chunk: "数据，然后" against "数据。然后", "ください 原稿"
/// against "ください原稿", "ハイちゃん" against "はいちゃん". So punctuation is
/// left out, katakana is read as hiragana, full-width Latin letters and
/// digits as ordinary ones, and letter case is ignored. Spaces are kept only
/// between words of scripts that use them, as a single space.
fn matchable(text: &str) -> Vec<Matchable> {
    let mut kept: Vec<Matchable> = Vec::new();
    for (at, c) in text.chars().enumerate() {
        if c.is_whitespace() {
            if kept.last().is_some_and(|m| m.c != ' ') {
                kept.push(Matchable { c: ' ', at });
            }
        } else if c.is_alphanumeric() {
            kept.push(Matchable { c: fold(c), at });
        }
    }
    let script_uses_spaces = |m: Option<&Matchable>| m.is_some_and(|m| !is_cjk(m.c));
    (0..kept.len())
        .filter(|&i| {
            kept[i].c != ' '
                || (script_uses_spaces(i.checked_sub(1).and_then(|p| kept.get(p)))
                    && script_uses_spaces(kept.get(i + 1)))
        })
        .map(|i| kept[i])
        .collect()
}

/// Katakana to hiragana, full-width ASCII to ASCII, then lower case.
fn fold(c: char) -> char {
    let code = u32::from(c);
    let c = match code {
        0x30A1..=0x30F6 => char::from_u32(code - 0x60).unwrap_or(c),
        0xFF01..=0xFF5E => char::from_u32(code - 0xFEE0).unwrap_or(c),
        _ => c,
    };
    c.to_lowercase().next().unwrap_or(c)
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
/// the head, so only matches ending in the tail's second half and starting
/// in the head's first half qualify. Among those, length dominates and
/// position breaks ties.
///
/// Half, not less: four seconds of speech are 30 to 60 characters, and when
/// a model mishears the first or last words of the shared seconds the
/// longest clean run sits well inside them. A quarter of the 100-character
/// window rejected real overlaps of Japanese memos.
fn best_overlap(tail: &[char], head: &[char], min_weight: usize) -> Option<Overlap> {
    let tail_end_after = tail.len() / 2;
    let head_start_until = head.len() / 2;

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
            c if is_han_or_hangul(c) => 2,
            c if c.is_alphanumeric() => 1,
            _ => 0,
        })
        .sum()
}

/// Characters of a word in a script that separates words with spaces.
fn is_word_char(c: char) -> bool {
    (c.is_alphanumeric() && !is_cjk(c)) || matches!(c, '\'' | '\u{2019}' | '-')
}

fn is_separator(c: char) -> bool {
    c.is_whitespace() || c.is_ascii_punctuation() || is_cjk_punctuation(c)
}

fn is_cjk_like(c: char) -> bool {
    is_cjk(c) || is_cjk_punctuation(c)
}

/// Chinese characters and Korean syllables: a single one carries about a
/// word of meaning. A kana is a single sound, like a Latin letter, so two
/// kana in common are as weak a sign of an overlap as two letters ("ほう",
/// "って").
fn is_han_or_hangul(c: char) -> bool {
    is_cjk(c) && !matches!(u32::from(c), 0x3040..=0x30FF)
}

/// Chinese characters, Japanese kana and Korean syllables: scripts written
/// without spaces between words.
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
    fn an_overlap_punctuated_differently_is_still_found() {
        // Whisper on a 4 s overlap of a Japanese memo: the first piece heard
        // the words with pauses and wrote commas, the second did not. No
        // run of identical characters is long enough and well placed, so
        // matching on the raw text kept the whole phrase twice.
        let result = stitched(
            "じゃあ次の議題に行きます。会議は、ええと、来週の、月曜日",
            "会議はええと来週の月曜日に変更です。",
        );
        assert_eq!(
            result.text,
            "じゃあ次の議題に行きます。会議は、ええと、来週の、月曜日に変更です。"
        );
    }

    #[test]
    fn a_space_one_text_put_between_japanese_words_does_not_break_the_match() {
        // From a real Whisper run: the second piece wrote a space the first
        // did not ("ください 原稿").
        let result = stitched(
            "ミディアムレアにしてポテトを一つ付けてください原稿とコピーは",
            "にしてポテトを一つつけてください 原稿とコピーは用意に見分けがつく",
        );
        assert_eq!(
            result.text,
            "ミディアムレアにしてポテトを一つ付けてください原稿とコピーは用意に見分けがつく"
        );
    }

    #[test]
    fn katakana_and_hiragana_spellings_of_a_word_match() {
        let result = stitched(
            "今日はね、ハイチャンガイルカラ",
            "はいちゃんがいるから大丈夫ですよ",
        );
        assert_eq!(result.text, "今日はね、ハイチャンガイルカラ大丈夫ですよ");
    }

    #[test]
    fn two_kana_in_common_are_not_an_overlap() {
        // "かな" ends one text and starts the other by coincidence. Two kana
        // are two sounds, as weak a sign as two Latin letters.
        let result = stitched("それはどうかな", "かなり大きい会社です");
        assert_eq!(result.text, "それはどうかなかなり大きい会社です");
        assert_eq!(result.matched_chars, 0);
    }

    #[test]
    fn full_width_letters_match_ordinary_ones() {
        let result = stitched(
            "次のリリースはＱ３の終わりにＯＫを",
            "Q3の終わりにOKをもらう予定です",
        );
        assert_eq!(
            result.text,
            "次のリリースはＱ３の終わりにＯＫをもらう予定です"
        );
    }

    #[test]
    fn matchable_text_drops_punctuation_folds_kana_and_keeps_latin_spaces() {
        let as_text = |text: &str| matchable(text).iter().map(|m| m.c).collect::<String>();
        assert_eq!(as_text("会議は、ええと。 来週"), "会議はええと来週");
        assert_eq!(as_text("ハイチャン！"), "はいちゃん");
        assert_eq!(as_text("ＯＫ， Ｑ３"), "ok q3");
        assert_eq!(
            as_text("Hello,   World. 你好 ready"),
            "hello world你好ready"
        );
        assert_eq!(as_text("  it's  "), "its");
        // Positions point back into the original text.
        let positions: Vec<usize> = matchable("a, b").iter().map(|m| m.at).collect();
        assert_eq!(positions, vec![0, 2, 3]);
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
    fn parts_are_divided_before_a_word_the_first_text_only_half_heard() {
        let cfg = StitchConfig::default();
        let prev = "这个 feature 我们下个 sprint 再做，因为 backend 还没 rea";
        let next = "backend 还没 ready，所以先做 UI。";

        let parts = stitch_parts(prev, next, &cfg);
        assert_eq!(
            parts.prev,
            "这个 feature 我们下个 sprint 再做，因为 backend 还没 "
        );
        assert_eq!(parts.next, "ready，所以先做 UI。");
        assert_eq!(parts.matched_chars, "backend 还没 rea".chars().count());
        assert_eq!(parts.prev + &parts.next, stitch(prev, next, &cfg).text);
    }

    #[test]
    fn parts_keep_the_whole_passage_in_the_first_text_when_it_ends_on_a_word() {
        let parts = stitch_parts(
            "so we need to ship the release",
            "eed to ship the release before Friday.",
            &StitchConfig::default(),
        );
        assert_eq!(parts.prev, "so we need to ship the release");
        assert_eq!(parts.next, " before Friday.");
    }

    #[test]
    fn parts_never_divide_an_apostrophe_word() {
        let parts = stitch_parts(
            "I think that it's",
            "think that it's fine for now.",
            &StitchConfig::default(),
        );
        assert_eq!(parts.prev, "I think that it's");
        assert_eq!(parts.next, " fine for now.");
    }

    #[test]
    fn chinese_parts_are_divided_at_the_end_of_the_passage() {
        let parts = stitch_parts(
            "首先看一下华东区的数",
            "看一下华东区的数据，然后再看华南区。",
            &StitchConfig::default(),
        );
        assert_eq!(parts.prev, "首先看一下华东区的数");
        assert_eq!(parts.next, "据，然后再看华南区。");
    }

    #[test]
    fn a_passage_inside_one_long_word_is_divided_at_its_end() {
        // No position in "internationali" is outside a word.
        let parts = stitch_parts(
            "the internationali",
            "internationalisation work is done",
            &StitchConfig::default(),
        );
        assert_eq!(parts.prev, "the internationali");
        assert_eq!(parts.next, "sation work is done");
    }

    #[test]
    fn parts_are_returned_unchanged_when_nothing_repeats() {
        let parts = stitch_parts(
            "The budget is approved. ",
            " Moving on to hiring.",
            &StitchConfig::default(),
        );
        assert_eq!(parts.prev, "The budget is approved. ");
        assert_eq!(parts.next, " Moving on to hiring.");
        assert_eq!(parts.matched_chars, 0);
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
