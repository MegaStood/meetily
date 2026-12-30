mod asr;
mod summary_placement;

use std::io::{self, BufRead, Write};
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::pin::pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use encoding_rs;
use llama_cpp_2::context::params::LlamaContextParams;
use llama_cpp_2::llama_backend::LlamaBackend;
use llama_cpp_2::llama_batch::LlamaBatch;
use llama_cpp_2::model::params::LlamaModelParams;
use llama_cpp_2::list_llama_ggml_backend_devices;
use llama_cpp_2::model::{AddBos, LlamaModel};
use serde::{Deserialize, Serialize};

use asr::engine::{AsrEngine, AsrModel, Transcript};
use asr::prompt::PromptOptions;

// ============================================================================
// Protocol Messages (JSON over stdin/stdout)
// ============================================================================

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Request {
    Generate {
        prompt: String,
        max_tokens: Option<i32>,
        context_size: Option<u32>,
        model_path: Option<String>,
        // Sampling parameters
        temperature: Option<f32>,
        top_k: Option<i32>,
        top_p: Option<f32>,
        presence_penalty: Option<f32>,
        frequency_penalty: Option<f32>,
        repeat_penalty: Option<f32>,
        penalty_last_n: Option<i32>,
        stop_tokens: Option<Vec<String>>,
    },
    /// Speech to text with Qwen3-ASR for one piece of audio.
    Transcribe(TranscribeRequest),
    Ping,
    Shutdown,
}

/// One piece of audio to transcribe.
#[derive(Debug, Deserialize, PartialEq)]
struct TranscribeRequest {
    /// The Qwen3-ASR text model (GGUF).
    model_path: String,
    /// Its audio encoder (the "mmproj" GGUF).
    mmproj_path: String,
    /// Raw little-endian f32 samples, mono, 16 kHz.
    audio_path: String,
    /// English name of the language to write ("Chinese"); detected when absent.
    language: Option<String>,
    /// Names, terms or instructions for the model.
    context: Option<String>,
    context_size: Option<u32>,
    /// `false` keeps the model on the processor. Default: use the GPU the
    /// helper was built for.
    use_gpu: Option<bool>,
}

impl TranscribeRequest {
    fn model(&self) -> AsrModel {
        AsrModel {
            model: PathBuf::from(&self.model_path),
            mmproj: PathBuf::from(&self.mmproj_path),
            use_gpu: self.use_gpu.unwrap_or(true),
        }
    }

    fn prompt_options(&self) -> PromptOptions {
        PromptOptions {
            context: self.context.clone().unwrap_or_default(),
            language: self.language.clone(),
        }
    }

    fn context_size(&self) -> u32 {
        self.context_size.unwrap_or(DEFAULT_ASR_CONTEXT_SIZE).max(MIN_ASR_CONTEXT_SIZE)
    }
}

/// Room for about two minutes of audio (13 tokens a second) and its text.
const DEFAULT_ASR_CONTEXT_SIZE: u32 = 4096;
const MIN_ASR_CONTEXT_SIZE: u32 = 512;

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Response {
    Response { text: String, error: Option<String> },
    /// Answer to `Transcribe`. With `error` set, the other fields are empty.
    Transcript {
        text: String,
        language: Option<String>,
        error: Option<String>,
        /// Where a failure happened: `load`, `audio` or `transcribe`.
        error_stage: Option<&'static str>,
        audio_secs: f32,
        prompt_tokens: usize,
        generated_tokens: usize,
        total_ms: u64,
        hit_token_limit: bool,
        stopped_repeating: bool,
    },
    Pong,
    Goodbye,
    Error { message: String },
}

impl Response {
    fn transcript(result: Result<Transcript, TranscribeFailure>) -> Self {
        match result {
            Ok(transcript) => Response::Transcript {
                text: transcript.text,
                language: transcript.language,
                error: None,
                error_stage: None,
                audio_secs: transcript.audio_secs,
                prompt_tokens: transcript.prompt_tokens,
                generated_tokens: transcript.generated_tokens,
                total_ms: transcript.total_ms as u64,
                hit_token_limit: transcript.hit_token_limit,
                stopped_repeating: transcript.stopped_repeating,
            },
            Err(failure) => Response::Transcript {
                text: String::new(),
                language: None,
                error: Some(format!("{:#}", failure.error)),
                error_stage: Some(failure.stage.name()),
                audio_secs: 0.0,
                prompt_tokens: 0,
                generated_tokens: 0,
                total_ms: 0,
                hit_token_limit: false,
                stopped_repeating: false,
            },
        }
    }
}

