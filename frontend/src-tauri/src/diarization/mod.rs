//! Speaker diarization: finding who spoke when, so transcript rows can be
//! labelled "Speaker 1", "Speaker 2", ...
//!
//! Two engines, both offline:
//! - [`fast`] (polyvoice, the default): about a minute per hour of audio on
//!   the processor, bundled models.
//! - [`accurate`] (speakrs): fewer mistakes, but only on a graphics chip
//!   ([`device`]): an Nvidia RTX card through CUDA, or any DirectX 12 chip on
//!   Windows through DirectML ([`directml`], models downloaded on first use by
//!   [`directml_models`]). If it cannot run or fails, the job falls back to
//!   Fast and says so, so a transcript is never lost to it.
//!
//! The pure parts live in [`turns`] (numbering, logging), [`choose`] and the
//! device pickers; how turns shape the pieces sent to the speech model is in
//! `memo_core::speakers`.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Result};
use log::warn;
use memo_core::speakers::SpeakerTurn;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, Runtime};
use tokio_util::sync::CancellationToken;

pub mod accurate;
pub mod commands;
pub mod device;
pub mod directml;
pub mod directml_models;
pub mod fast;
pub mod gpu;
pub mod turns;

pub use turns::{count_speakers, describe_turns, to_turns};

use accurate::Device;
use device::Accelerator;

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
        SpeakerEngine::Accurate => "Finding who spoke when (graphics chip)...",
    }
}

/// Which engine actually runs, where, and why it is not the one asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub engine: SpeakerEngine,
    /// Set exactly when Accurate runs.
    pub accelerator: Option<Accelerator>,
    pub fallback: Option<String>,
}

/// Decides which engine runs. `accelerator` is only looked at for Accurate.
pub fn choose(
    wanted: SpeakerEngine,
    accelerator: impl FnOnce() -> Result<Accelerator, String>,
) -> Choice {
    let fast = |fallback| Choice {
        engine: SpeakerEngine::Fast,
        accelerator: None,
        fallback,
    };
    match wanted {
        SpeakerEngine::Fast => fast(None),
        SpeakerEngine::Accurate => match accelerator() {
            Ok(found) => Choice {
                engine: SpeakerEngine::Accurate,
                accelerator: Some(found),
                fallback: None,
            },
            Err(why) => fast(Some(format!(
                "Accurate needs a graphics chip ({why}), so Fast was used."
            ))),
        },
    }
}

