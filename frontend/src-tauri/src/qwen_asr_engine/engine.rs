//! One piece of audio in, text out.
//!
//! The engine keeps one helper process alive between pieces, so the model is
//! loaded once per job. If the helper dies or cannot load the model while the
//! graphics card is in use, the piece is tried once more on the processor and
//! the engine stays there: a slow transcript is better than none.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Mutex;
use uuid::Uuid;

use super::link::{HelperLauncher, HelperLink, LinkError};
use super::protocol::{FailedStage, Request, Response, TranscribeRequest, TranscriptResponse};
use super::store::ModelFiles;

/// Sample rate of the audio the model takes.
const SAMPLE_RATE: usize = 16_000;

/// Tokens the model can hold: about 13 a second for the audio, the text it
/// writes, and the context prompt. Enough for [`MAX_PIECE_SECS`] of speech.
pub const CONTEXT_SIZE: u32 = 4096;

/// Longest piece of audio that fits in [`CONTEXT_SIZE`] with its text.
pub const MAX_PIECE_SECS: u64 = 120;

/// Time for starting the helper and loading the model.
const LOAD_ALLOWANCE: Duration = Duration::from_secs(300);

/// Time allowed per second of audio, for a slow processor.
const SECONDS_PER_AUDIO_SECOND: u64 = 10;

/// Prefix of the temporary audio files, so leftovers can be recognised.
const AUDIO_FILE_PREFIX: &str = "qwen-asr-";

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EngineError {
    #[error("{0}")]
    Helper(#[from] LinkError),
    #[error("the speech model could not be loaded: {0}")]
    Load(String),
    #[error("the speech model failed on this piece of audio: {0}")]
    Model(String),
    #[error("could not hand the audio to the speech helper: {0}")]
    Audio(String),
    #[error("the speech helper gave an answer that could not be read")]
    Protocol,
}

/// What to transcribe and how.
#[derive(Debug, Clone, Copy)]
pub struct PieceRequest<'a> {
    pub files: &'a ModelFiles,
    /// Mono, 16 kHz.
    pub samples: &'a [f32],
    /// English name of the language to write; detected when absent.
    pub language: Option<&'a str>,
    /// Instructions and glossary for the model; may be empty.
    pub context: &'a str,
}

/// The text of one piece and what the model reported with it.
#[derive(Debug, Clone, PartialEq)]
pub struct PieceText {
    pub text: String,
    /// The language the model wrote, as it names it.
    pub language: Option<String>,
    /// The answer was cut off at the length allowed for the audio.
    pub hit_token_limit: bool,
    /// The model started repeating itself and was stopped.
    pub stopped_repeating: bool,
    /// The piece ran on the processor.
    pub on_cpu: bool,
}

pub struct QwenAsrEngine {
    launcher: Arc<dyn HelperLauncher>,
    link: Mutex<Option<Box<dyn HelperLink>>>,
    /// Cleared for good after a failure that points at the graphics card.
    gpu_allowed: AtomicBool,
    scratch_dir: PathBuf,
}

impl QwenAsrEngine {
    /// `scratch_dir` receives the short-lived audio files for the helper.
    pub fn new(launcher: Arc<dyn HelperLauncher>, scratch_dir: PathBuf) -> Self {
        Self {
            launcher,
            link: Mutex::new(None),
            gpu_allowed: AtomicBool::new(true),
            scratch_dir,
        }
    }

    /// Transcribes one piece. Pieces are handled one at a time.
    pub async fn transcribe(&self, request: PieceRequest<'_>) -> Result<PieceText, EngineError> {
        let audio = AudioFile::write(&self.scratch_dir, request.samples)
            .await
            .map_err(|error| EngineError::Audio(error.to_string()))?;
        let timeout = piece_timeout(request.samples.len());

        let mut link = self.link.lock().await;
        let use_gpu = self.gpu_allowed.load(Ordering::SeqCst);
        let first = self
            .attempt(&mut link, &request, audio.path(), use_gpu, timeout)
            .await;
        match first {
            Err(error) if use_gpu && points_at_the_gpu(&error) => {
                log::warn!(
                    "Qwen3-ASR: {error}. Trying again on the processor; the graphics card is not used again until the app restarts."
                );
                self.gpu_allowed.store(false, Ordering::SeqCst);
                self.attempt(&mut link, &request, audio.path(), false, timeout)
                    .await
            }
            other => other,
        }
    }

