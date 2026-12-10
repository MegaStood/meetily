//! Speaker diarization: finding who spoke when, so transcript rows can be
//! labelled "Speaker 1", "Speaker 2", ...
//!
//! Two engines, both offline with bundled models:
//! - [`fast`] (polyvoice, the default): about a minute per hour of audio on
//!   the processor.
//! - [`accurate`] (speakrs): fewer mistakes, but only on an Nvidia RTX
//!   graphics card ([`gpu`]). If it cannot run or fails, the job falls back
//!   to Fast and says so, so a transcript is never lost to it.
//!
//! The pure parts live in [`turns`] (numbering, logging) and [`choose`]; how
//! turns shape the pieces sent to the speech model is in
//! `memo_core::speakers`.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;

use anyhow::{anyhow, Result};
use log::warn;
use memo_core::speakers::SpeakerTurn;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, Runtime};

pub mod accurate;
pub mod commands;
pub mod fast;
pub mod gpu;
pub mod turns;

pub use turns::{count_speakers, describe_turns, to_turns};

use gpu::GpuStatus;

/// Sample rate the diarizers expect (the same as every engine in the app).
pub const SAMPLE_RATE: u32 = 16_000;

/// Which speaker engine a job asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SpeakerEngine {
    #[default]
    Fast,
    Accurate,
}

impl SpeakerEngine {
    /// The engine a job's arguments ask for, or `None` when speaker labels are
    /// off. An engine without `speaker_labels` set means labels are wanted.
    pub fn requested(speaker_labels: Option<bool>, engine: Option<SpeakerEngine>) -> Option<Self> {
        match (speaker_labels, engine) {
            (Some(false), _) => None,
            (Some(true), engine) => Some(engine.unwrap_or_default()),
            (None, engine) => engine,
        }
    }
}

/// The progress line shown while speakers are being found.
pub fn speakers_message(engine: SpeakerEngine) -> &'static str {
    match engine {
        SpeakerEngine::Fast => "Finding who spoke when...",
        SpeakerEngine::Accurate => "Finding who spoke when (graphics card)...",
    }
}

/// Which engine actually runs, and why it is not the one asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub engine: SpeakerEngine,
    pub fallback: Option<String>,
}

/// Decides which engine runs. `gpu` is only looked at for Accurate.
pub fn choose(wanted: SpeakerEngine, gpu: impl FnOnce() -> GpuStatus) -> Choice {
    match wanted {
        SpeakerEngine::Fast => Choice {
            engine: SpeakerEngine::Fast,
            fallback: None,
        },
        SpeakerEngine::Accurate => {
            let status = gpu();
            if status.is_ready() {
                Choice {
                    engine: SpeakerEngine::Accurate,
                    fallback: None,
                }
            } else {
                Choice {
                    engine: SpeakerEngine::Fast,
                    fallback: Some(format!(
                        "Accurate needs an Nvidia RTX graphics card ({}), so Fast was used.",
                        status.describe()
                    )),
                }
            }
        }
    }
}

/// What a search for speakers gives back to a transcription job.
pub struct SpeakerSearch {
    /// The turns, or why none were found (the job then goes on without labels).
    pub turns: Result<Vec<SpeakerTurn>>,
    /// The audio, handed back for cutting into pieces.
    pub audio: Vec<f32>,
    /// Set when Accurate was asked for but Fast ran instead: a warning for the
    /// person.
    pub fallback: Option<String>,
}

/// Where a bundled resource folder is on this machine.
fn resource_dir<R: Runtime>(app: &AppHandle<R>, relative: &str) -> Result<PathBuf> {
    app.path()
        .resolve(relative, tauri::path::BaseDirectory::Resource)
        .map_err(|e| anyhow!("Speaker models folder not found: {}", e))
}