/// The step of a transcription that failed. The app tries again without the
/// GPU when loading the model failed, and not for the other steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TranscribeStage {
    Load,
    Audio,
    Transcribe,
}

impl TranscribeStage {
    fn name(self) -> &'static str {
        match self {
            TranscribeStage::Load => "load",
            TranscribeStage::Audio => "audio",
            TranscribeStage::Transcribe => "transcribe",
        }
    }

    /// For `map_err`: marks an error with this stage.
    fn failed(self) -> impl FnOnce(anyhow::Error) -> TranscribeFailure {
        move |error| TranscribeFailure { stage: self, error }
    }
}

#[derive(Debug)]
struct TranscribeFailure {
    stage: TranscribeStage,
    error: anyhow::Error,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct SamplingConfig {
    temperature: f32,
    top_k: i32,
    top_p: f32,
    presence_penalty: f32,
    frequency_penalty: f32,
    repeat_penalty: f32,
    penalty_last_n: i32,
}

impl SamplingConfig {
    fn from_request(
        temperature: Option<f32>,
        top_k: Option<i32>,
        top_p: Option<f32>,
        presence_penalty: Option<f32>,
        frequency_penalty: Option<f32>,
        repeat_penalty: Option<f32>,
        penalty_last_n: Option<i32>,
    ) -> Self {
        let temperature = temperature.unwrap_or(1.0);
        let temperature = if temperature.is_finite() {
            temperature.max(0.0)
        } else {
            0.0
        };
        let top_k = top_k.unwrap_or(64).max(1);
        let top_p = top_p.unwrap_or(0.95);
        let top_p = if top_p.is_finite() && top_p > 0.0 && top_p <= 1.0 {
            top_p
        } else {
            1.0
        };
        let presence_penalty = presence_penalty.unwrap_or(0.0);
        let presence_penalty = if presence_penalty.is_finite() {
            presence_penalty.max(0.0)
        } else {
            0.0
        };
        let frequency_penalty = frequency_penalty.unwrap_or(0.0);
        let frequency_penalty = if frequency_penalty.is_finite() {
            frequency_penalty.max(0.0)
        } else {
            0.0
        };
        let repeat_penalty = repeat_penalty.unwrap_or(1.0);
        let repeat_penalty = if repeat_penalty.is_finite() && repeat_penalty > 0.0 {
            repeat_penalty
        } else {
            1.0
        };
        let penalty_last_n = penalty_last_n.unwrap_or(0).max(0);

        Self {
            temperature,
            top_k,
            top_p,
            presence_penalty,
            frequency_penalty,
            repeat_penalty,
            penalty_last_n,
        }
    }

