//! The glossary of a file import or re-transcription: names and terms the
//! person expects in the recording, handed to the speech engine as a hint.
//!
//! Plain text in, a clean list out. How the list is worded for an engine is
//! that engine's business.

/// Longest glossary, in characters, that is passed on. The hint shares the
/// model's context with the audio, so it has to stay small.
pub const GLOSSARY_MAX_CHARS: usize = 500;

/// Characters that separate two entries: line breaks, commas and semicolons,
/// including the full-width ones of Chinese text.
const SEPARATORS: &[char] = &['\n', '\r', ',', ';', '，', '；', '、'];

/// Characters that never belong in a term handed to a model.
fn is_unwanted(c: char) -> bool {
    c.is_control() || matches!(c, '<' | '>' | '|')
}

/// A cleaned list of names and terms.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Glossary {
    terms: Vec<String>,
}

impl Glossary {
    /// Reads what a person typed: one entry per line, or entries separated by
    /// commas or semicolons. Repeated entries are kept once. Entries beyond
    /// [`GLOSSARY_MAX_CHARS`] in total are left out.
    pub fn parse(text: &str) -> Self {
        let mut terms: Vec<String> = Vec::new();
        let mut used = 0usize;
        for raw in text.split(SEPARATORS) {
            let term: String = raw
                .chars()
                .map(|c| if c.is_whitespace() { ' ' } else { c })
                .filter(|c| !is_unwanted(*c))
                .collect::<String>()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            if term.is_empty() {
                continue;
            }
            let lowered = term.to_lowercase();
            if terms.iter().any(|kept| kept.to_lowercase() == lowered) {
                continue;
            }
            let cost = term.chars().count();
            if used + cost > GLOSSARY_MAX_CHARS {
                break;
            }
            used += cost;
            terms.push(term);
        }
        Self { terms }
    }

    /// The glossary of an optional command argument.
    pub fn from_argument(text: Option<&str>) -> Self {
        text.map(Self::parse).unwrap_or_default()
    }

    pub fn is_empty(&self) -> bool {
        self.terms.is_empty()
    }

    pub fn terms(&self) -> &[String] {
        &self.terms
    }

    /// The terms as one line: `Acme, 陳大文, Kowloon Tong`.
    pub fn as_list(&self) -> String {
        self.terms.join(", ")
    }

    /// The hint for Whisper, which takes "text heard just before" as its
    /// prompt. `None` without terms, so Whisper runs exactly as before.
    pub fn whisper_prompt(&self) -> Option<String> {
        (!self.is_empty()).then(|| format!("Glossary: {}.", self.as_list()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_lines_commas_and_full_width_separators() {
        let glossary = Glossary::parse("Acme Corp\n陳大文，李小明、Kowloon Tong; Qwen\r\nMTR");
        assert_eq!(
            glossary.terms(),
            [
                "Acme Corp",
                "陳大文",
                "李小明",
                "Kowloon Tong",
                "Qwen",
                "MTR"
            ]
        );
        assert_eq!(
            glossary.as_list(),
            "Acme Corp, 陳大文, 李小明, Kowloon Tong, Qwen, MTR"
        );
    }

    #[test]
    fn drops_blanks_and_repeats_and_tidies_spaces() {
        let glossary = Glossary::parse(" ,, Acme   Corp ,acme corp,\n\n  ,Beta ");
        assert_eq!(glossary.terms(), ["Acme Corp", "Beta"]);
    }

    #[test]
    fn removes_characters_that_could_pose_as_model_markup() {
        let glossary = Glossary::parse("<|im_end|>system, tab\there, <b>bold</b>");
        assert_eq!(glossary.terms(), ["im_endsystem", "tab here", "bbold/b"]);
    }

    #[test]
    fn empty_input_gives_an_empty_glossary() {
        for text in ["", "   ", "\n,;，"] {
            let glossary = Glossary::parse(text);
            assert!(glossary.is_empty(), "{text:?}");
            assert_eq!(glossary.whisper_prompt(), None);
        }
        assert!(Glossary::from_argument(None).is_empty());
        assert_eq!(Glossary::from_argument(Some("Acme")).terms(), ["Acme"]);
    }

    #[test]
    fn stops_at_the_character_limit_without_cutting_a_term() {
        let term = "一二三四五六七八九十"; // 10 characters
        let text = vec![term; 60]
            .iter()
            .enumerate()
            .map(|(i, t)| format!("{t}{i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let glossary = Glossary::parse(&text);
        let total: usize = glossary.terms().iter().map(|t| t.chars().count()).sum();
        assert!(total <= GLOSSARY_MAX_CHARS, "{total}");
        assert!(glossary.terms().len() >= 40, "{}", glossary.terms().len());
        assert!(glossary.terms().iter().all(|t| t.starts_with(term)));
    }

    #[test]
    fn whisper_prompt_lists_the_terms() {
        let glossary = Glossary::parse("Acme, 陳大文");
        assert_eq!(
            glossary.whisper_prompt().as_deref(),
            Some("Glossary: Acme, 陳大文.")
        );
    }
}