/// Finds who spoke when, with `wanted` if it can run here, on a blocking
/// thread. Failure is not fatal for a transcription job: the caller gets the
/// error and carries on without labels.
pub async fn find_speakers<R: Runtime>(
    app: &AppHandle<R>,
    audio: Vec<f32>,
    wanted: SpeakerEngine,
) -> SpeakerSearch {
    let fast_dir = resource_dir(app, fast::MODELS_RESOURCE_DIR);
    let accurate_dir = resource_dir(app, accurate::MODELS_RESOURCE_DIR);
    let joined = tokio::task::spawn_blocking(move || {
        let choice = choose(wanted, || gpu::status().clone());
        let mut fallback = choice.fallback;
        if choice.engine == SpeakerEngine::Accurate {
            match run_accurate(accurate_dir, &audio) {
                Ok(turns) => {
                    return SpeakerSearch {
                        turns: Ok(turns),
                        audio,
                        fallback: None,
                    }
                }
                Err(e) => {
                    warn!("Accurate speaker labels failed, using Fast: {}", e);
                    fallback = Some(format!(
                        "Accurate speaker labels failed on the graphics card, so Fast was used. {}",
                        e
                    ));
                }
            }
        }
        let turns = fast_dir.and_then(|dir| fast::diarize(&dir, &audio));
        SpeakerSearch {
            turns,
            audio,
            fallback,
        }
    })
    .await;
    joined.unwrap_or_else(|e| SpeakerSearch {
        turns: Err(anyhow!("Finding speakers stopped unexpectedly: {}", e)),
        // The audio went down with the task; callers only use it to slice
        // pieces, and an empty recording yields none.
        audio: Vec::new(),
        fallback: None,
    })
}

/// Runs Accurate on the graphics card, turning a panic in the CUDA bindings
/// into an error so Fast can take over.
fn run_accurate(dir: Result<PathBuf>, audio: &[f32]) -> Result<Vec<SpeakerTurn>> {
    let dir = dir?;
    catch_unwind(AssertUnwindSafe(|| {
        accurate::diarize(&dir, audio, accurate::Device::GraphicsCard)
    }))
    .unwrap_or_else(|_| Err(anyhow!("the graphics-card engine stopped unexpectedly")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready() -> GpuStatus {
        gpu::judge("NVIDIA GeForce RTX 5080", (12, 0), 16 << 30)
    }

    #[test]
    fn labels_off_means_no_engine() {
        assert_eq!(
            SpeakerEngine::requested(Some(false), Some(SpeakerEngine::Accurate)),
            None
        );
        assert_eq!(SpeakerEngine::requested(None, None), None);
    }

    #[test]
    fn labels_on_default_to_fast_and_an_engine_alone_turns_them_on() {
        assert_eq!(
            SpeakerEngine::requested(Some(true), None),
            Some(SpeakerEngine::Fast)
        );
        assert_eq!(
            SpeakerEngine::requested(Some(true), Some(SpeakerEngine::Accurate)),
            Some(SpeakerEngine::Accurate)
        );
        assert_eq!(
            SpeakerEngine::requested(None, Some(SpeakerEngine::Accurate)),
            Some(SpeakerEngine::Accurate)
        );
    }

    #[test]
    fn engines_are_named_in_lowercase_on_the_page() {
        assert_eq!(
            serde_json::to_string(&SpeakerEngine::Accurate).unwrap(),
            "\"accurate\""
        );
        let fast: SpeakerEngine = serde_json::from_str("\"fast\"").unwrap();
        assert_eq!(fast, SpeakerEngine::Fast);
        assert!(serde_json::from_str::<SpeakerEngine>("\"turbo\"").is_err());
    }

    #[test]
    fn fast_never_asks_for_the_graphics_card() {
        let choice = choose(SpeakerEngine::Fast, || panic!("not asked"));
        assert_eq!(
            choice,
            Choice {
                engine: SpeakerEngine::Fast,
                fallback: None
            }
        );
    }

    #[test]
    fn accurate_runs_on_a_ready_card() {
        let choice = choose(SpeakerEngine::Accurate, ready);
        assert_eq!(choice.engine, SpeakerEngine::Accurate);
        assert_eq!(choice.fallback, None);
    }

    #[test]
    fn accurate_without_a_card_falls_back_to_fast_with_the_reason() {
        let choice = choose(SpeakerEngine::Accurate, || GpuStatus::NoCard);
        assert_eq!(choice.engine, SpeakerEngine::Fast);
        assert_eq!(
            choice.fallback.as_deref(),
            Some("Accurate needs an Nvidia RTX graphics card (no Nvidia graphics card found), so Fast was used.")
        );
        let old = choose(SpeakerEngine::Accurate, || {
            gpu::judge("GTX 1080", (6, 1), 0)
        });
        assert_eq!(old.engine, SpeakerEngine::Fast);
        assert!(old
            .fallback
            .unwrap()
            .contains("older than the RTX 20 series"));
    }

    #[test]
    fn a_failing_graphics_card_engine_is_an_error_not_a_panic() {
        let missing = std::env::temp_dir().join("meetily-no-accurate-models");
        let _ = std::fs::create_dir_all(&missing);
        let error = run_accurate(Ok(missing), &[0.0; 16_000]).unwrap_err();
        assert!(!error.to_string().is_empty());
        assert!(run_accurate(Err(anyhow!("no folder")), &[]).is_err());
    }
}