    fn uses_penalties(&self) -> bool {
        self.penalty_last_n > 0
            && (self.presence_penalty > 0.0
                || self.frequency_penalty > 0.0
                || (self.repeat_penalty - 1.0).abs() > f32::EPSILON)
    }
}

// ============================================================================
// VRAM Detection and GPU Layer Calculation
// ============================================================================

/// Detect available VRAM in GB
fn detect_vram_gb() -> f32 {
    #[cfg(feature = "metal")]
    {
        // macOS Metal: Query recommended max working set size
        if let Some(vram) = detect_metal_vram() {
            eprintln!("Metal VRAM detected: {:.2} GB", vram);
            return vram;
        }
    }

    #[cfg(feature = "cuda")]
    {
        // NVIDIA CUDA: Query device memory
        if let Some(vram) = detect_cuda_vram() {
            eprintln!("CUDA VRAM detected: {:.2} GB", vram);
            return vram;
        }
    }

    /// TODO: Vulkan VRAM detection

    eprintln!("VRAM detection not available, using conservative estimate");
    4.0 // Conservative fallback
}

#[cfg(feature = "metal")]
fn detect_metal_vram() -> Option<f32> {
    if let Ok(output) = std::process::Command::new("sysctl")
        .arg("hw.memsize")
        .output()
    {
        if let Ok(stdout) = String::from_utf8(output.stdout) {
            if let Some(bytes_str) = stdout.split(':').nth(1) {
                if let Ok(bytes) = bytes_str.trim().parse::<u64>() {
                    let gb = bytes as f32 / (1024.0 * 1024.0 * 1024.0);
                    // Assume GPU can use ~60% of system memory on Apple Silicon
                    return Some(gb * 0.6);
                }
            }
        }
    }
    None
}

#[cfg(feature = "cuda")]
fn detect_cuda_vram() -> Option<f32> {
    // Use nvidia-smi to query VRAM
    if let Ok(output) = std::process::Command::new("nvidia-smi")
        .args(&["--query-gpu=memory.free", "--format=csv,noheader,nounits"])
        .output()
    {
        if let Ok(stdout) = String::from_utf8(output.stdout) {
            if let Ok(mb) = stdout.trim().parse::<f32>() {
                return Some(mb / 1024.0); // Convert MB to GB
            }
        }
    }
    None
}

/// Calculate safe GPU layer count based on VRAM, model file size, and context size
fn calculate_gpu_layers(
    model_path: &PathBuf,
    model_layers: u32,
    vram_gb: f32,
    context_size: u32,
) -> u32 {
    let file_size_gb = std::fs::metadata(model_path)
        .map(|m| m.len() as f32 / 1024.0 / 1024.0 / 1024.0)
        .unwrap_or(0.0);

    if file_size_gb == 0.0 {
        eprintln!("⚠️ Could not determine model file size, using conservative default");
        return 0;
    }

    // Heuristic: Estimate KV cache size
    // 7B models (approx > 2.5GB) usually have 4096 hidden dim -> ~256MB per 1k context
    // 1B models (approx < 2.5GB) usually have 2048 hidden dim -> ~128MB per 1k context
    let kv_per_1k_gb = if file_size_gb > 2.5 { 0.25 } else { 0.12 };
    let total_kv_gb = (context_size as f32 / 1000.0) * kv_per_1k_gb;

    // Safety buffer (500MB) for OS/Display
    let safe_vram = vram_gb - 0.5;

    // For debugging
    eprintln!("📊 VRAM Analysis:");
    eprintln!("   • Available: {:.2} GB", vram_gb);
    eprintln!("   • Safe Limit: {:.2} GB", safe_vram);
    eprintln!("   • Model Weights: {:.2} GB", file_size_gb);
    eprintln!(
        "   • KV Cache ({} ctx): {:.2} GB",
        context_size, total_kv_gb
    );

    if safe_vram <= 0.0 {
        eprintln!("⚠️ No safe VRAM available, using CPU only");
        return 0;
    }

    // Calculate cost per layer
    let weight_per_layer = file_size_gb / model_layers as f32;
    let kv_per_layer = total_kv_gb / model_layers as f32;
    let total_per_layer = weight_per_layer + kv_per_layer;

    // Calculate how many layers fit
    let safe_layers = (safe_vram / total_per_layer).floor() as u32;
    let layers = safe_layers.min(model_layers);

    eprintln!(
        "   • Cost per layer: {:.2} MB (Weights) + {:.2} MB (KV) = {:.2} MB",
        weight_per_layer * 1024.0,
        kv_per_layer * 1024.0,
        total_per_layer * 1024.0
    );

    if layers < model_layers {
        eprintln!(
            "⚠️ Memory constrained. Offloading {}/{} layers ({:.1}%)",
            layers,
            model_layers,
            (layers as f32 / model_layers as f32) * 100.0
        );
    } else {
        eprintln!("✅ Full offload possible ({} layers)", layers);
    }

    layers
}

/// Get default GPU layer count with smart detection
fn get_default_gpu_layers(model_path: &PathBuf, context_size: u32) -> u32 {
    let vram = detect_vram_gb();
    // TODO: Use actual model metadata instead of heuristics
    // Heuristic: Estimate total layers based on file size
    // 7B models (Q4) are ~4.1GB and have ~32-35 layers
    // 1B models (Q4) are ~1.1GB and have ~20-28 layers
    let file_size_gb = std::fs::metadata(model_path)
        .map(|m| m.len() as f32 / 1024.0 / 1024.0 / 1024.0)
        .unwrap_or(0.0);

    let estimated_layers = if file_size_gb > 2.5 { 33 } else { 28 };

    calculate_gpu_layers(model_path, estimated_layers, vram, context_size)
}

// ============================================================================
// Model State Management
// ============================================================================

struct ModelState {
    backend: LlamaBackend,
    /// The speech model, when the helper is used for transcription.
    asr: Option<AsrEngine>,
    model: Option<LlamaModel>,
    model_path: Option<PathBuf>,
    context_size: u32,
    last_activity: Arc<AtomicU64>,
}

impl ModelState {
    fn new() -> Result<Self> {
        let backend = LlamaBackend::init().context("Failed to init LlamaBackend")?;
        Ok(Self {
            backend,
            asr: None,
            model: None,
            model_path: None,
            context_size: 2048,
            last_activity: Arc::new(AtomicU64::new(Self::current_timestamp())),
        })
    }

