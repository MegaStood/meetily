//! Speech recognition with Qwen3-ASR, next to the text generation the helper
//! already offers. The app sends one piece of audio per request.
//!
//! - `prompt`: the text around the audio and reading the model's answer (pure)
//! - `repetition`: noticing when the model repeats itself endlessly (pure)
//! - `audio`: reading the samples the app wrote to a file
//! - `engine`: the model itself, through llama.cpp's multimodal API
//! - `log`: keeps the prompt (and so the glossary) out of the diagnostic output

pub mod audio;
pub mod engine;
pub mod log;
pub mod prompt;
pub mod repetition;