/// The warning when Accurate was chosen but failed while running.
pub fn failure_message(accelerator: &Accelerator, error: &str) -> String {
    let place = match accelerator {
        Accelerator::Cuda { .. } => "the graphics card".to_string(),
        Accelerator::DirectMl { name, .. } => format!("your {name} (DirectML)"),
    };
    format!("Accurate speaker labels failed on {place}, so Fast was used. {error}")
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

/// Folder of the DirectML models: below the app's models folder, like the
/// other downloaded models.
pub fn directml_models_dir<R: Runtime>(app: &AppHandle<R>) -> Result<PathBuf> {
    let data = app
        .path()
        .app_data_dir()
        .map_err(|e| anyhow!("No app data folder for the speaker models: {}", e))?;
    Ok(directml_models::models_dir(&data.join("models")))
}

/// The models and device for Accurate, downloading the DirectML models first
/// if they are missing. `report` gets progress lines for the person.
async fn prepare_accurate<R: Runtime>(
    app: &AppHandle<R>,
    accelerator: &Accelerator,
    report: &(dyn Fn(&str) + Send + Sync),
) -> Result<(PathBuf, Device), String> {
    match accelerator {
        Accelerator::Cuda { .. } => resource_dir(app, accurate::MODELS_RESOURCE_DIR)
            .map(|dir| (dir, Device::Cuda))
            .map_err(|e| e.to_string()),
        Accelerator::DirectMl { adapter, .. } => {
            crate::onnx_runtime::environment().map_err(|e| e.to_string())?;
            let dir = directml_models_dir(app).map_err(|e| e.to_string())?;
            download_directml_models(&dir, report).await.map_err(|e| {
                format!("The speaker models for DirectML could not be downloaded: {e}")
            })?;
            Ok((dir, Device::DirectMl { adapter: *adapter }))
        }
    }
}

async fn download_directml_models(
    dir: &Path,
    report: &(dyn Fn(&str) + Send + Sync),
) -> Result<(), directml_models::DownloadError> {
    if directml_models::missing_bytes(dir) == 0 {
        return Ok(());
    }
    let size_mb = directml_models::total_bytes() / (1024 * 1024);
    let client = reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(|e| directml_models::DownloadError::Network {
            filename: "speaker models".to_string(),
            message: e.to_string(),
        })?;
    let mut on_progress = |percent: u8| {
        report(&format!(
            "Downloading the Accurate speaker models ({size_mb} MB, first use only): {percent}%"
        ))
    };
    directml_models::ensure(&client, dir, &CancellationToken::new(), &mut on_progress).await
}

/// Finds who spoke when, with `wanted` if it can run here. Failure is not
/// fatal for a transcription job: the caller gets the error and carries on
/// without labels. `report` gets progress lines (model download) for the
/// person.
pub async fn find_speakers<R: Runtime>(
    app: &AppHandle<R>,
    audio: Vec<f32>,
    wanted: SpeakerEngine,
    report: &(dyn Fn(&str) + Send + Sync),
) -> SpeakerSearch {
    let fast_dir = resource_dir(app, fast::MODELS_RESOURCE_DIR);
    let choice =
        tokio::task::spawn_blocking(move || choose(wanted, || device::accelerator().clone()))
            .await
            .unwrap_or_else(|e| Choice {
                engine: SpeakerEngine::Fast,
                accelerator: None,
                fallback: Some(format!(
                    "The graphics chip could not be checked ({e}), so Fast was used."
                )),
            });
    let accurate = match &choice.accelerator {
        Some(accelerator) => Some((
            accelerator.clone(),
            prepare_accurate(app, accelerator, report).await,
        )),
        None => None,
    };
    if accurate.is_some() {
        report(speakers_message(SpeakerEngine::Accurate));
    }
    let joined = tokio::task::spawn_blocking(move || {
        let mut fallback = choice.fallback;
        if let Some((accelerator, prepared)) = accurate {
            let ran = prepared.and_then(|(dir, device)| {
                run_accurate(&dir, &audio, device).map_err(|e| e.to_string())
            });
            match ran {
                Ok(turns) => {
                    return SpeakerSearch {
                        turns: Ok(turns),
                        audio,
                        fallback: None,
                    }
                }
                Err(e) => {
                    warn!(
                        "Accurate speaker labels failed on {}, using Fast: {}",
                        accelerator.describe(),
                        e
                    );
                    fallback = Some(failure_message(&accelerator, &e));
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

/// Runs Accurate, turning a panic in the GPU bindings into an error so Fast
/// can take over.
fn run_accurate(dir: &Path, audio: &[f32], device: Device) -> Result<Vec<SpeakerTurn>> {
    catch_unwind(AssertUnwindSafe(|| accurate::diarize(dir, audio, device)))
        .unwrap_or_else(|_| Err(anyhow!("the graphics engine stopped unexpectedly")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cuda() -> Result<Accelerator, String> {
        Ok(Accelerator::Cuda {
            name: "NVIDIA GeForce RTX 5080".to_string(),
        })
    }

    fn intel() -> Accelerator {
        Accelerator::DirectMl {
            adapter: 0,
            name: "Intel(R) Graphics".to_string(),
        }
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
    fn fast_never_asks_for_the_graphics_chip() {
        let choice = choose(SpeakerEngine::Fast, || panic!("not asked"));
        assert_eq!(
            choice,
            Choice {
                engine: SpeakerEngine::Fast,
                accelerator: None,
                fallback: None
            }
        );
    }

    #[test]
    fn accurate_runs_on_the_chosen_device() {
        let on_cuda = choose(SpeakerEngine::Accurate, cuda);
        assert_eq!(on_cuda.engine, SpeakerEngine::Accurate);
        assert_eq!(on_cuda.accelerator, cuda().ok());
        assert_eq!(on_cuda.fallback, None);
        let on_intel = choose(SpeakerEngine::Accurate, || Ok(intel()));
        assert_eq!(on_intel.accelerator, Some(intel()));
    }

    #[test]
    fn accurate_without_a_chip_falls_back_to_fast_with_the_reason() {
        let choice = choose(SpeakerEngine::Accurate, || {
            Err("no Nvidia graphics card found; no DirectX 12 graphics chip found".to_string())
        });
        assert_eq!(choice.engine, SpeakerEngine::Fast);
        assert_eq!(choice.accelerator, None);
        assert_eq!(
            choice.fallback.as_deref(),
            Some("Accurate needs a graphics chip (no Nvidia graphics card found; no DirectX 12 graphics chip found), so Fast was used.")
        );
    }

    #[test]
    fn a_failure_names_the_chip_it_ran_on() {
        assert_eq!(
            failure_message(&intel(), "DirectML device removed"),
            "Accurate speaker labels failed on your Intel(R) Graphics (DirectML), so Fast was used. DirectML device removed"
        );
        assert!(failure_message(&cuda().unwrap(), "x").contains("on the graphics card"));
    }

    #[test]
    fn a_failing_graphics_engine_is_an_error_not_a_panic() {
        let missing = std::env::temp_dir().join("meetily-no-accurate-models");
        let _ = std::fs::create_dir_all(&missing);
        for device in [Device::Cuda, Device::DirectMl { adapter: 0 }] {
            let error = run_accurate(&missing, &[0.0; 16_000], device).unwrap_err();
            assert!(!error.to_string().is_empty());
        }
    }
}