    fn current_timestamp() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
    }

    fn update_activity(&self) {
        self.last_activity
            .store(Self::current_timestamp(), Ordering::SeqCst);
    }

    fn seconds_since_activity(&self) -> u64 {
        Self::current_timestamp() - self.last_activity.load(Ordering::SeqCst)
    }

    /// Threads for model work: half the cores plus two, so the app stays responsive.
    fn worker_threads() -> i32 {
        std::thread::available_parallelism()
            .map(|n| ((n.get() as i32 / 2) + 2).max(1))
            .unwrap_or(2)
    }

    /// Transcribes the audio of `request`, loading the speech model first when
    /// it is not the one in memory.
    fn transcribe(&mut self, request: &TranscribeRequest) -> Result<Transcript, TranscribeFailure> {
        let wanted = request.model();
        let threads = Self::worker_threads();
        if self.asr.as_ref().map(AsrEngine::loaded) != Some(&wanted) {
            // Free the old model before the new one takes its memory.
            self.asr = None;
            eprintln!(
                "📥 Loading speech model: {} (gpu: {})",
                wanted.model.display(),
                wanted.use_gpu
            );
            let engine = AsrEngine::load(&self.backend, wanted, threads)
                .map_err(TranscribeStage::Load.failed())?;
            self.asr = Some(engine);
            eprintln!("✅ Speech model loaded");
        }
        let samples = asr::audio::read_samples(&PathBuf::from(&request.audio_path))
            .map_err(TranscribeStage::Audio.failed())?;
        let engine = self
            .asr
            .as_ref()
            .context("speech model not loaded")
            .map_err(TranscribeStage::Load.failed())?;
        let transcript = engine
            .transcribe(
                &self.backend,
                &samples,
                &request.prompt_options(),
                request.context_size(),
                threads,
            )
            .map_err(TranscribeStage::Transcribe.failed())?;
        eprintln!(
            "📊 Transcribed {:.1}s of audio in {:.1}s ({} prompt tokens, {} generated)",
            transcript.audio_secs,
            transcript.total_ms as f64 / 1000.0,
            transcript.prompt_tokens,
            transcript.generated_tokens
        );
        self.update_activity();
        Ok(transcript)
    }

    fn load_model_if_needed(&mut self, model_path: PathBuf, context_size: u32) -> Result<()> {
        // Check if model is already loaded
        if let Some(ref loaded_path) = self.model_path {
            if loaded_path == &model_path && self.context_size == context_size {
                eprintln!("✓ Model already loaded");
                self.update_activity();
                return Ok(());
            }
        }

        eprintln!("📥 Loading model: {}", model_path.display());

        // Free the old model before the new one takes its memory.
        self.model = None;
        self.model_path = None;

        let model = match self.load_on_separate_card(&model_path, context_size) {
            Some(model) => model,
            None => {
                let gpu_layers = get_default_gpu_layers(&model_path, context_size);
                let model_params = LlamaModelParams::default().with_n_gpu_layers(gpu_layers);
                let model_params = pin!(model_params);
                LlamaModel::load_from_file(&self.backend, model_path.clone(), &model_params)
                    .with_context(|| format!("unable to load model at {:?}", model_path))?
            }
        };

        self.model = Some(model);
        self.model_path = Some(model_path);
        self.context_size = context_size;
        self.update_activity();

        eprintln!("✅ Model loaded successfully");
        Ok(())
    }

