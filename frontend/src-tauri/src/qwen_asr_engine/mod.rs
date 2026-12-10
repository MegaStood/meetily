//! Qwen3-ASR speech recognition for file import and re-transcription.
//!
//! The model runs in the `llama-helper` sidecar, not in this process: the app
//! already links whisper.cpp, and llama.cpp carries its own copy of the same
//! tensor library. A separate process also means that a crash inside the
//! model cannot take the app down.
//!
//! # Module structure
//!
//! - `catalog`: the models that can be downloaded, with exact sizes and hashes
//! - `store`: where a model lives on disk and whether it is complete
//! - `download`: resumable, verified download of one file
//! - `language`: language codes of the app to the names the model expects
//! - `context`: the instructions and glossary handed to the model
//! - `protocol`: the JSON lines exchanged with the helper
//! - `link`: starting the helper process and talking to it
//! - `engine`: one piece of audio in, text out (with a retry without the GPU)
//! - `batch`: what file import and re-transcription call
//! - `commands`: Tauri commands for listing, downloading and deleting models
//!
//! Live recording does not use this engine.

pub mod batch;
pub mod catalog;
pub mod commands;
pub mod context;
pub mod download;
pub mod engine;
pub mod language;
pub mod link;
pub mod protocol;
pub mod store;

/// The `provider` value the frontend sends for this engine.
pub const PROVIDER: &str = "qwen-asr";
