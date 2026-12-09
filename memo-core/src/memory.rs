//! Rough memory needs of a speech model for a given chunk length.
//!
//! The figures are calculated from the model's published architecture. They
//! are meant to guide the choice of time span and to size the model's context
//! window, and they are not measurements: real use depends on the runtime,
//! the quantisation and the GPU driver.
//!
//! Three parts add up:
//!
//! - a fixed part for the weights and the runtime, the same for every span;
//! - the decoder's key/value cache, which grows linearly with the context;
//! - the encoder's attention scores, which grow with the square of the span.

use crate::chunking::Ms;

/// The architecture facts the estimate needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelProfile {
    pub name: &'static str,
    /// Weights plus runtime overhead.
    pub fixed_bytes: u64,
    pub decoder_layers: u64,
    /// Key/value heads per decoder layer (fewer than attention heads when the
    /// model uses grouped-query attention).
    pub decoder_kv_heads: u64,
    pub decoder_head_dim: u64,
    /// Bytes per cached value: 2 for the 16-bit floats llama.cpp defaults to.
    pub kv_value_bytes: u64,
    /// Tokens the encoder emits per second of audio.
    pub audio_tokens_per_sec: u64,
    /// Budget for transcript tokens per second of audio.
    pub text_tokens_per_sec: u64,
    /// Budget for the instructions and background words around the audio.
    pub prompt_tokens: u64,
    pub encoder_heads: u64,
    /// Bytes per attention score in the encoder.
    pub encoder_score_bytes: u64,
    /// Score-sized buffers the runtime holds at once (scores and their
    /// softmax).
    pub encoder_live_buffers: u64,
}

impl ModelProfile {
    /// Qwen3-ASR-1.7B as packaged by CapsWriter-Offline: 4-bit decoder on
    /// llama.cpp, 4-bit encoder on ONNX Runtime.
    ///
    /// Layer and head counts come from the model's `config.json`. The token
    /// rates are CapsWriter's: 13 audio tokens per second, and 20 tokens per
    /// second for audio and text together. The fixed part is an estimate that
    /// agrees with CapsWriter's documented 1 to 2 GB of video memory.
    pub const QWEN3_ASR_1_7B: Self = Self {
        name: "Qwen3-ASR-1.7B (q4_k)",
        fixed_bytes: 1_900_000_000,
        decoder_layers: 28,
        decoder_kv_heads: 8,
        decoder_head_dim: 128,
        kv_value_bytes: 2,
        audio_tokens_per_sec: 13,
        text_tokens_per_sec: 7,
        prompt_tokens: 200,
        encoder_heads: 16,
        encoder_score_bytes: 4,
        encoder_live_buffers: 2,
    };

    /// Context window, in tokens, needed to transcribe one chunk of
    /// `chunk_ms` while `memory_chunks` earlier chunks (audio and text) are
    /// kept in front of it as context.
    pub fn context_tokens(&self, chunk_ms: Ms, memory_chunks: u32) -> u64 {
        let tokens_per_sec = self.audio_tokens_per_sec + self.text_tokens_per_sec;
        let per_chunk = (tokens_per_sec * chunk_ms).div_ceil(1000);
        self.prompt_tokens + per_chunk * (1 + u64::from(memory_chunks))
    }

    fn kv_bytes_per_token(&self) -> u64 {
        // A key and a value per layer, each kv_heads x head_dim wide.
        self.decoder_layers
            * 2
            * self.decoder_kv_heads
            * self.decoder_head_dim
            * self.kv_value_bytes
    }
}

/// Memory needed for one chunk length, split into its parts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryEstimate {
    pub context_tokens: u64,
    pub fixed_bytes: u64,
    pub decoder_cache_bytes: u64,
    pub encoder_peak_bytes: u64,
}

impl MemoryEstimate {
    pub fn total_bytes(&self) -> u64 {
        self.fixed_bytes + self.decoder_cache_bytes + self.encoder_peak_bytes
    }
}

/// Estimates memory for chunks of `chunk_ms` with `memory_chunks` earlier
/// chunks kept as context.
pub fn estimate(profile: &ModelProfile, chunk_ms: Ms, memory_chunks: u32) -> MemoryEstimate {
    let context_tokens = profile.context_tokens(chunk_ms, memory_chunks);

    // Only the current chunk is encoded; remembered chunks reuse the
    // embeddings they already have. Worst case: every audio token attends to
    // every other one.
    let audio_tokens = (profile.audio_tokens_per_sec * chunk_ms).div_ceil(1000);
    let encoder_peak_bytes = profile.encoder_live_buffers
        * profile.encoder_heads
        * audio_tokens
        * audio_tokens
        * profile.encoder_score_bytes;

    MemoryEstimate {
        context_tokens,
        fixed_bytes: profile.fixed_bytes,
        decoder_cache_bytes: context_tokens * profile.kv_bytes_per_token(),
        encoder_peak_bytes,
    }
}

/// Bytes as decimal gigabytes, for display.
pub fn bytes_to_gb(bytes: u64) -> f64 {
    bytes as f64 / 1e9
}

#[cfg(test)]
mod tests {
    use super::*;

    const QWEN: ModelProfile = ModelProfile::QWEN3_ASR_1_7B;

    #[test]
    fn one_cached_token_costs_about_115_kilobytes() {
        assert_eq!(QWEN.kv_bytes_per_token(), 114_688);
    }

    #[test]
    fn a_60_second_chunk_with_one_remembered_chunk() {
        let estimate = estimate(&QWEN, 60_000, 1);
        assert_eq!(estimate.context_tokens, 2_600);
        assert_eq!(estimate.decoder_cache_bytes, 298_188_800);
        assert_eq!(estimate.encoder_peak_bytes, 77_875_200);
        assert_eq!(estimate.total_bytes(), 2_276_064_000);
    }

    #[test]
    fn totals_match_the_published_table() {
        // (span in seconds, expected total in GB to one decimal)
        for (span_secs, expected_gb) in [(30, 2.1), (60, 2.3), (120, 2.8), (300, 5.2)] {
            let total = estimate(&QWEN, span_secs * 1000, 1).total_bytes();
            let rounded = (bytes_to_gb(total) * 10.0).round() / 10.0;
            assert_eq!(rounded, expected_gb, "{span_secs} s span");
        }
    }

    #[test]
    fn dropping_the_remembered_chunk_roughly_halves_the_decoder_cache() {
        let with_memory = estimate(&QWEN, 60_000, 1);
        let without = estimate(&QWEN, 60_000, 0);
        assert_eq!(without.context_tokens, 1_400);
        assert!(without.decoder_cache_bytes * 2 > with_memory.decoder_cache_bytes);
        assert!(without.decoder_cache_bytes < with_memory.decoder_cache_bytes * 6 / 10);
        // The encoder only ever sees the current chunk.
        assert_eq!(without.encoder_peak_bytes, with_memory.encoder_peak_bytes);
    }

    #[test]
    fn the_decoder_grows_linearly_and_the_encoder_quadratically() {
        let short = estimate(&QWEN, 60_000, 0);
        let long = estimate(&QWEN, 120_000, 0);
        let prompt_bytes = QWEN.prompt_tokens * QWEN.kv_bytes_per_token();
        assert_eq!(
            long.decoder_cache_bytes - prompt_bytes,
            2 * (short.decoder_cache_bytes - prompt_bytes)
        );
        assert_eq!(long.encoder_peak_bytes, 4 * short.encoder_peak_bytes);
    }

    #[test]
    fn partial_seconds_round_the_token_count_up() {
        assert_eq!(QWEN.context_tokens(1_001, 0), 200 + 21);
    }
}