    /// Loads the summary model on the separate graphics card, with as many
    /// layers as its free memory allows. `None` when there is no such card or
    /// this fails; the caller then falls back to its cautious estimate.
    fn load_on_separate_card(&self, model_path: &PathBuf, context_size: u32) -> Option<LlamaModel> {
        let devices = list_llama_ggml_backend_devices();
        let card = summary_placement::separate_card(&devices)?;
        eprintln!(
            "🎮 Summary model: {} ({}), {} MB free",
            card.description,
            card.name,
            card.memory_free / (1024 * 1024)
        );
        let params = LlamaModelParams::default().with_devices(&[card.index]).ok()?;
        let mut params = pin!(params);
        let context = summary_context_params(context_size).ok()?;
        if !summary_placement::fit_to_card(params.as_mut(), model_path, context) {
            return None;
        }
        match LlamaModel::load_from_file(&self.backend, model_path, &params) {
            Ok(model) => Some(model),
            Err(error) => {
                eprintln!("⚠️ Could not load the summary model on the card: {error}");
                None
            }
        }
    }

    fn generate(
        &mut self,
        prompt: String,
        max_tokens: i32,
        sampling: SamplingConfig,
        stop_tokens: Vec<String>,
    ) -> Result<String> {
        let start_time = Instant::now();
        let model = self.model.as_ref().context("Model not loaded")?;

        let ctx_params = summary_context_params(self.context_size)?;

        let mut ctx = model
            .new_context(&self.backend, ctx_params)
            .context("unable to create the llama_context")?;

        let tokens_list = model
            .str_to_token(&prompt, AddBos::Always)
            .with_context(|| "failed to tokenize prompt")?;

        eprintln!("📝 Tokenized prompt: {} tokens", tokens_list.len());

        if tokens_list.len() >= self.context_size as usize {
            anyhow::bail!(
                "the text is too long for the model ({} tokens, room for {})",
                tokens_list.len(),
                self.context_size
            );
        }

        // Use context size for batch capacity to handle long prompts
        let batch_size = self.context_size as usize;
        let mut batch = LlamaBatch::new(batch_size, 1);

        let last_index: i32 = (tokens_list.len() - 1) as i32;
        for (i, token) in (0_i32..).zip(tokens_list.into_iter()) {
            let is_last = i == last_index;
            batch
                .add(token, i, &[0], is_last)
                .context("Failed to add token to batch")?;
        }

        ctx.decode(&mut batch).context("llama_decode() failed")?;
        let prompt_time = start_time.elapsed();

        let n_prompt_tokens = batch.n_tokens();
        let mut n_cur = n_prompt_tokens;
        let mut decoder = encoding_rs::UTF_8.new_decoder();
        let mut output = String::new();

        eprintln!("🔄 Starting generation (max_tokens: {})", max_tokens);

        use llama_cpp_2::sampling::LlamaSampler;

        let seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u32;
        let sampler = if sampling.temperature <= 0.0 {
            if sampling.uses_penalties() {
                LlamaSampler::chain_simple([
                    LlamaSampler::penalties(
                        sampling.penalty_last_n,
                        sampling.repeat_penalty,
                        sampling.frequency_penalty,
                        sampling.presence_penalty,
                    ),
                    LlamaSampler::greedy(),
                ])
            } else {
                LlamaSampler::chain_simple([LlamaSampler::greedy()])
            }
        } else if sampling.uses_penalties() {
            LlamaSampler::chain_simple([
                LlamaSampler::penalties(
                    sampling.penalty_last_n,
                    sampling.repeat_penalty,
                    sampling.frequency_penalty,
                    sampling.presence_penalty,
                ),
                LlamaSampler::top_k(sampling.top_k),
                LlamaSampler::top_p(sampling.top_p, 1),
                LlamaSampler::temp(sampling.temperature),
                LlamaSampler::dist(seed),
            ])
        } else {
            LlamaSampler::chain_simple([
                LlamaSampler::top_k(sampling.top_k),
                LlamaSampler::top_p(sampling.top_p, 1),
                LlamaSampler::temp(sampling.temperature),
                LlamaSampler::dist(seed),
            ])
        };
        let mut sampler = pin!(sampler);

        loop {
            // Check if we've generated enough tokens
            if (n_cur - n_prompt_tokens) >= max_tokens {
                eprintln!("✓ Reached max_tokens limit");
                break;
            }

            if n_cur >= self.context_size as i32 {
                eprintln!("⚠️ Context is full, stopping");
                break;
            }

            let token = sampler.as_mut().sample(&ctx, batch.n_tokens() - 1);
            sampler.as_mut().accept(token);

            if model.is_eog_token(token) {
                eprintln!(
                    "✓ End-of-generation token reached (generated {} chars)",
                    output.len()
                );
                break;
            }

            let output_bytes = match model.token_to_piece_bytes(token, 32, true, None) {
                Err(llama_cpp_2::TokenToStringError::InsufficientBufferSpace(size)) => {
                    let required_size: usize = size
                        .checked_neg()
                        .context("Invalid token piece buffer size")?
                        .try_into()
                        .context("Invalid token piece buffer size")?;
                    model.token_to_piece_bytes(token, required_size, true, None)
                }
                result => result,
            }
            .context("Failed to convert token to bytes")?;

            let mut token_text = String::with_capacity(32);
            let _ = decoder.decode_to_string(&output_bytes, &mut token_text, false);
            output.push_str(&token_text);

            // Check for model-specific stop tokens
            let mut should_stop = false;
            for stop_token in &stop_tokens {
                if output.contains(stop_token) {
                    eprintln!(
                        "✓ Stop token '{}' detected (generated {} chars)",
                        stop_token,
                        output.len()
                    );
                    // Remove the stop token from output
                    output = output.replace(stop_token, "").trim_end().to_string();
                    should_stop = true;
                    break;
                }
            }
            if should_stop {
                break;
            }

            batch.clear();
            batch
                .add(token, n_cur, &[0], true)
                .context("Failed to add generated token to batch")?;
            n_cur += 1;
            ctx.decode(&mut batch).context("failed to eval")?;
        }

        // Generation statistics
        let total_time = start_time.elapsed();
        let gen_time = total_time.saturating_sub(prompt_time);
        let output_tokens = (n_cur - n_prompt_tokens) as u64;
        let prompt_tokens = n_prompt_tokens as u64;

        let tokens_per_sec = if gen_time.as_secs_f64() > 0.0 {
            output_tokens as f64 / gen_time.as_secs_f64()
        } else {
            0.0
        };

        eprintln!("📊 Generation Statistics:");
        eprintln!("   • Prompt tokens: {}", prompt_tokens);
        eprintln!("   • Output tokens: {}", output_tokens);
        eprintln!("   • Prompt processing: {:.2}s", prompt_time.as_secs_f64());
        eprintln!("   • Generation time: {:.2}s", gen_time.as_secs_f64());
        eprintln!("   • Total time: {:.2}s", total_time.as_secs_f64());
        eprintln!("   • Speed: {:.2} tokens/sec", tokens_per_sec);

        self.update_activity();
        Ok(output)
    }
}