    /// Stops the helper, which frees the model's memory.
    pub async fn unload(&self) {
        if let Some(mut link) = self.link.lock().await.take() {
            link.close().await;
            log::info!("Qwen3-ASR: speech helper stopped");
        }
    }

    async fn attempt(
        &self,
        link: &mut Option<Box<dyn HelperLink>>,
        request: &PieceRequest<'_>,
        audio: &Path,
        use_gpu: bool,
        timeout: Duration,
    ) -> Result<PieceText, EngineError> {
        if link.is_none() {
            *link = Some(self.launcher.launch().await?);
        }
        let running = link.as_mut().expect("just started");

        let line = Request::Transcribe(TranscribeRequest {
            model_path: path_text(&request.files.model),
            mmproj_path: path_text(&request.files.mmproj),
            audio_path: path_text(audio),
            language: request.language.map(str::to_string),
            context: request.context.to_string(),
            context_size: CONTEXT_SIZE,
            use_gpu,
        })
        .to_line();

        let answer = match running.exchange(&line, timeout).await {
            Ok(answer) => answer,
            Err(error) => {
                // Whatever is left of this helper cannot be trusted with the next piece.
                if let Some(mut broken) = link.take() {
                    broken.close().await;
                }
                return Err(error.into());
            }
        };

        match Response::from_line(&answer) {
            Ok(Response::Transcript(transcript)) => read_transcript(transcript, use_gpu),
            Ok(Response::Error { message }) => Err(EngineError::Model(message)),
            Ok(_) | Err(_) => {
                if let Some(mut confused) = link.take() {
                    confused.close().await;
                }
                Err(EngineError::Protocol)
            }
        }
    }
}

fn read_transcript(answer: TranscriptResponse, use_gpu: bool) -> Result<PieceText, EngineError> {
    match answer.error {
        Some(message) => Err(match answer.error_stage {
            Some(FailedStage::Load) => EngineError::Load(message),
            Some(FailedStage::Audio) => EngineError::Audio(message),
            Some(FailedStage::Transcribe) | None => EngineError::Model(message),
        }),
        None => Ok(PieceText {
            text: answer.text,
            language: answer.language,
            hit_token_limit: answer.hit_token_limit,
            stopped_repeating: answer.stopped_repeating,
            on_cpu: !use_gpu,
        }),
    }
}

/// Failures worth one more try without the graphics card: the helper died
/// (a driver crash looks like that) or the model did not load (too little
/// video memory looks like that).
fn points_at_the_gpu(error: &EngineError) -> bool {
    matches!(
        error,
        EngineError::Helper(LinkError::Closed) | EngineError::Load(_)
    )
}

fn piece_timeout(samples: usize) -> Duration {
    let audio_secs = (samples / SAMPLE_RATE) as u64 + 1;
    LOAD_ALLOWANCE + Duration::from_secs(audio_secs * SECONDS_PER_AUDIO_SECOND)
}

