//! The JSON lines exchanged with `llama-helper` for speech recognition.
//!
//! One request per line on the helper's standard input, one answer per line
//! on its standard output. This mirrors the `transcribe` request and the
//! `transcript` answer in `llama-helper/src/main.rs`.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Request {
    Transcribe(TranscribeRequest),
    Shutdown,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TranscribeRequest {
    pub model_path: String,
    pub mmproj_path: String,
    /// A file of raw little-endian f32 samples, mono, 16 kHz.
    pub audio_path: String,
    /// English name of the language to write; detected when absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// Instructions and glossary for the model.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub context: String,
    pub context_size: u32,
    pub use_gpu: bool,
}

impl Request {
    /// The request as one line, without the line break.
    pub fn to_line(&self) -> String {
        serde_json::to_string(self).expect("requests hold only strings, numbers and flags")
    }
}

/// The step of a transcription the helper reports a failure for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailedStage {
    Load,
    Audio,
    Transcribe,
}

/// An answer of the helper. Fields this app does not use are ignored.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Response {
    Transcript(TranscriptResponse),
    Goodbye,
    Pong,
    /// The helper could not read the request.
    Error {
        message: String,
    },
    /// Answer to a text generation request; never expected here.
    Response {},
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct TranscriptResponse {
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub error_stage: Option<FailedStage>,
    #[serde(default)]
    pub audio_secs: f32,
    #[serde(default)]
    pub total_ms: u64,
    #[serde(default)]
    pub hit_token_limit: bool,
    #[serde(default)]
    pub stopped_repeating: bool,
}

impl Response {
    pub fn from_line(line: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(line.trim())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> TranscribeRequest {
        TranscribeRequest {
            model_path: "C:\\models\\m.gguf".into(),
            mmproj_path: "C:\\models\\mm.gguf".into(),
            audio_path: "C:\\tmp\\a.f32".into(),
            language: Some("Chinese".into()),
            context: "Names: 陳大文".into(),
            context_size: 4096,
            use_gpu: true,
        }
    }

    #[test]
    fn transcribe_request_is_one_line_the_helper_understands() {
        let line = Request::Transcribe(request()).to_line();
        assert!(!line.contains('\n'));
        let json: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(json["type"], "transcribe");
        assert_eq!(json["model_path"], "C:\\models\\m.gguf");
        assert_eq!(json["mmproj_path"], "C:\\models\\mm.gguf");
        assert_eq!(json["audio_path"], "C:\\tmp\\a.f32");
        assert_eq!(json["language"], "Chinese");
        assert_eq!(json["context"], "Names: 陳大文");
        assert_eq!(json["context_size"], 4096);
        assert_eq!(json["use_gpu"], true);
    }

    #[test]
    fn absent_language_and_context_are_left_out() {
        let mut request = request();
        request.language = None;
        request.context.clear();
        let json: serde_json::Value =
            serde_json::from_str(&Request::Transcribe(request).to_line()).unwrap();
        assert!(json.get("language").is_none());
        assert!(json.get("context").is_none());
        assert_eq!(Request::Shutdown.to_line(), r#"{"type":"shutdown"}"#);
    }

    #[test]
    fn reads_a_transcript_answer_of_the_helper() {
        // Copied from the helper's output format, with fields this app ignores.
        let line = r#"{"type":"transcript","text":"你好 world","language":"Chinese","error":null,"error_stage":null,"audio_secs":2.5,"prompt_tokens":60,"generated_tokens":5,"total_ms":1234,"hit_token_limit":false,"stopped_repeating":true}"#;
        let Response::Transcript(answer) = Response::from_line(line).unwrap() else {
            panic!("expected a transcript");
        };
        assert_eq!(answer.text, "你好 world");
        assert_eq!(answer.language.as_deref(), Some("Chinese"));
        assert_eq!(answer.error, None);
        assert_eq!(answer.total_ms, 1234);
        assert!(answer.stopped_repeating);
    }

    #[test]
    fn reads_a_failure_with_its_stage() {
        let line = r#"{"type":"transcript","text":"","language":null,"error":"model file not found: m.gguf","error_stage":"load","audio_secs":0.0,"prompt_tokens":0,"generated_tokens":0,"total_ms":0,"hit_token_limit":false,"stopped_repeating":false}"#;
        let Response::Transcript(answer) = Response::from_line(line).unwrap() else {
            panic!("expected a transcript");
        };
        assert_eq!(
            answer.error.as_deref(),
            Some("model file not found: m.gguf")
        );
        assert_eq!(answer.error_stage, Some(FailedStage::Load));
    }

    #[test]
    fn reads_the_other_answers() {
        assert_eq!(
            Response::from_line(r#"{"type":"goodbye"}"#).unwrap(),
            Response::Goodbye
        );
        assert_eq!(
            Response::from_line(" {\"type\":\"pong\"}\r\n").unwrap(),
            Response::Pong
        );
        assert_eq!(
            Response::from_line(r#"{"type":"error","message":"Invalid request"}"#).unwrap(),
            Response::Error {
                message: "Invalid request".into()
            }
        );
        assert_eq!(
            Response::from_line(r#"{"type":"response","text":"x","error":null}"#).unwrap(),
            Response::Response {}
        );
        assert!(Response::from_line("not json").is_err());
    }
}