/// The context settings of the summary model. Also used to measure how much
/// memory it needs before it is loaded.
fn summary_context_params(context_size: u32) -> Result<LlamaContextParams> {
    let threads = ModelState::worker_threads();
    Ok(LlamaContextParams::default()
        .with_n_ctx(Some(NonZeroU32::new(context_size).context("Invalid ctx size")?))
        .with_n_batch(context_size)
        .with_n_threads(threads)
        .with_n_threads_batch(threads))
}

// ============================================================================
// Main Loop with Keep-Alive Protocol
// ============================================================================

fn send_response(response: &Response) -> Result<()> {
    let json = serde_json::to_string(response)?;
    println!("{}", json);
    io::stdout().flush()?;
    Ok(())
}

/// Makes the C runtime read file paths as UTF-8 on Windows.
///
/// llama.cpp opens the audio encoder file through a C++ stream with a
/// narrow-character path. Windows reads such a path in the system code page,
/// so a models folder below a user name with, say, Chinese characters could
/// not be opened. Only the character set is changed (`LC_CTYPE`); number
/// formats stay as they are.
#[cfg(windows)]
fn use_utf8_file_paths() {
    extern "C" {
        fn setlocale(category: i32, locale: *const std::os::raw::c_char) -> *mut std::os::raw::c_char;
    }
    const LC_CTYPE: i32 = 2;
    // SAFETY: called once at startup, before any other thread exists, with a
    // NUL-terminated string.
    let result = unsafe { setlocale(LC_CTYPE, b".UTF8\0".as_ptr().cast()) };
    if result.is_null() {
        eprintln!("⚠️ Could not switch file paths to UTF-8; paths with non-English characters may fail");
    }
}

#[cfg(not(windows))]
fn use_utf8_file_paths() {}