fn path_text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Removes audio files a crashed run left behind.
pub fn remove_leftover_audio(scratch_dir: &Path) {
    let Ok(entries) = std::fs::read_dir(scratch_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with(AUDIO_FILE_PREFIX) && name.ends_with(".f32") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// The audio of one piece on disk, removed again when the piece is done.
struct AudioFile {
    path: PathBuf,
}

impl AudioFile {
    async fn write(dir: &Path, samples: &[f32]) -> std::io::Result<Self> {
        tokio::fs::create_dir_all(dir).await?;
        let path = dir.join(format!("{AUDIO_FILE_PREFIX}{}.f32", Uuid::new_v4()));
        let file = Self { path };
        tokio::fs::write(&file.path, samples_to_bytes(samples)).await?;
        Ok(file)
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for AudioFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Raw little-endian f32, the format the helper reads.
fn samples_to_bytes(samples: &[f32]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(samples.len() * 4);
    for sample in samples {
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    bytes
}

#[cfg(test)]
pub(crate) mod test_support {
    //! A scripted helper for tests of the engine and of the code built on it.

    use std::collections::VecDeque;
    use std::sync::Mutex as StdMutex;

    use async_trait::async_trait;

    use super::*;

    /// What the fake helper does with one request.
    #[derive(Debug, Clone)]
    pub(crate) enum Step {
        Answer(String),
        Fail(LinkError),
    }

    impl Step {
        pub(crate) fn text(text: &str) -> Self {
            Step::Answer(format!(
                r#"{{"type":"transcript","text":{},"language":"English","error":null}}"#,
                serde_json::to_string(text).unwrap()
            ))
        }

        pub(crate) fn failure(stage: &str, message: &str) -> Self {
            Step::Answer(format!(
                r#"{{"type":"transcript","text":"","error":{},"error_stage":"{stage}"}}"#,
                serde_json::to_string(message).unwrap()
            ))
        }
    }

    /// Everything the fake helper saw, for assertions.
    #[derive(Default)]
    pub(crate) struct Seen {
        pub launches: usize,
        pub closes: usize,
        /// The parsed request lines, in order.
        pub requests: Vec<serde_json::Value>,
        /// Whether the audio file of each request existed, and its size.
        pub audio_bytes: Vec<Option<u64>>,
    }

    pub(crate) struct FakeLauncher {
        steps: StdMutex<VecDeque<Step>>,
        pub seen: Arc<StdMutex<Seen>>,
        pub fail_launch: bool,
    }

    impl FakeLauncher {
        pub(crate) fn new(steps: Vec<Step>) -> Arc<Self> {
            Arc::new(Self {
                steps: StdMutex::new(steps.into()),
                seen: Arc::default(),
                fail_launch: false,
            })
        }

        pub(crate) fn unlaunchable() -> Arc<Self> {
            Arc::new(Self {
                steps: StdMutex::default(),
                seen: Arc::default(),
                fail_launch: true,
            })
        }
    }

    struct FakeLink {
        launcher: Arc<FakeLauncher>,
    }

    #[async_trait]
    impl HelperLauncher for Arc<FakeLauncher> {
        async fn launch(&self) -> Result<Box<dyn HelperLink>, LinkError> {
            if self.fail_launch {
                return Err(LinkError::Launch("not found".into()));
            }
            self.seen.lock().unwrap().launches += 1;
            Ok(Box::new(FakeLink {
                launcher: Arc::clone(self),
            }))
        }
    }

    #[async_trait]
    impl HelperLink for FakeLink {
        async fn exchange(&mut self, line: &str, _timeout: Duration) -> Result<String, LinkError> {
            let request: serde_json::Value = serde_json::from_str(line).unwrap();
            let audio_bytes = request["audio_path"]
                .as_str()
                .and_then(|path| std::fs::metadata(path).ok())
                .map(|meta| meta.len());
            {
                let mut seen = self.launcher.seen.lock().unwrap();
                seen.requests.push(request);
                seen.audio_bytes.push(audio_bytes);
            }
            let step = self.launcher.steps.lock().unwrap().pop_front();
            match step.expect("the test scripted too few steps") {
                Step::Answer(answer) => Ok(answer),
                Step::Fail(error) => Err(error),
            }
        }

        async fn close(&mut self) {
            self.launcher.seen.lock().unwrap().closes += 1;
        }
    }

    pub(crate) fn engine_with(launcher: &Arc<FakeLauncher>, scratch: &Path) -> QwenAsrEngine {
        QwenAsrEngine::new(Arc::new(Arc::clone(launcher)), scratch.to_path_buf())
    }

    pub(crate) fn files() -> ModelFiles {
        ModelFiles {
            model: PathBuf::from("/models/m.gguf"),
            mmproj: PathBuf::from("/models/mm.gguf"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::{engine_with, files, FakeLauncher, Step};
    use super::*;

    fn request<'a>(files: &'a ModelFiles, samples: &'a [f32]) -> PieceRequest<'a> {
        PieceRequest {
            files,
            samples,
            language: Some("Chinese"),
            context: "Names: Acme",
        }
    }

    #[tokio::test]
    async fn sends_the_piece_and_returns_the_text() {
        let scratch = tempfile::tempdir().unwrap();
        let launcher = FakeLauncher::new(vec![Step::text("你好 world")]);
        let engine = engine_with(&launcher, scratch.path());
        let files = files();
        let samples = vec![0.25f32; 1600];

        let piece = engine.transcribe(request(&files, &samples)).await.unwrap();
        assert_eq!(piece.text, "你好 world");
        assert_eq!(piece.language.as_deref(), Some("English"));
        assert!(!piece.on_cpu);

        let seen = launcher.seen.lock().unwrap();
        assert_eq!(seen.launches, 1);
        let sent = &seen.requests[0];
        assert_eq!(sent["type"], "transcribe");
        assert_eq!(sent["model_path"], "/models/m.gguf");
        assert_eq!(sent["mmproj_path"], "/models/mm.gguf");
        assert_eq!(sent["language"], "Chinese");
        assert_eq!(sent["context"], "Names: Acme");
        assert_eq!(sent["context_size"], CONTEXT_SIZE);
        assert_eq!(sent["use_gpu"], true);
        assert_eq!(
            seen.audio_bytes[0],
            Some(6400),
            "four bytes a sample, there while the helper works"
        );
        drop(seen);

        assert_eq!(
            std::fs::read_dir(scratch.path()).unwrap().count(),
            0,
            "the audio file is removed afterwards"
        );
    }

    #[tokio::test]
    async fn the_helper_is_started_once_for_many_pieces_and_stopped_on_unload() {
        let scratch = tempfile::tempdir().unwrap();
        let launcher = FakeLauncher::new(vec![Step::text("one"), Step::text("two")]);
        let engine = engine_with(&launcher, scratch.path());
        let files = files();
        let samples = vec![0.0f32; 16];

        assert_eq!(
            engine
                .transcribe(request(&files, &samples))
                .await
                .unwrap()
                .text,
            "one"
        );
        assert_eq!(
            engine
                .transcribe(request(&files, &samples))
                .await
                .unwrap()
                .text,
            "two"
        );
        assert_eq!(launcher.seen.lock().unwrap().launches, 1);

        engine.unload().await;
        engine.unload().await;
        assert_eq!(launcher.seen.lock().unwrap().closes, 1);
    }

    #[tokio::test]
    async fn a_crash_on_the_gpu_is_retried_on_the_processor_and_stays_there() {
        let scratch = tempfile::tempdir().unwrap();
        let launcher = FakeLauncher::new(vec![
            Step::Fail(LinkError::Closed),
            Step::text("slow but there"),
            Step::text("next"),
        ]);
        let engine = engine_with(&launcher, scratch.path());
        let files = files();
        let samples = vec![0.0f32; 16];

        let piece = engine.transcribe(request(&files, &samples)).await.unwrap();
        assert_eq!(piece.text, "slow but there");
        assert!(piece.on_cpu);
        let piece = engine.transcribe(request(&files, &samples)).await.unwrap();
        assert!(piece.on_cpu, "the graphics card is not tried again");

        let seen = launcher.seen.lock().unwrap();
        assert_eq!(seen.launches, 2, "the crashed helper is replaced");
        let gpu_flags: Vec<_> = seen
            .requests
            .iter()
            .map(|r| r["use_gpu"].as_bool().unwrap())
            .collect();
        assert_eq!(gpu_flags, [true, false, false]);
    }

    #[tokio::test]
    async fn a_model_that_does_not_load_on_the_gpu_is_retried_on_the_processor() {
        let scratch = tempfile::tempdir().unwrap();
        let launcher = FakeLauncher::new(vec![
            Step::failure("load", "unable to load the speech model"),
            Step::text("ok"),
        ]);
        let engine = engine_with(&launcher, scratch.path());
        let files = files();
        let samples = vec![0.0f32; 16];

        let piece = engine.transcribe(request(&files, &samples)).await.unwrap();
        assert_eq!(piece.text, "ok");
        assert!(piece.on_cpu);
        assert_eq!(
            launcher.seen.lock().unwrap().launches,
            1,
            "the helper itself was fine"
        );
    }

    #[tokio::test]
    async fn a_failure_on_the_processor_too_is_reported() {
        let scratch = tempfile::tempdir().unwrap();
        let launcher = FakeLauncher::new(vec![
            Step::failure("load", "model file not found: m.gguf"),
            Step::failure("load", "model file not found: m.gguf"),
        ]);
        let engine = engine_with(&launcher, scratch.path());
        let files = files();
        let samples = vec![0.0f32; 16];

        let error = engine
            .transcribe(request(&files, &samples))
            .await
            .unwrap_err();
        assert_eq!(
            error,
            EngineError::Load("model file not found: m.gguf".into())
        );
        assert_eq!(launcher.seen.lock().unwrap().requests.len(), 2);
    }

    #[tokio::test]
    async fn a_failure_of_the_model_on_one_piece_is_not_retried() {
        let scratch = tempfile::tempdir().unwrap();
        let launcher = FakeLauncher::new(vec![
            Step::failure("transcribe", "200 s of audio needs 5000 tokens"),
            Step::text("next piece"),
        ]);
        let engine = engine_with(&launcher, scratch.path());
        let files = files();
        let samples = vec![0.0f32; 16];

        let error = engine
            .transcribe(request(&files, &samples))
            .await
            .unwrap_err();
        assert_eq!(
            error,
            EngineError::Model("200 s of audio needs 5000 tokens".into())
        );
        let piece = engine.transcribe(request(&files, &samples)).await.unwrap();
        assert!(!piece.on_cpu, "the graphics card stays in use");
        assert_eq!(launcher.seen.lock().unwrap().launches, 1);
    }

    #[tokio::test]
    async fn a_timeout_stops_the_helper_and_is_reported() {
        let scratch = tempfile::tempdir().unwrap();
        let launcher = FakeLauncher::new(vec![
            Step::Fail(LinkError::Timeout(310)),
            Step::text("after"),
        ]);
        let engine = engine_with(&launcher, scratch.path());
        let files = files();
        let samples = vec![0.0f32; 16];

        let error = engine
            .transcribe(request(&files, &samples))
            .await
            .unwrap_err();
        assert_eq!(error, EngineError::Helper(LinkError::Timeout(310)));
        assert_eq!(launcher.seen.lock().unwrap().closes, 1);
        // The next piece gets a fresh helper.
        assert_eq!(
            engine
                .transcribe(request(&files, &samples))
                .await
                .unwrap()
                .text,
            "after"
        );
        assert_eq!(launcher.seen.lock().unwrap().launches, 2);
    }

    #[tokio::test]
    async fn an_unreadable_answer_is_a_protocol_error() {
        let scratch = tempfile::tempdir().unwrap();
        let launcher = FakeLauncher::new(vec![Step::Answer("{\"type\":\"pong\"}".into())]);
        let engine = engine_with(&launcher, scratch.path());
        let files = files();
        let samples = vec![0.0f32; 16];

        let error = engine
            .transcribe(request(&files, &samples))
            .await
            .unwrap_err();
        assert_eq!(error, EngineError::Protocol);
        assert_eq!(launcher.seen.lock().unwrap().closes, 1);
    }

    #[tokio::test]
    async fn a_helper_that_cannot_be_started_is_reported() {
        let scratch = tempfile::tempdir().unwrap();
        let launcher = FakeLauncher::unlaunchable();
        let engine = engine_with(&launcher, scratch.path());
        let files = files();
        let samples = vec![0.0f32; 16];

        let error = engine
            .transcribe(request(&files, &samples))
            .await
            .unwrap_err();
        assert_eq!(
            error,
            EngineError::Helper(LinkError::Launch("not found".into()))
        );
    }

    #[test]
    fn timeout_grows_with_the_audio() {
        assert_eq!(piece_timeout(0), Duration::from_secs(310));
        assert_eq!(
            piece_timeout(60 * SAMPLE_RATE),
            Duration::from_secs(300 + 610)
        );
    }

    #[test]
    fn samples_are_written_as_little_endian_f32() {
        assert_eq!(
            samples_to_bytes(&[1.0, -0.5]),
            [0x00, 0x00, 0x80, 0x3f, 0x00, 0x00, 0x00, 0xbf]
        );
    }

    #[test]
    fn leftover_audio_is_removed_and_other_files_are_kept() {
        let scratch = tempfile::tempdir().unwrap();
        std::fs::write(scratch.path().join("qwen-asr-abc.f32"), b"x").unwrap();
        std::fs::write(scratch.path().join("other.f32"), b"x").unwrap();
        std::fs::write(scratch.path().join("qwen-asr-notes.txt"), b"x").unwrap();
        remove_leftover_audio(scratch.path());
        let mut left: Vec<_> = std::fs::read_dir(scratch.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left, ["other.f32", "qwen-asr-notes.txt"]);
        remove_leftover_audio(&scratch.path().join("missing"));
    }
}

/// The engine against the real helper binary, without a model: the request
/// must be understood and the "model not found" answer must come back as a
/// load failure. Needs a built helper:
/// `cargo build -p llama-helper`, then
/// `MEETILY_LLAMA_HELPER=<repo>/target/debug/llama-helper cargo test -p meetily --lib real_helper -- --ignored`
#[cfg(test)]
mod real_helper_tests {
    use super::*;
    use crate::qwen_asr_engine::link::ProcessLauncher;

    #[tokio::test]
    #[ignore]
    async fn real_helper_reports_missing_model_files_as_a_load_failure() {
        let helper = std::env::var("MEETILY_LLAMA_HELPER")
            .expect("set MEETILY_LLAMA_HELPER to the built helper");
        let scratch = tempfile::tempdir().unwrap();
        let engine = QwenAsrEngine::new(
            Arc::new(ProcessLauncher::new(PathBuf::from(helper))),
            scratch.path().to_path_buf(),
        );
        let files = ModelFiles {
            model: scratch.path().join("no-model.gguf"),
            mmproj: scratch.path().join("no-mmproj.gguf"),
        };
        let samples = vec![0.0f32; SAMPLE_RATE];

        let error = engine
            .transcribe(PieceRequest {
                files: &files,
                samples: &samples,
                language: Some("Chinese"),
                context: "Names: 陳大文",
            })
            .await
            .unwrap_err();
        match error {
            EngineError::Load(message) => {
                assert!(message.contains("model file not found"), "{message}")
            }
            other => panic!("expected a load failure, got {other:?}"),
        }
        engine.unload().await;
        assert_eq!(std::fs::read_dir(scratch.path()).unwrap().count(), 0);
    }

    /// The engine and the real helper with the real model on real speech,
    /// on whatever chip the helper picks (MEETILY_ASR_DEVICE applies).
    /// Needs `MEETILY_LLAMA_HELPER`, `MEETILY_QWEN_TEST_MODELS` (folder with
    /// both .gguf files of the catalog), `MEETILY_QWEN_TEST_AUDIO` (16 kHz
    /// mono f32le) and `MEETILY_QWEN_TEST_EXPECT` (comma-separated words).
    #[tokio::test]
    #[ignore]
    async fn real_helper_transcribes_speech_with_the_real_model() {
        let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"));
        let scratch = tempfile::tempdir().unwrap();
        let engine = QwenAsrEngine::new(
            Arc::new(ProcessLauncher::new(PathBuf::from(var("MEETILY_LLAMA_HELPER")))),
            scratch.path().to_path_buf(),
        );
        let dir = PathBuf::from(var("MEETILY_QWEN_TEST_MODELS"));
        let spec = crate::qwen_asr_engine::catalog::find(crate::qwen_asr_engine::catalog::DEFAULT_MODEL).unwrap();
        let files = ModelFiles {
            model: dir.join(spec.model.filename),
            mmproj: dir.join(spec.mmproj.filename),
        };
        let bytes = std::fs::read(var("MEETILY_QWEN_TEST_AUDIO")).unwrap();
        let samples: Vec<f32> = bytes
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect();
        for round in 1..=2 {
            let started = std::time::Instant::now();
            let piece = engine
                .transcribe(PieceRequest {
                    files: &files,
                    samples: &samples,
                    language: Some("English"),
                    context: "",
                })
                .await
                .unwrap();
            println!(
                "round {round}: {:.1} s of audio in {:.1} s (on_cpu: {}): {}",
                samples.len() as f64 / SAMPLE_RATE as f64,
                started.elapsed().as_secs_f64(),
                piece.on_cpu,
                piece.text
            );
            let lower = piece.text.to_lowercase();
            for word in var("MEETILY_QWEN_TEST_EXPECT").split(',') {
                assert!(lower.contains(&word.trim().to_lowercase()), "missing {word:?} in {:?}", piece.text);
            }
        }
        engine.unload().await;
    }
}
