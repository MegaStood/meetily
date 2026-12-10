//! What file import and re-transcription call: open the engine for a job,
//! then hand it one piece of audio after the other.

use std::sync::Arc;

use anyhow::{anyhow, Result};

use crate::audio::glossary::Glossary;

use super::catalog;
use super::commands;
use super::context::context_prompt;
use super::engine::{PieceRequest, QwenAsrEngine};
use super::language::{choose, LanguageChoice};
use super::store::{self, ModelFiles};

/// The settings of one job, fixed for all its pieces.
pub(crate) struct QwenBatch {
    engine: Arc<QwenAsrEngine>,
    files: ModelFiles,
    language: Option<&'static str>,
    context: String,
}

impl QwenBatch {
    /// Prepares a job with the app's engine. Fails with a message for the
    /// person when the model is unknown or not downloaded yet.
    pub(crate) fn open(
        model: Option<&str>,
        language: Option<&str>,
        glossary: &Glossary,
    ) -> Result<Self> {
        let spec = catalog::find_or_default(model)
            .ok_or_else(|| anyhow!("Unknown Qwen3-ASR model: {}", model.unwrap_or_default()))?;
        let shared = commands::shared().map_err(|message| anyhow!(message))?;
        let files = store::installed_files(&shared.models_dir, spec).ok_or_else(|| {
            anyhow!(
                "The Qwen3-ASR model is not downloaded yet. Download it first, then try again."
            )
        })?;
        Ok(Self::with_engine(
            Arc::clone(&shared.engine),
            files,
            language,
            glossary,
        ))
    }

    pub(crate) fn with_engine(
        engine: Arc<QwenAsrEngine>,
        files: ModelFiles,
        language: Option<&str>,
        glossary: &Glossary,
    ) -> Self {
        let choice = choose(language);
        if choice == LanguageChoice::Unsupported {
            log::warn!(
                "Qwen3-ASR does not know the language {:?}; it will detect the language itself",
                language.unwrap_or_default()
            );
        }
        let language = choice.forced();
        let context = context_prompt(language, glossary);
        log::info!(
            "Qwen3-ASR job: language {}, {} glossary terms, context of {} characters",
            language.unwrap_or("detected"),
            glossary.terms().len(),
            context.chars().count()
        );
        Self {
            engine,
            files,
            language,
            context,
        }
    }

    /// The text of one piece (mono, 16 kHz).
    pub(crate) async fn transcribe(&self, samples: &[f32]) -> Result<String> {
        let piece = self
            .engine
            .transcribe(PieceRequest {
                files: &self.files,
                samples,
                language: self.language,
                context: &self.context,
            })
            .await?;
        if piece.hit_token_limit {
            log::warn!(
                "Qwen3-ASR: the text of a piece reached the allowed length and may be cut short"
            );
        }
        if piece.stopped_repeating {
            log::warn!(
                "Qwen3-ASR: the model repeated itself on a piece; the repetition was removed"
            );
        }
        Ok(piece.text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::qwen_asr_engine::context::KEEP_SPOKEN_LANGUAGES;
    use crate::qwen_asr_engine::engine::test_support::{engine_with, files, FakeLauncher, Step};

    #[tokio::test]
    async fn chinese_with_a_glossary_sends_the_instruction_and_the_terms() {
        let scratch = tempfile::tempdir().unwrap();
        let launcher = FakeLauncher::new(vec![Step::text("第一段"), Step::text("第二段")]);
        let engine = Arc::new(engine_with(&launcher, scratch.path()));
        let batch = QwenBatch::with_engine(
            engine,
            files(),
            Some("zh"),
            &Glossary::parse("Acme\n陳大文"),
        );

        assert_eq!(batch.transcribe(&[0.0; 32]).await.unwrap(), "第一段");
        assert_eq!(batch.transcribe(&[0.0; 32]).await.unwrap(), "第二段");

        let seen = launcher.seen.lock().unwrap();
        for request in &seen.requests {
            assert_eq!(request["language"], "Chinese");
            assert_eq!(
                request["context"],
                format!(
                    "{KEEP_SPOKEN_LANGUAGES} Names and terms that may be spoken: Acme, 陳大文."
                )
            );
        }
    }

    #[tokio::test]
    async fn automatic_language_without_glossary_sends_neither() {
        let scratch = tempfile::tempdir().unwrap();
        let launcher = FakeLauncher::new(vec![Step::text("hello"), Step::text("again")]);
        let engine = Arc::new(engine_with(&launcher, scratch.path()));

        let batch =
            QwenBatch::with_engine(Arc::clone(&engine), files(), None, &Glossary::default());
        batch.transcribe(&[0.0; 32]).await.unwrap();
        // A language Whisper offers and this model does not know.
        let batch = QwenBatch::with_engine(engine, files(), Some("he"), &Glossary::default());
        batch.transcribe(&[0.0; 32]).await.unwrap();

        let seen = launcher.seen.lock().unwrap();
        for request in &seen.requests {
            assert!(request.get("language").is_none(), "{request}");
            assert!(request.get("context").is_none(), "{request}");
        }
    }

    #[tokio::test]
    async fn a_failure_of_the_engine_becomes_the_error_of_the_piece() {
        let scratch = tempfile::tempdir().unwrap();
        let launcher = FakeLauncher::new(vec![Step::failure("transcribe", "out of memory")]);
        let engine = Arc::new(engine_with(&launcher, scratch.path()));
        let batch = QwenBatch::with_engine(engine, files(), Some("en"), &Glossary::default());
        let error = batch.transcribe(&[0.0; 32]).await.unwrap_err();
        assert!(error.to_string().contains("out of memory"), "{error}");
    }

    #[test]
    fn an_unknown_model_is_refused_before_anything_else() {
        let error = QwenBatch::open(Some("no-such-model"), None, &Glossary::default())
            .err()
            .expect("unknown model");
        assert!(error.to_string().contains("no-such-model"), "{error}");
    }
}
