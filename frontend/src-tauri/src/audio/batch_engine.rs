//! Which speech engine a batch job (file import or re-transcription) uses.

use memo_core::chunking::Ms;

use crate::qwen_asr_engine;

/// Whisper reads audio in windows of this length. The engine runs without
/// timestamps, so a longer piece would be cut again at exactly this point,
/// wherever that falls in a sentence.
const WHISPER_WINDOW_MS: Ms = 30_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BatchEngine {
    Whisper,
    Parakeet,
    QwenAsr,
}

impl BatchEngine {
    /// Reads the `provider` argument of the import and re-transcription
    /// commands. Anything unknown, and nothing at all, means Whisper, as it
    /// always has.
    pub(crate) fn from_provider(provider: Option<&str>) -> Self {
        match provider {
            Some("parakeet") => BatchEngine::Parakeet,
            Some(qwen_asr_engine::PROVIDER) => BatchEngine::QwenAsr,
            _ => BatchEngine::Whisper,
        }
    }

    /// The longest piece the engine handles well in one pass, if it has a limit.
    pub(crate) fn max_piece_ms(self) -> Option<Ms> {
        match self {
            BatchEngine::Whisper => Some(WHISPER_WINDOW_MS),
            BatchEngine::Parakeet => None,
            BatchEngine::QwenAsr => Some(qwen_asr_engine::engine::MAX_PIECE_SECS * 1000),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_names_select_the_engine() {
        assert_eq!(
            BatchEngine::from_provider(Some("parakeet")),
            BatchEngine::Parakeet
        );
        assert_eq!(
            BatchEngine::from_provider(Some("qwen-asr")),
            BatchEngine::QwenAsr
        );
        assert_eq!(
            BatchEngine::from_provider(Some("whisper")),
            BatchEngine::Whisper
        );
        assert_eq!(
            BatchEngine::from_provider(Some("localWhisper")),
            BatchEngine::Whisper
        );
        assert_eq!(BatchEngine::from_provider(None), BatchEngine::Whisper);
    }

    #[test]
    fn piece_limits_follow_the_engines() {
        assert_eq!(BatchEngine::Whisper.max_piece_ms(), Some(30_000));
        assert_eq!(BatchEngine::Parakeet.max_piece_ms(), None);
        assert_eq!(BatchEngine::QwenAsr.max_piece_ms(), Some(120_000));
    }
}
