//! Language codes of the app to the language names Qwen3-ASR expects.

/// The languages Qwen3-ASR can be told to write, as `(code, model name)`.
/// The codes are the ones the language lists of the app use.
pub const LANGUAGES: &[(&str, &str)] = &[
    ("zh", "Chinese"),
    ("yue", "Cantonese"),
    ("en", "English"),
    ("ar", "Arabic"),
    ("de", "German"),
    ("fr", "French"),
    ("es", "Spanish"),
    ("pt", "Portuguese"),
    ("id", "Indonesian"),
    ("it", "Italian"),
    ("ko", "Korean"),
    ("ru", "Russian"),
    ("th", "Thai"),
    ("vi", "Vietnamese"),
    ("ja", "Japanese"),
    ("tr", "Turkish"),
    ("hi", "Hindi"),
    ("ms", "Malay"),
    ("nl", "Dutch"),
    ("sv", "Swedish"),
    ("da", "Danish"),
    ("fi", "Finnish"),
    ("pl", "Polish"),
    ("cs", "Czech"),
    ("fil", "Filipino"),
    ("fa", "Persian"),
    ("el", "Greek"),
    ("hu", "Hungarian"),
    ("mk", "Macedonian"),
    ("ro", "Romanian"),
];

/// Other spellings people and settings use for a listed code.
const ALIASES: &[(&str, &str)] = &[
    ("cmn", "zh"),
    ("zh-cn", "zh"),
    ("zh-tw", "zh"),
    ("zh-hans", "zh"),
    ("zh-hant", "zh"),
    ("zh-hk", "yue"),
    ("yue-hk", "yue"),
    ("tl", "fil"),
];

/// What a language setting means for the model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LanguageChoice {
    /// The model detects the language itself.
    Detect,
    /// The model is told to write this language.
    Forced(&'static str),
    /// A language the model was not trained on; it detects instead.
    Unsupported,
}

impl LanguageChoice {
    /// The language name to send to the model, if one is forced.
    pub fn forced(self) -> Option<&'static str> {
        match self {
            LanguageChoice::Forced(name) => Some(name),
            LanguageChoice::Detect | LanguageChoice::Unsupported => None,
        }
    }
}

/// Reads the `language` argument of the import and re-transcription commands.
///
/// Nothing, `auto` and Whisper's `auto-translate` all mean detection: this
/// model transcribes, it does not translate.
pub fn choose(code: Option<&str>) -> LanguageChoice {
    let Some(code) = code.map(str::trim).filter(|code| !code.is_empty()) else {
        return LanguageChoice::Detect;
    };
    let code = code.to_ascii_lowercase().replace('_', "-");
    if code == "auto" || code == "auto-translate" {
        return LanguageChoice::Detect;
    }
    let code = ALIASES
        .iter()
        .find(|(alias, _)| *alias == code)
        .map_or(code.as_str(), |(_, target)| *target);
    LANGUAGES
        .iter()
        .find(|(listed, _)| *listed == code)
        .map_or(LanguageChoice::Unsupported, |(_, name)| {
            LanguageChoice::Forced(name)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_choice_and_auto_mean_detection() {
        for code in [
            None,
            Some(""),
            Some("  "),
            Some("auto"),
            Some("AUTO"),
            Some("auto-translate"),
        ] {
            assert_eq!(choose(code), LanguageChoice::Detect, "{code:?}");
        }
    }

    #[test]
    fn listed_codes_map_to_the_names_the_model_knows() {
        assert_eq!(choose(Some("zh")), LanguageChoice::Forced("Chinese"));
        assert_eq!(choose(Some("yue")), LanguageChoice::Forced("Cantonese"));
        assert_eq!(choose(Some("en")), LanguageChoice::Forced("English"));
        assert_eq!(choose(Some(" EN ")), LanguageChoice::Forced("English"));
        assert_eq!(choose(Some("fil")), LanguageChoice::Forced("Filipino"));
    }

    #[test]
    fn regional_spellings_are_understood() {
        assert_eq!(choose(Some("zh-CN")), LanguageChoice::Forced("Chinese"));
        assert_eq!(choose(Some("zh_TW")), LanguageChoice::Forced("Chinese"));
        assert_eq!(choose(Some("cmn")), LanguageChoice::Forced("Chinese"));
        assert_eq!(choose(Some("zh-HK")), LanguageChoice::Forced("Cantonese"));
        assert_eq!(choose(Some("tl")), LanguageChoice::Forced("Filipino"));
    }

    #[test]
    fn languages_the_model_does_not_know_fall_back_to_detection() {
        // Whisper offers these, Qwen3-ASR does not.
        for code in ["he", "uk", "ca", "xx"] {
            assert_eq!(choose(Some(code)), LanguageChoice::Unsupported, "{code}");
            assert_eq!(choose(Some(code)).forced(), None);
        }
    }

    #[test]
    fn the_list_has_thirty_distinct_languages_and_valid_aliases() {
        assert_eq!(LANGUAGES.len(), 30);
        let mut codes: Vec<_> = LANGUAGES.iter().map(|(code, _)| *code).collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), 30);
        for (alias, target) in ALIASES {
            assert!(
                LANGUAGES.iter().any(|(code, _)| code == target),
                "{alias} -> {target}"
            );
            assert!(
                !LANGUAGES.iter().any(|(code, _)| code == alias),
                "{alias} is already a code"
            );
        }
    }
}
