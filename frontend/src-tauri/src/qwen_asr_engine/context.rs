//! The text handed to Qwen3-ASR next to the audio: an instruction for
//! mixed-language meetings and the glossary.
//!
//! The model reads this as its system prompt. It is a hint, not a rule: the
//! model may still write a name differently.

use crate::audio::glossary::Glossary;

/// Sent with the language "Chinese". Measured with the probe
/// (`probes/qwen-asr`): without it, whole English sentences between Chinese
/// ones were translated or dropped.
pub const KEEP_SPOKEN_LANGUAGES: &str = "This recording may switch between Cantonese, Mandarin and English. Transcribe each sentence in the language spoken; do not translate.";

/// The language name that stands for "Chinese, possibly mixed with English".
const MIXED_MEETING_LANGUAGE: &str = "Chinese";

/// Builds the system prompt for one job. Empty when there is nothing to say,
/// which leaves the model exactly as it runs without a context.
pub fn context_prompt(forced_language: Option<&str>, glossary: &Glossary) -> String {
    let mut parts: Vec<String> = Vec::new();
    if forced_language == Some(MIXED_MEETING_LANGUAGE) {
        parts.push(KEEP_SPOKEN_LANGUAGES.to_string());
    }
    if !glossary.is_empty() {
        parts.push(format!(
            "Names and terms that may be spoken: {}.",
            glossary.as_list()
        ));
    }
    parts.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_to_say_gives_an_empty_prompt() {
        assert_eq!(context_prompt(None, &Glossary::default()), "");
        assert_eq!(context_prompt(Some("English"), &Glossary::default()), "");
        assert_eq!(context_prompt(Some("Cantonese"), &Glossary::default()), "");
    }

    #[test]
    fn chinese_gets_the_instruction_for_mixed_meetings() {
        assert_eq!(
            context_prompt(Some("Chinese"), &Glossary::default()),
            KEEP_SPOKEN_LANGUAGES
        );
    }

    #[test]
    fn glossary_is_listed_in_one_sentence() {
        let glossary = Glossary::parse("Acme\n陳大文");
        assert_eq!(
            context_prompt(None, &glossary),
            "Names and terms that may be spoken: Acme, 陳大文."
        );
        assert_eq!(
            context_prompt(Some("Chinese"), &glossary),
            format!("{KEEP_SPOKEN_LANGUAGES} Names and terms that may be spoken: Acme, 陳大文.")
        );
    }
}
