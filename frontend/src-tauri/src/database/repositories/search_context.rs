//! Short text snippets around a search match.
//!
//! Transcripts are often Chinese or Japanese, where one character takes
//! three bytes in UTF-8. Every position here is therefore counted in
//! characters and every slice is cut on a character boundary, so a snippet
//! never splits a character (slicing a `&str` inside one panics).

/// Characters kept on each side of the match.
pub const CONTEXT_CHARS: usize = 100;

/// Characters shown when the text holds no match.
pub const FALLBACK_CHARS: usize = 200;

const ELLIPSIS: &str = "...";

/// Finds `needle` in `haystack` ignoring letter case and returns the byte
/// range of the match in `haystack` itself.
///
/// Lowercasing can change a character's byte length (`'İ'` becomes two
/// characters), so the search runs on a lowercased copy that remembers which
/// original character each of its bytes came from.
pub fn find_ignoring_case(haystack: &str, needle: &str) -> Option<(usize, usize)> {
    let needle_lower = needle.to_lowercase();
    if needle_lower.is_empty() {
        return None;
    }

    let mut lower = String::with_capacity(haystack.len());
    // For each byte of `lower`: (start, end) bytes of its original character.
    let mut origin = Vec::with_capacity(haystack.len());
    for (start, ch) in haystack.char_indices() {
        let end = start + ch.len_utf8();
        for folded in ch.to_lowercase() {
            lower.push(folded);
            origin.extend(std::iter::repeat((start, end)).take(folded.len_utf8()));
        }
    }

    let found = lower.find(&needle_lower)?;
    let (start, _) = origin[found];
    let (_, end) = origin[found + needle_lower.len() - 1];
    Some((start, end))
}

/// Text around the first match of `query`, with `...` where text was cut.
/// Without a match, the start of the transcript.
pub fn match_context(transcript: &str, query: &str) -> String {
    let Some((match_start, match_end)) = find_ignoring_case(transcript, query) else {
        return transcript.chars().take(FALLBACK_CHARS).collect();
    };

    let start = transcript[..match_start]
        .char_indices()
        .rev()
        .nth(CONTEXT_CHARS - 1)
        .map_or(0, |(index, _)| index);
    let end = transcript[match_end..]
        .char_indices()
        .nth(CONTEXT_CHARS)
        .map_or(transcript.len(), |(index, _)| match_end + index);

    let mut context = String::with_capacity(end - start + 2 * ELLIPSIS.len());
    if start > 0 {
        context.push_str(ELLIPSIS);
    }
    context.push_str(&transcript[start..end]);
    if end < transcript.len() {
        context.push_str(ELLIPSIS);
    }
    context
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repeat(text: &str, times: usize) -> String {
        text.repeat(times)
    }

    #[test]
    fn japanese_match_far_into_the_text_does_not_panic() {
        // 101 three-byte characters before the match: the old code started
        // its snippet 100 bytes back, inside a character, and panicked.
        let transcript = format!("{}会議の議事録{}", repeat("あ", 101), repeat("い", 150));
        let context = match_context(&transcript, "議事録");
        assert!(context.starts_with(ELLIPSIS));
        assert!(context.ends_with(ELLIPSIS));
        assert!(context.contains("会議の議事録"));
        let body = context.trim_matches('.');
        assert_eq!(
            body.chars().count(),
            CONTEXT_CHARS + "議事録".chars().count() + CONTEXT_CHARS
        );
    }

    #[test]
    fn chinese_and_cantonese_text_near_both_ends() {
        let transcript = "我哋今日傾下預算，跟住再講人手。";
        assert_eq!(match_context(transcript, "預算"), transcript);
        assert_eq!(match_context(transcript, "我哋"), transcript);
        assert_eq!(match_context(transcript, "人手。"), transcript);
    }

    #[test]
    fn keeps_exactly_the_context_window_in_characters() {
        let transcript = format!("{}X{}", repeat("前", 150), repeat("後", 150));
        let context = match_context(&transcript, "x");
        assert_eq!(
            context,
            format!(
                "{ELLIPSIS}{}X{}{ELLIPSIS}",
                repeat("前", 100),
                repeat("後", 100)
            )
        );
    }

    #[test]
    fn english_matches_ignore_case_and_keep_original_spelling() {
        let transcript = "Budget review: the BUDGET is approved.";
        assert_eq!(find_ignoring_case(transcript, "budget"), Some((0, 6)));
        assert_eq!(match_context(transcript, "bUdGeT"), transcript);
    }

    #[test]
    fn lowercasing_that_changes_length_maps_back_to_the_original() {
        // 'İ' (2 bytes) lowercases to 'i' + a combining dot (3 bytes), so
        // byte offsets in the lowercased copy run ahead of the original.
        let transcript = "İİİ meeting notes";
        let (start, end) = find_ignoring_case(transcript, "notes").unwrap();
        assert_eq!(&transcript[start..end], "notes");
        assert_eq!(match_context(transcript, "NOTES"), transcript);
    }

    #[test]
    fn match_inside_a_folded_character_returns_the_whole_character() {
        // "i" alone matches the first part of what 'İ' lowercases to.
        let (start, end) = find_ignoring_case("aİb", "i").unwrap();
        assert_eq!(&"aİb"[start..end], "İ");
    }

    #[test]
    fn mixed_scripts_with_emoji() {
        let transcript = format!(
            "{}😀 次回は Qwen3-ASR を試す 🎉{}",
            repeat("é", 120),
            repeat("ü", 120)
        );
        let context = match_context(&transcript, "qwen3-asr");
        assert!(context.contains("次回は Qwen3-ASR を試す"));
    }

    #[test]
    fn no_match_returns_the_first_characters() {
        let transcript = repeat("議", 300);
        assert_eq!(
            match_context(&transcript, "予算"),
            repeat("議", FALLBACK_CHARS)
        );
        assert_eq!(match_context("短い", "予算"), "短い");
    }

    #[test]
    fn empty_query_has_no_match() {
        assert_eq!(find_ignoring_case("anything", ""), None);
    }
}
