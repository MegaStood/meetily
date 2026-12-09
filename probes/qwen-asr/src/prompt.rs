//! Qwen3-ASR prompt construction and output parsing (pure, no llama.cpp).
//!
//! Official format (Qwen3-ASR chat template):
//!   <|im_start|>system\n{context}<|im_end|>\n
//!   <|im_start|>user\n<|audio_start|><|audio_pad|><|audio_end|><|im_end|>\n
//!   <|im_start|>assistant\n
//! The model answers `language {Lang}<asr_text>{transcript}`. Forcing a language
//! means pre-filling `language {Lang}<asr_text>` after the assistant header.

/// How the media marker is wrapped. llama.cpp inserts its own begin/end
/// strings around the audio embeddings; older builds use the wrong ones for
/// Qwen3-ASR, so we can optionally add the model's real tokens ourselves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioWrap {
    /// Rely on llama.cpp's own begin/end strings only.
    LibraryOnly,
    /// Also put `<|audio_start|>` / `<|audio_end|>` around the marker.
    ExplicitTokens,
}

#[derive(Debug, Clone, Default)]
pub struct PromptOptions {
    /// Free-text context (names, terms, previous chunk text). Empty = none.
    pub context: String,
    /// Force output language, e.g. "English", "Chinese", "Cantonese". None = auto-detect.
    pub language: Option<String>,
}

pub fn build_prompt(marker: &str, opts: &PromptOptions, wrap: AudioWrap) -> String {
    let audio = match wrap {
        AudioWrap::LibraryOnly => marker.to_string(),
        AudioWrap::ExplicitTokens => format!("<|audio_start|>{marker}<|audio_end|>"),
    };
    let mut p = format!(
        "<|im_start|>system\n{}<|im_end|>\n<|im_start|>user\n{audio}<|im_end|>\n<|im_start|>assistant\n",
        opts.context
    );
    if let Some(lang) = &opts.language {
        p.push_str(&format!("language {lang}<asr_text>"));
    }
    p
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AsrOutput {
    /// Detected or forced language, if the model printed one.
    pub language: Option<String>,
    pub text: String,
}

/// Split raw model output into language + transcript.
/// `forced_language` is used when the prompt pre-filled the language header.
pub fn parse_output(raw: &str, forced_language: Option<&str>) -> AsrOutput {
    let raw = raw.trim_end_matches("<|im_end|>").trim();
    if let Some(lang) = forced_language {
        return AsrOutput { language: Some(lang.to_string()), text: raw.to_string() };
    }
    match raw.split_once("<asr_text>") {
        Some((head, text)) => AsrOutput {
            language: head.trim().strip_prefix("language").map(|l| l.trim().to_string()).filter(|l| !l.is_empty()),
            text: text.trim().to_string(),
        },
        None => AsrOutput { language: None, text: raw.to_string() },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_auto_language_library_wrap() {
        let p = build_prompt("<__media__>", &PromptOptions::default(), AudioWrap::LibraryOnly);
        assert_eq!(
            p,
            "<|im_start|>system\n<|im_end|>\n<|im_start|>user\n<__media__><|im_end|>\n<|im_start|>assistant\n"
        );
    }

    #[test]
    fn prompt_with_context_language_and_explicit_tokens() {
        let opts = PromptOptions { context: "Meetily, Qwen".into(), language: Some("Chinese".into()) };
        let p = build_prompt("<M>", &opts, AudioWrap::ExplicitTokens);
        assert!(p.contains("system\nMeetily, Qwen<|im_end|>"));
        assert!(p.contains("<|audio_start|><M><|audio_end|>"));
        assert!(p.ends_with("assistant\nlanguage Chinese<asr_text>"));
    }

    #[test]
    fn parses_detected_language() {
        let o = parse_output("language English<asr_text>Hello world.<|im_end|>", None);
        assert_eq!(o.language.as_deref(), Some("English"));
        assert_eq!(o.text, "Hello world.");
    }

    #[test]
    fn parses_forced_language() {
        let o = parse_output(" 你好 ", Some("Chinese"));
        assert_eq!(o, AsrOutput { language: Some("Chinese".into()), text: "你好".into() });
    }

    #[test]
    fn parses_missing_header() {
        let o = parse_output("just text", None);
        assert_eq!(o.language, None);
        assert_eq!(o.text, "just text");
    }

    #[test]
    fn parses_empty_language_header_as_none() {
        let o = parse_output("language None<asr_text>", None);
        assert_eq!(o.language.as_deref(), Some("None"));
        assert_eq!(o.text, "");
    }
}