fn main() -> Result<()> {
    use_utf8_file_paths();

    // Get idle timeout from environment variable (default 5 minutes)
    let idle_timeout_secs = std::env::var("LLAMA_IDLE_TIMEOUT")
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(300); // 5 minutes default

    eprintln!(
        "🦙 llama-helper starting (idle timeout: {}s)",
        idle_timeout_secs
    );

    let mut state = ModelState::new()?;

    let stdin = io::stdin();
    let mut stdin_lock = stdin.lock();
    let mut buffer = String::new();

    loop {
        // Check idle timeout
        if state.seconds_since_activity() > idle_timeout_secs {
            eprintln!("💤 Idle timeout reached, shutting down");
            send_response(&Response::Goodbye)?;
            break;
        }

        // Read line from stdin
        buffer.clear();
        match stdin_lock.read_line(&mut buffer) {
            Ok(0) => {
                // EOF reached
                eprintln!("📪 EOF received, shutting down");
                break;
            }
            Ok(_) => {
                let line = buffer.trim();
                if line.is_empty() {
                    continue;
                }

                // Parse request
                match serde_json::from_str::<Request>(line) {
                    Ok(Request::Generate {
                        prompt,
                        max_tokens,
                        context_size,
                        model_path,
                        temperature,
                        top_k,
                        top_p,
                        presence_penalty,
                        frequency_penalty,
                        repeat_penalty,
                        penalty_last_n,
                        stop_tokens,
                    }) => {
                        let max_tokens = max_tokens.unwrap_or(512);
                        let context_size = context_size.unwrap_or(2048);

                        let sampling = SamplingConfig::from_request(
                            temperature,
                            top_k,
                            top_p,
                            presence_penalty,
                            frequency_penalty,
                            repeat_penalty,
                            penalty_last_n,
                        );
                        let stop_tokens = stop_tokens.unwrap_or_else(Vec::new);

                        // Load model if path provided
                        if let Some(path_str) = model_path {
                            let path = PathBuf::from(path_str);
                            if let Err(e) = state.load_model_if_needed(path, context_size) {
                                send_response(&Response::Response {
                                    text: String::new(),
                                    error: Some(format!("Failed to load model: {}", e)),
                                })?;
                                continue;
                            }
                        }

                        // Generate response with sampling parameters
                        match state.generate(
                            prompt,
                            max_tokens,
                            sampling,
                            stop_tokens,
                        ) {
                            Ok(text) => {
                                send_response(&Response::Response { text, error: None })?;
                            }
                            Err(e) => {
                                send_response(&Response::Response {
                                    text: String::new(),
                                    error: Some(format!("Generation failed: {}", e)),
                                })?;
                            }
                        }
                    }
                    Ok(Request::Transcribe(request)) => {
                        send_response(&Response::transcript(state.transcribe(&request)))?;
                    }
                    Ok(Request::Ping) => {
                        state.update_activity();
                        send_response(&Response::Pong)?;
                    }
                    Ok(Request::Shutdown) => {
                        eprintln!("🛑 Shutdown requested");
                        send_response(&Response::Goodbye)?;
                        break;
                    }
                    Err(e) => {
                        eprintln!("❌ Failed to parse request: {}", e);
                        send_response(&Response::Error {
                            message: format!("Invalid request: {}", e),
                        })?;
                    }
                }
            }
            Err(e) => {
                eprintln!("❌ Error reading stdin: {}", e);
                break;
            }
        }
    }

    eprintln!("👋 llama-helper exiting");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transcribe_request_reads_all_fields_and_fills_defaults() {
        let json = r#"{"type":"transcribe","model_path":"m.gguf","mmproj_path":"mm.gguf","audio_path":"a.f32","language":"Chinese","context":"Names: Acme","context_size":2048,"use_gpu":false}"#;
        let Request::Transcribe(request) = serde_json::from_str::<Request>(json).unwrap() else {
            panic!("expected transcribe request");
        };
        assert_eq!(
            request.model(),
            AsrModel {
                model: PathBuf::from("m.gguf"),
                mmproj: PathBuf::from("mm.gguf"),
                use_gpu: false
            }
        );
        assert_eq!(
            request.prompt_options(),
            PromptOptions {
                context: "Names: Acme".into(),
                language: Some("Chinese".into())
            }
        );
        assert_eq!(request.context_size(), 2048);

        let minimal = r#"{"type":"transcribe","model_path":"m","mmproj_path":"mm","audio_path":"a"}"#;
        let Request::Transcribe(request) = serde_json::from_str::<Request>(minimal).unwrap() else {
            panic!("expected transcribe request");
        };
        assert!(request.model().use_gpu, "the GPU is used unless the app says otherwise");
        assert_eq!(request.prompt_options(), PromptOptions::default());
        assert_eq!(request.context_size(), DEFAULT_ASR_CONTEXT_SIZE);
    }

    #[test]
    fn transcribe_request_keeps_a_usable_context_size() {
        let json = r#"{"type":"transcribe","model_path":"m","mmproj_path":"mm","audio_path":"a","context_size":8}"#;
        let Request::Transcribe(request) = serde_json::from_str::<Request>(json).unwrap() else {
            panic!("expected transcribe request");
        };
        assert_eq!(request.context_size(), MIN_ASR_CONTEXT_SIZE);
    }

    #[test]
    fn transcript_response_carries_the_text_or_the_error() {
        let ok = Response::transcript(Ok(Transcript {
            text: "你好 world".into(),
            language: Some("Chinese".into()),
            audio_secs: 2.5,
            prompt_tokens: 60,
            generated_tokens: 5,
            total_ms: 1234,
            hit_token_limit: false,
            stopped_repeating: false,
        }));
        let json: serde_json::Value = serde_json::from_str(&serde_json::to_string(&ok).unwrap()).unwrap();
        assert_eq!(json["type"], "transcript");
        assert_eq!(json["text"], "你好 world");
        assert_eq!(json["language"], "Chinese");
        assert_eq!(json["error"], serde_json::Value::Null);
        assert_eq!(json["error_stage"], serde_json::Value::Null);
        assert_eq!(json["total_ms"], 1234);

        let failed = Response::transcript(Err(
            TranscribeStage::Load.failed()(anyhow::anyhow!("model file not found: m.gguf"))
        ));
        let json: serde_json::Value = serde_json::from_str(&serde_json::to_string(&failed).unwrap()).unwrap();
        assert_eq!(json["type"], "transcript");
        assert_eq!(json["text"], "");
        assert_eq!(json["error"], "model file not found: m.gguf");
        assert_eq!(json["error_stage"], "load");
    }

    #[test]
    fn generate_request_defaults_penalties_when_omitted() {
        let json = r#"{"type":"generate","prompt":"summarize","temperature":0.5,"top_k":20,"top_p":0.8}"#;
        let request: Request = serde_json::from_str(json).unwrap();
        let Request::Generate {
            temperature,
            top_k,
            top_p,
            presence_penalty,
            frequency_penalty,
            repeat_penalty,
            penalty_last_n,
            ..
        } = request else {
            panic!("expected generate request");
        };

        let sampling = SamplingConfig::from_request(
            temperature,
            top_k,
            top_p,
            presence_penalty,
            frequency_penalty,
            repeat_penalty,
            penalty_last_n,
        );

        assert_eq!(sampling.presence_penalty, 0.0);
        assert_eq!(sampling.frequency_penalty, 0.0);
        assert_eq!(sampling.repeat_penalty, 1.0);
        assert_eq!(sampling.penalty_last_n, 0);
        assert!(!sampling.uses_penalties());
    }

    #[test]
    fn generate_request_deserializes_qwen_penalties() {
        let json = r#"{"type":"generate","prompt":"summarize","temperature":0.5,"top_k":20,"top_p":0.8,"presence_penalty":0.3,"frequency_penalty":0.0,"repeat_penalty":1.05,"penalty_last_n":256}"#;
        let request: Request = serde_json::from_str(json).unwrap();
        let Request::Generate {
            temperature,
            top_k,
            top_p,
            presence_penalty,
            frequency_penalty,
            repeat_penalty,
            penalty_last_n,
            ..
        } = request else {
            panic!("expected generate request");
        };

        let sampling = SamplingConfig::from_request(
            temperature,
            top_k,
            top_p,
            presence_penalty,
            frequency_penalty,
            repeat_penalty,
            penalty_last_n,
        );

        assert_eq!(sampling.temperature, 0.5);
        assert_eq!(sampling.top_k, 20);
        assert_eq!(sampling.top_p, 0.8);
        assert_eq!(sampling.presence_penalty, 0.3);
        assert_eq!(sampling.frequency_penalty, 0.0);
        assert_eq!(sampling.repeat_penalty, 1.05);
        assert_eq!(sampling.penalty_last_n, 256);
        assert!(sampling.uses_penalties());
    }
}
