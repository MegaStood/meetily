//! How long a text is for a model, and how to divide it.

/// Longest part of a transcript that is summarized in one go.
const PART_TOKENS: usize = 6_000;
/// Meetings up to this length are summarized in a single pass. Longer ones
/// lost decisions and tasks that way, even when they fit in the model.
const SINGLE_PASS_TOKENS: usize = 12_000;
/// Room for the instructions around the text.
const PROMPT_TOKENS: usize = 1_000;

/// Estimates the number of tokens. Chinese, Japanese and Korean characters
/// and digits take far more room per character than Latin letters, so they
/// are counted apart (measured with the Qwen 3.5 tokenizer).
pub fn estimate_tokens(text: &str) -> usize {
    let hundredths: usize = text
        .chars()
        .map(|c| match c {
            '0'..='9' => 100,
            _ if is_cjk(c) => 70,
            _ => 35,
        })
        .sum();
    hundredths.div_ceil(100)
}

fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x1100..=0x11FF       // Hangul letters
        | 0x2E80..=0x9FFF     // CJK punctuation, kana, ideographs
        | 0xAC00..=0xD7AF     // Hangul syllables
        | 0xF900..=0xFAFF     // compatibility ideographs
        | 0xFF00..=0xFFEF     // full-width forms
        | 0x20000..=0x3FFFF)  // rarer ideographs
}

/// How a transcript is fed to a local model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PartPlan {
    /// Longest text for a single pass.
    pub single_pass: usize,
    /// Longest part when the transcript is divided.
    pub part: usize,
}

impl PartPlan {
    /// `context` is the model's room for question and answer together,
    /// `answer` what is kept free for the answer, and `extra` the tokens of
    /// the user's own instructions.
    pub fn new(context: usize, answer: usize, extra: usize) -> Self {
        // A model with little room still gets half of it for the text.
        let room = context
            .saturating_sub(answer + PROMPT_TOKENS + extra)
            .max(context / 2)
            .max(1);
        Self {
            single_pass: room.min(SINGLE_PASS_TOKENS),
            part: room.min(PART_TOKENS),
        }
    }
}

/// Divides `text` into parts of about equal length, none much longer than
/// `max_tokens`. Cuts are made at line ends; only a line that is too long by
/// itself is cut inside, after a sentence if possible. Joining the parts gives
/// the text back unchanged.
pub fn split_text(text: &str, max_tokens: usize) -> Vec<String> {
    if text.is_empty() {
        return Vec::new();
    }
    let max_tokens = max_tokens.max(1);
    let pieces: Vec<&str> = text
        .split_inclusive('\n')
        .flat_map(|line| split_long_line(line, max_tokens))
        .collect();
    let sizes: Vec<usize> = pieces.iter().map(|p| estimate_tokens(p)).collect();
    let total: usize = sizes.iter().sum();
    // Equal shares, so that the last part is not a few stray lines.
    let share = total.div_ceil(total.div_ceil(max_tokens).max(1)).max(1);

    let mut parts: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut current_size = 0;
    let mut before = 0;
    for (piece, size) in pieces.into_iter().zip(sizes) {
        let share_is_full = before >= (parts.len() + 1) * share;
        if !current.is_empty() && (share_is_full || current_size + size > max_tokens) {
            parts.push(std::mem::take(&mut current));
            current_size = 0;
        }
        current.push_str(piece);
        current_size += size;
        before += size;
    }
    parts.push(current);
    parts
}

/// Cuts one line into pieces of at most `max_tokens` (at least one character).
fn split_long_line(line: &str, max_tokens: usize) -> Vec<&str> {
    let mut pieces = Vec::new();
    let mut rest = line;
    while estimate_tokens(rest) > max_tokens {
        let mut end = 0;
        let mut after_sentence = None;
        let mut after_space = None;
        let mut hundredths = 0;
        for (index, c) in rest.char_indices() {
            hundredths += match c {
                '0'..='9' => 100,
                _ if is_cjk(c) => 70,
                _ => 35,
            };
            if hundredths > max_tokens * 100 && end > 0 {
                break;
            }
            end = index + c.len_utf8();
            if matches!(c, '。' | '！' | '？' | '.' | '!' | '?') {
                after_sentence = Some(end);
            } else if c.is_whitespace() {
                after_space = Some(end);
            }
        }
        let cut = after_sentence
            .filter(|cut| *cut > end / 2)
            .or(after_space)
            .unwrap_or(end);
        pieces.push(&rest[..cut]);
        rest = &rest[cut..];
    }
    if !rest.is_empty() {
        pieces.push(rest);
    }
    pieces
}

#[cfg(test)]
mod tests {
    use super::*;

    fn transcript(line: &str, count: usize) -> String {
        (0..count)
            .map(|i| format!("[{:02}:{:02}] Speaker 1: {line}", i / 60, i % 60))
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn chinese_counts_for_more_than_english() {
        assert_eq!(estimate_tokens("会议"), 2);
        assert_eq!(estimate_tokens(&"会".repeat(100)), 70);
        assert_eq!(estimate_tokens(&"a".repeat(100)), 35);
        assert_eq!(estimate_tokens("12"), 2);
        assert_eq!(estimate_tokens(""), 0);
    }

    #[test]
    fn a_three_hour_chinese_meeting_no_longer_overflows() {
        // 62,000 characters, 36,000 real tokens: failed in one piece before.
        let text = transcript("嗯，关于库存管理这件事，我觉得跟上个星期比没有太大的变化。", 1_350);
        let plan = PartPlan::new(32_468, 4_096, 0);
        assert!(estimate_tokens(&text) > plan.single_pass);
        let parts = split_text(&text, plan.part);
        assert_eq!(parts.concat(), text);
        assert!(parts.iter().all(|p| estimate_tokens(p) <= plan.part));
        assert!(parts.iter().skip(1).all(|p| p.starts_with('[')), "cut inside a line");
        let shortest = parts.iter().map(|p| estimate_tokens(p)).min().unwrap();
        assert!(shortest > plan.part / 2, "a part of only {shortest} tokens");
    }

    #[test]
    fn a_single_long_line_is_cut_after_a_sentence() {
        let text = "今天讨论预算。".repeat(200);
        let parts = split_text(&text, 100);
        assert_eq!(parts.concat(), text);
        assert!(parts.len() > 5);
        assert!(parts.iter().all(|p| p.ends_with('。') && estimate_tokens(p) <= 100));
    }

    #[test]
    fn text_without_any_break_still_ends() {
        let text = "é會".repeat(50);
        assert_eq!(split_text(&text, 1).concat(), text);
        assert!(split_text("", 10).is_empty());
        assert_eq!(split_text("short", 10), vec!["short"]);
    }

    #[test]
    fn plan_respects_small_models_and_user_instructions() {
        let builtin = PartPlan::new(32_468, 4_096, 0);
        assert_eq!((builtin.single_pass, builtin.part), (12_000, 6_000));
        let small = PartPlan::new(4_000, 0, 500);
        assert_eq!((small.single_pass, small.part), (2_500, 2_500));
        let tiny = PartPlan::new(1_748, 4_096, 0);
        assert_eq!(tiny.part, 874);
    }
}
