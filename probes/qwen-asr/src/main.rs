//! CLI: transcribe one WAV, print one JSON line with transcript, timings, peak RAM
//! and (if a reference is given) the mixed word/char error rate.
//!
//! qwen-asr-probe --model M.gguf --mmproj P.gguf --wav in.wav [--seconds 60]
//!     [--ref-file ref.txt] [--context "..."] [--language English]
//!     [--threads 4] [--n-ctx 4096] [--explicit-audio-tokens]

use anyhow::{anyhow, Result};
use qwen_asr_probe::{audio, engine, metrics, prompt};
use std::path::PathBuf;

struct Args {
    cfg: engine::EngineConfig,
    wav: PathBuf,
    seconds: Option<f32>,
    reference: Option<String>,
    opts: prompt::PromptOptions,
}

fn parse_args() -> Result<Args> {
    let mut it = std::env::args().skip(1);
    let (mut model, mut mmproj, mut wav) = (None, None, None);
    let mut cfg_threads = 4;
    let mut n_ctx = 4096;
    let mut wrap = prompt::AudioWrap::LibraryOnly;
    let mut seconds = None;
    let mut reference = None;
    let mut opts = prompt::PromptOptions::default();
    while let Some(a) = it.next() {
        let mut val = || it.next().ok_or_else(|| anyhow!("missing value for {a}"));
        match a.as_str() {
            "--model" => model = Some(PathBuf::from(val()?)),
            "--mmproj" => mmproj = Some(PathBuf::from(val()?)),
            "--wav" => wav = Some(PathBuf::from(val()?)),
            "--seconds" => seconds = Some(val()?.parse()?),
            "--ref-file" => reference = Some(std::fs::read_to_string(val()?)?),
            "--context" => opts.context = val()?,
            "--language" => opts.language = Some(val()?),
            "--threads" => cfg_threads = val()?.parse()?,
            "--n-ctx" => n_ctx = val()?.parse()?,
            "--explicit-audio-tokens" => wrap = prompt::AudioWrap::ExplicitTokens,
            other => return Err(anyhow!("unknown argument {other}")),
        }
    }
    Ok(Args {
        cfg: engine::EngineConfig {
            model: model.ok_or_else(|| anyhow!("--model required"))?,
            mmproj: mmproj.ok_or_else(|| anyhow!("--mmproj required"))?,
            n_threads: cfg_threads,
            n_ctx,
            n_batch: 512,
            wrap,
        },
        wav: wav.ok_or_else(|| anyhow!("--wav required"))?,
        seconds,
        reference,
        opts,
    })
}

fn main() -> Result<()> {
    let args = parse_args()?;
    let all = audio::load_wav_16k_mono(&args.wav)?;
    let samples = match args.seconds {
        Some(s) => audio::take_seconds(&all, s),
        None => &all,
    };
    let rss_before_load = metrics::peak_rss_mib();
    let eng = engine::Engine::load(args.cfg)?;
    let rss_after_load = metrics::peak_rss_mib();
    let t = eng.transcribe(samples, &args.opts)?;
    let err = args.reference.as_deref().map(|r| metrics::error_rate(r, &t.output.text));
    let report = serde_json::json!({
        "wav": args.wav,
        "language": t.output.language,
        "text": t.output.text,
        "raw": t.raw,
        "stats": t.stats,
        "error_rate": err,
        "peak_rss_mib": { "before_load": rss_before_load, "after_load": rss_after_load, "end": metrics::peak_rss_mib() },
    });
    println!("{report}");
    Ok(())
}
