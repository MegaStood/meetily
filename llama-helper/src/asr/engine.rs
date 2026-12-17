//! Qwen3-ASR through llama.cpp's multimodal (`mtmd`) API.
//!
//! The text model and the audio encoder ("mmproj") stay loaded between
//! requests. Every transcription gets a fresh llama context, so nothing of an
//! earlier piece of audio is left in the model's memory.

use std::ffi::CString;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{anyhow, bail, Context, Result};
use llama_cpp_2::context::params::LlamaContextParams;
use llama_cpp_2::llama_backend::LlamaBackend;
use llama_cpp_2::llama_batch::LlamaBatch;
use llama_cpp_2::model::params::LlamaModelParams;
use llama_cpp_2::model::LlamaModel;
use llama_cpp_2::mtmd::{
    mtmd_default_marker, MtmdBitmap, MtmdContext, MtmdContextParams, MtmdInputText,
};
use llama_cpp_2::sampling::LlamaSampler;
use llama_cpp_2::token::LlamaToken;

use super::audio::duration_secs;
use super::device::place_for_this_process;
use super::log::keep_prompts_out_of_the_log;
use super::prompt::{build_prompt, forced_language, max_new_tokens, parse_output, PromptOptions};
use super::repetition::find_repetition;

/// Tokens of prompt handed to the model at once.
const BATCH_SIZE: u32 = 512;

/// Room that must be left in the context for at least a short answer.
const MIN_ANSWER_TOKENS: u32 = 16;

/// The files of one Qwen3-ASR model and where it should run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AsrModel {
    pub model: PathBuf,
    pub mmproj: PathBuf,
    pub use_gpu: bool,
}

/// What one transcription produced, with the numbers worth logging.
#[derive(Debug, Clone, PartialEq)]
pub struct Transcript {
    pub text: String,
    pub language: Option<String>,
    pub audio_secs: f32,
    pub prompt_tokens: usize,
    pub generated_tokens: usize,
    pub total_ms: u128,
    /// The answer filled the allowed length without the model ending it.
    pub hit_token_limit: bool,
    /// Generation was stopped because the model repeated itself.
    pub stopped_repeating: bool,
}

/// A loaded Qwen3-ASR model.
pub struct AsrEngine {
    // Dropped in this order: the audio encoder refers to the text model.
    mtmd: MtmdContext,
    model: LlamaModel,
    loaded: AsrModel,
}

impl AsrEngine {
    pub fn load(backend: &LlamaBackend, wanted: AsrModel, n_threads: i32) -> Result<Self> {
        for path in [&wanted.model, &wanted.mmproj] {
            if !path.is_file() {
                bail!("model file not found: {}", path.display());
            }
        }
        keep_prompts_out_of_the_log();
        let placement = place_for_this_process(wanted.use_gpu);
        let model_params = LlamaModelParams::default()
            .with_n_gpu_layers(placement.gpu_layers)
            .with_devices(&placement.devices)
            .context("unable to select the graphics chip")?;
        let model = LlamaModel::load_from_file(backend, &wanted.model, &model_params)
            .with_context(|| {
                format!("unable to load the speech model {}", wanted.model.display())
            })?;

        let params = MtmdContextParams {
            use_gpu: placement.on_gpu(),
            print_timings: false,
            n_threads,
            media_marker: CString::new(mtmd_default_marker())?,
            image_min_tokens: -1,
            image_max_tokens: -1,
            device: placement.encoder_device,
        };
        let mmproj = path_str(&wanted.mmproj)?;
        let mtmd = MtmdContext::init_from_file(mmproj, &model, &params).with_context(|| {
            format!(
                "unable to load the audio encoder {}",
                wanted.mmproj.display()
            )
        })?;
        if !mtmd.support_audio() {
            bail!("{} is not an audio encoder", wanted.mmproj.display());
        }
        Ok(Self {
            mtmd,
            model,
            loaded: wanted,
        })
    }

