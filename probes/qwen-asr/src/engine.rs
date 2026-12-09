//! Qwen3-ASR inference through llama-cpp-2's multimodal (`mtmd`) API.
//! One fresh llama context per call so every transcription starts with an empty KV cache.

use crate::prompt::{build_prompt, parse_output, AsrOutput, AudioWrap, PromptOptions};
use anyhow::{anyhow, Context, Result};
use llama_cpp_2::context::params::LlamaContextParams;
use llama_cpp_2::llama_backend::LlamaBackend;
use llama_cpp_2::llama_batch::LlamaBatch;
use llama_cpp_2::model::params::LlamaModelParams;
use llama_cpp_2::model::LlamaModel;
use llama_cpp_2::mtmd::{
    mtmd_default_marker, MtmdBitmap, MtmdContext, MtmdContextParams, MtmdInputText,
};
use llama_cpp_2::sampling::LlamaSampler;
use std::ffi::CString;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::time::Instant;

#[derive(Debug, Clone)]
pub struct EngineConfig {
    pub model: PathBuf,
    pub mmproj: PathBuf,
    pub n_threads: i32,
    pub n_ctx: u32,
    pub n_batch: u32,
    pub wrap: AudioWrap,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct RunStats {
    pub audio_secs: f32,
    pub prompt_tokens: usize,
    /// Audio encoder + prompt prefill (mtmd_helper_eval_chunks).
    pub prefill_ms: u128,
    pub generated_tokens: usize,
    pub decode_ms: u128,
    pub total_ms: u128,
    /// total time / audio duration (lower is better; < 1 is faster than real time).
    pub rtf: f64,
    pub hit_token_limit: bool,
}

pub struct Transcription {
    pub raw: String,
    pub output: AsrOutput,
    pub stats: RunStats,
}

pub struct Engine {
    backend: LlamaBackend,
    model: LlamaModel,
    mtmd: MtmdContext,
    cfg: EngineConfig,
}

/// Generous ceiling on generated tokens: ~15 tokens per audio second + slack.
pub fn max_new_tokens(audio_secs: f32) -> usize {
    (audio_secs * 15.0) as usize + 64
}

impl Engine {
    pub fn load(cfg: EngineConfig) -> Result<Self> {
        let backend = LlamaBackend::init()?;
        let model = LlamaModel::load_from_file(&backend, &cfg.model, &LlamaModelParams::default())
            .context("load text model")?;
        let params = MtmdContextParams {
            use_gpu: false,
            print_timings: false,
            n_threads: cfg.n_threads,
            media_marker: CString::new(mtmd_default_marker())?,
            image_min_tokens: -1,
            image_max_tokens: -1,
        };
        let mmproj = cfg.mmproj.to_str().ok_or_else(|| anyhow!("mmproj path not utf-8"))?;
        let mtmd = MtmdContext::init_from_file(mmproj, &model, &params).context("load mmproj")?;
        if !mtmd.support_audio() {
            return Err(anyhow!("mmproj does not support audio"));
        }
        Ok(Self { backend, model, mtmd, cfg })
    }

    pub fn transcribe(&self, samples: &[f32], opts: &PromptOptions) -> Result<Transcription> {
        let t0 = Instant::now();
        let audio_secs = samples.len() as f32 / crate::audio::SAMPLE_RATE as f32;

        let ctx_params = LlamaContextParams::default()
            .with_n_ctx(NonZeroU32::new(self.cfg.n_ctx))
            .with_n_batch(self.cfg.n_batch)
            .with_n_threads(self.cfg.n_threads)
            .with_n_threads_batch(self.cfg.n_threads);
        let mut ctx = self.model.new_context(&self.backend, ctx_params).context("new context")?;

        let bitmap = MtmdBitmap::from_audio_data(samples)?;
        let text = MtmdInputText {
            text: build_prompt(mtmd_default_marker(), opts, self.cfg.wrap),
            add_special: false,
            parse_special: true,
        };
        let chunks = self.mtmd.tokenize(text, &[&bitmap])?;
        let prompt_tokens = chunks.total_tokens();
        if prompt_tokens as u32 + 16 > self.cfg.n_ctx {
            return Err(anyhow!("prompt needs {prompt_tokens} tokens, n_ctx is {}", self.cfg.n_ctx));
        }

        let mut n_past = chunks.eval_chunks(&self.mtmd, &ctx, 0, 0, self.cfg.n_batch as i32, true)?;
        let prefill_ms = t0.elapsed().as_millis();

        let t1 = Instant::now();
        let mut sampler = LlamaSampler::greedy();
        let mut batch = LlamaBatch::new(1, 1);
        let mut bytes = Vec::new();
        let limit = max_new_tokens(audio_secs);
        let mut generated = 0;
        let mut hit_token_limit = true;
        while generated < limit && (n_past as u32) < self.cfg.n_ctx {
            let token = sampler.sample(&ctx, -1);
            sampler.accept(token);
            if self.model.is_eog_token(token) {
                hit_token_limit = false;
                break;
            }
            // `special = true` keeps markers like `<asr_text>` in the output for parsing.
            bytes.extend(self.model.token_to_piece_bytes(token, 128, true, None)?);
            generated += 1;
            batch.clear();
            batch.add(token, n_past, &[0], true)?;
            ctx.decode(&mut batch)?;
            n_past += 1;
        }
        let decode_ms = t1.elapsed().as_millis();
        let total_ms = t0.elapsed().as_millis();

        let raw = String::from_utf8_lossy(&bytes).into_owned();
        let output = parse_output(&raw, opts.language.as_deref());
        Ok(Transcription {
            raw,
            output,
            stats: RunStats {
                audio_secs,
                prompt_tokens,
                prefill_ms,
                generated_tokens: generated,
                decode_ms,
                total_ms,
                rtf: total_ms as f64 / 1000.0 / audio_secs as f64,
                hit_token_limit,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_ceiling_scales_with_audio() {
        assert_eq!(max_new_tokens(0.0), 64);
        assert_eq!(max_new_tokens(60.0), 964);
    }
}