    /// The model this engine holds.
    pub fn loaded(&self) -> &AsrModel {
        &self.loaded
    }

    /// Transcribes one piece of 16 kHz mono audio.
    pub fn transcribe(
        &mut self,
        backend: &LlamaBackend,
        samples: &[f32],
        options: &PromptOptions,
        n_ctx: u32,
        n_threads: i32,
    ) -> Result<Transcript> {
        let started = Instant::now();
        let audio_secs = duration_secs(samples);

        let ctx_params = LlamaContextParams::default()
            .with_n_ctx(NonZeroU32::new(n_ctx))
            .with_n_batch(BATCH_SIZE)
            .with_n_threads(n_threads)
            .with_n_threads_batch(n_threads);
        let mut ctx = self
            .model
            .new_context(backend, ctx_params)
            .context("unable to create the llama context")?;

        let bitmap = MtmdBitmap::from_audio_data(samples)
            .context("unable to hand the audio to the model")?;
        let text = MtmdInputText {
            text: build_prompt(mtmd_default_marker(), options),
            add_special: false,
            parse_special: true,
        };
        let chunks = self
            .mtmd
            .tokenize(text, &[&bitmap])
            .context("unable to prepare the prompt")?;
        let prompt_tokens = chunks.total_tokens();
        if prompt_tokens as u32 + MIN_ANSWER_TOKENS > n_ctx {
            bail!(
                "{audio_secs:.0} s of audio needs {prompt_tokens} tokens, more than the context of {n_ctx}; use shorter pieces"
            );
        }

        let mut n_past = chunks
            .eval_chunks(&mut self.mtmd, &mut ctx, 0, 0, BATCH_SIZE as i32, true)
            .context("the model could not read the audio")?;

        let mut sampler = LlamaSampler::greedy();
        let mut batch = LlamaBatch::new(1, 1);
        let mut tokens: Vec<LlamaToken> = Vec::new();
        let limit = max_new_tokens(audio_secs);
        let mut hit_token_limit = true;
        let mut stopped_repeating = false;
        while tokens.len() < limit && (n_past as u32) < n_ctx {
            let token = sampler.sample(&ctx, -1);
            sampler.accept(token);
            if self.model.vocab().is_eog(token) {
                hit_token_limit = false;
                break;
            }
            tokens.push(token);
            let ids: Vec<i32> = tokens.iter().map(|token| token.0).collect();
            if let Some(repetition) = find_repetition(&ids) {
                eprintln!(
                    "⚠️ The model repeated {} tokens {} times; stopping this piece",
                    repetition.period, repetition.repeats
                );
                tokens.truncate(repetition.keep(tokens.len()));
                hit_token_limit = false;
                stopped_repeating = true;
                break;
            }
            batch.clear();
            batch.add(token, n_past, &[0], true)?;
            ctx.decode(&mut batch).context("llama_decode() failed")?;
            n_past += 1;
        }

        let raw = self.text_of(&tokens)?;
        let forced = forced_language(options);
        let output = parse_output(&raw, forced.as_deref());
        Ok(Transcript {
            text: output.text,
            language: output.language,
            audio_secs,
            prompt_tokens,
            generated_tokens: tokens.len(),
            total_ms: started.elapsed().as_millis(),
            hit_token_limit,
            stopped_repeating,
        })
    }

    /// The text of generated tokens. Markers such as `<asr_text>` are kept,
    /// because the answer is split at them.
    fn text_of(&self, tokens: &[LlamaToken]) -> Result<String> {
        let vocab = self.model.vocab();
        let mut bytes = Vec::new();
        for token in tokens {
            vocab.token_to_piece_into(*token, &mut bytes, true, None);
        }
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }
}

fn path_str(path: &Path) -> Result<&str> {
    path.to_str()
        .ok_or_else(|| anyhow!("path is not valid UTF-8: {}", path.display()))
}
