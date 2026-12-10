//! Tauri commands for the Qwen3-ASR models, and the state they share with the
//! batch jobs: the models folder, the engine and the running downloads.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use serde::Serialize;
use tauri::{command, AppHandle, Emitter, Manager, Runtime};
use tokio_util::sync::CancellationToken;

use super::catalog::{self, ModelSpec};
use super::download::{fetch_model, DownloadError, Progress, ProgressMeter};
use super::engine::{remove_leftover_audio, QwenAsrEngine};
use super::link::{HelperLauncher, HelperLink, LinkError, ProcessLauncher};
use super::store::{self, ModelStatus};

const PROGRESS_EVENT: &str = "qwen-asr-model-download-progress";
const COMPLETE_EVENT: &str = "qwen-asr-model-download-complete";
const ERROR_EVENT: &str = "qwen-asr-model-download-error";

/// What the commands and the batch jobs share.
pub(crate) struct Shared {
    pub models_dir: PathBuf,
    pub engine: Arc<QwenAsrEngine>,
}

static SHARED: OnceLock<Shared> = OnceLock::new();

/// A download in progress: how to stop it and how far it is.
struct ActiveDownload {
    cancel: CancellationToken,
    percent: Arc<AtomicU8>,
}

static DOWNLOADS: Mutex<Option<HashMap<String, ActiveDownload>>> = Mutex::new(None);

fn with_downloads<T>(action: impl FnOnce(&mut HashMap<String, ActiveDownload>) -> T) -> T {
    let mut guard = DOWNLOADS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    action(guard.get_or_insert_with(HashMap::new))
}

/// Finds the helper only when it is first needed: looking for it costs a few
/// file system calls and can fail, which must not disturb app start.
struct BundledHelper;

#[async_trait]
impl HelperLauncher for BundledHelper {
    async fn launch(&self) -> Result<Box<dyn HelperLink>, LinkError> {
        let binary =
            crate::summary::summary_engine::sidecar::SidecarManager::resolve_helper_binary()
                .map_err(|error| LinkError::Launch(error.to_string()))?;
        ProcessLauncher::new(binary).launch().await
    }
}

/// Sets the folders of the engine. Called once during app setup.
pub fn initialize<R: Runtime>(app: &AppHandle<R>) {
    let models_dir = match app.path().app_data_dir() {
        Ok(dir) => dir.join("models"),
        Err(error) => {
            log::error!("Qwen3-ASR: no app data folder, the engine stays off: {error}");
            return;
        }
    };
    let scratch_dir = app
        .path()
        .app_cache_dir()
        .unwrap_or_else(|_| models_dir.clone())
        .join("qwen-asr-audio");
    remove_leftover_audio(&scratch_dir);

    let engine = Arc::new(QwenAsrEngine::new(Arc::new(BundledHelper), scratch_dir));
    if SHARED.set(Shared { models_dir, engine }).is_ok() {
        log::info!("Qwen3-ASR engine ready (models are downloaded on first use)");
    }
}

pub(crate) fn shared() -> Result<&'static Shared, String> {
    SHARED
        .get()
        .ok_or_else(|| "The Qwen3-ASR engine is not initialized".to_string())
}

/// Stops the helper after a job, which frees the model's memory.
pub(crate) async fn unload() {
    if let Some(shared) = SHARED.get() {
        shared.engine.unload().await;
    }
}

/// A model as the frontend lists it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ModelInfo {
    pub name: String,
    pub path: PathBuf,
    pub size_mb: u32,
    pub status: ModelStatus,
    pub description: String,
}

fn model_info(shared: &Shared, spec: &ModelSpec) -> ModelInfo {
    let downloading = with_downloads(|downloads| {
        downloads
            .get(spec.name)
            .map(|active| active.percent.load(Ordering::Relaxed))
    });
    ModelInfo {
        name: spec.name.to_string(),
        path: store::model_dir(&shared.models_dir, spec),
        size_mb: spec.size_mb(),
        status: match downloading {
            Some(progress) => ModelStatus::Downloading { progress },
            None => store::status(&shared.models_dir, spec),
        },
        description: spec.description.to_string(),
    }
}

fn spec_named(model_name: &str) -> Result<&'static ModelSpec, String> {
    catalog::find(model_name).ok_or_else(|| format!("Unknown Qwen3-ASR model: {model_name}"))
}

#[command]
pub async fn qwen_asr_get_available_models() -> Result<Vec<ModelInfo>, String> {
    let shared = shared()?;
    Ok(catalog::all()
        .iter()
        .map(|spec| model_info(shared, spec))
        .collect())
}

/// The event payload of a progress report, in the shape of the other engines.
fn progress_payload(model_name: &str, progress: &Progress, status: &str) -> serde_json::Value {
    const MB: f64 = 1024.0 * 1024.0;
    serde_json::json!({
        "modelName": model_name,
        "progress": progress.percent(),
        "downloaded_bytes": progress.downloaded_bytes,
        "total_bytes": progress.total_bytes,
        "downloaded_mb": progress.downloaded_bytes as f64 / MB,
        "total_mb": progress.total_bytes as f64 / MB,
        "speed_mbps": progress.speed_mbps,
        "status": status,
    })
}

fn emit<R: Runtime>(app: &AppHandle<R>, event: &str, payload: serde_json::Value) {
    if let Err(error) = app.emit(event, payload) {
        log::error!("Failed to emit {event}: {error}");
    }
}

/// Downloads a model, or continues an interrupted download. Progress, the end
/// and errors are also sent as events, for dialogs that did not start it.
#[command]
pub async fn qwen_asr_download_model<R: Runtime>(
    app_handle: AppHandle<R>,
    model_name: String,
) -> Result<(), String> {
    let shared = shared()?;
    let spec = spec_named(&model_name)?;

    let cancel = CancellationToken::new();
    let percent = Arc::new(AtomicU8::new(0));
    let reserved = with_downloads(|downloads| {
        if downloads.contains_key(spec.name) {
            return false;
        }
        downloads.insert(
            spec.name.to_string(),
            ActiveDownload {
                cancel: cancel.clone(),
                percent: Arc::clone(&percent),
            },
        );
        true
    });
    if !reserved {
        return Err(format!("{model_name} is already being downloaded"));
    }

    let client = reqwest::Client::builder()
        .user_agent(concat!("Meetily/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(30))
        .build()
        .map_err(|error| format!("Failed to create HTTP client: {error}"));

    let result = match client {
        Err(message) => Err(message),
        Ok(client) => {
            let mut meter = ProgressMeter::new(spec.total_bytes());
            let mut report = {
                let app_handle = app_handle.clone();
                let model_name = model_name.clone();
                let percent = Arc::clone(&percent);
                move |downloaded: u64| {
                    if let Some(progress) = meter.update(Instant::now(), downloaded) {
                        // 100 is announced only after the files were verified.
                        let shown = Progress {
                            downloaded_bytes: progress
                                .downloaded_bytes
                                .min(progress.total_bytes.saturating_sub(1)),
                            ..progress
                        };
                        percent.store(shown.percent(), Ordering::Relaxed);
                        emit(
                            &app_handle,
                            PROGRESS_EVENT,
                            progress_payload(&model_name, &shown, "downloading"),
                        );
                    }
                }
            };
            let model_dir = store::model_dir(&shared.models_dir, spec);
            log::info!(
                "Qwen3-ASR: downloading {} to {}",
                spec.name,
                model_dir.display()
            );
            let outcome = fetch_model(
                &client,
                spec,
                &model_dir,
                &|file| spec.url(file),
                &cancel,
                &mut report,
            )
            .await;
            match outcome {
                Ok(()) => Ok(()),
                Err(DownloadError::Cancelled) => Err(String::new()),
                Err(error) => Err(error.to_string()),
            }
        }
    };

    with_downloads(|downloads| downloads.remove(spec.name));

    match result {
        Ok(()) => {
            log::info!("Qwen3-ASR: {} downloaded and verified", spec.name);
            let done = Progress {
                downloaded_bytes: spec.total_bytes(),
                total_bytes: spec.total_bytes(),
                speed_mbps: 0.0,
            };
            emit(
                &app_handle,
                PROGRESS_EVENT,
                progress_payload(&model_name, &done, "completed"),
            );
            emit(
                &app_handle,
                COMPLETE_EVENT,
                serde_json::json!({ "modelName": model_name }),
            );
            Ok(())
        }
        Err(message) if message.is_empty() => {
            log::info!("Qwen3-ASR: download of {} cancelled", spec.name);
            emit(
                &app_handle,
                PROGRESS_EVENT,
                serde_json::json!({ "modelName": model_name, "progress": 0, "status": "cancelled" }),
            );
            Ok(())
        }
        Err(message) => {
            log::error!("Qwen3-ASR: download of {} failed: {message}", spec.name);
            emit(
                &app_handle,
                ERROR_EVENT,
                serde_json::json!({ "modelName": model_name, "error": message }),
            );
            Err(format!("Failed to download the Qwen3-ASR model: {message}"))
        }
    }
}

/// Stops a running download. What arrived stays, so it can be continued.
#[command]
pub async fn qwen_asr_cancel_download(model_name: String) -> Result<(), String> {
    let spec = spec_named(&model_name)?;
    with_downloads(|downloads| {
        if let Some(active) = downloads.get(spec.name) {
            active.cancel.cancel();
        }
    });
    Ok(())
}

/// Removes a model from disk, partial downloads included.
#[command]
pub async fn qwen_asr_delete_model(model_name: String) -> Result<(), String> {
    let shared = shared()?;
    let spec = spec_named(&model_name)?;
    if with_downloads(|downloads| downloads.contains_key(spec.name)) {
        return Err(format!(
            "{model_name} is being downloaded; cancel the download first"
        ));
    }
    if crate::audio::import::is_import_in_progress()
        || crate::audio::retranscription::is_retranscription_in_progress()
    {
        return Err(
            "A transcription is running; delete the model when it has finished".to_string(),
        );
    }
    // The helper may still hold the files open.
    shared.engine.unload().await;
    store::delete(&shared.models_dir, spec)
        .map_err(|error| format!("Failed to delete the Qwen3-ASR model: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_payload_has_the_fields_the_frontend_reads() {
        let progress = Progress {
            downloaded_bytes: 1_260_372_304,
            total_bytes: 2_520_744_608,
            speed_mbps: 42.5,
        };
        let payload = progress_payload("qwen3-asr-1.7b-q8", &progress, "downloading");
        assert_eq!(payload["modelName"], "qwen3-asr-1.7b-q8");
        assert_eq!(payload["progress"], 50);
        assert_eq!(payload["downloaded_bytes"], 1_260_372_304u64);
        assert_eq!(payload["total_bytes"], 2_520_744_608u64);
        assert!((payload["total_mb"].as_f64().unwrap() - 2403.97).abs() < 0.01);
        assert_eq!(payload["speed_mbps"], 42.5);
        assert_eq!(payload["status"], "downloading");
    }

    #[test]
    fn unknown_models_are_refused_by_name() {
        assert!(spec_named(catalog::DEFAULT_MODEL).is_ok());
        let error = spec_named("../../etc").unwrap_err();
        assert!(error.contains("Unknown Qwen3-ASR model"), "{error}");
    }

    #[tokio::test]
    async fn cancelling_marks_the_running_download_and_ignores_others() {
        let cancel = CancellationToken::new();
        with_downloads(|downloads| {
            downloads.insert(
                catalog::DEFAULT_MODEL.to_string(),
                ActiveDownload {
                    cancel: cancel.clone(),
                    percent: Arc::new(AtomicU8::new(12)),
                },
            )
        });
        qwen_asr_cancel_download(catalog::DEFAULT_MODEL.to_string())
            .await
            .unwrap();
        assert!(cancel.is_cancelled());
        with_downloads(|downloads| downloads.remove(catalog::DEFAULT_MODEL));

        // Nothing running: still fine. Unknown name: refused.
        qwen_asr_cancel_download(catalog::DEFAULT_MODEL.to_string())
            .await
            .unwrap();
        assert!(qwen_asr_cancel_download("nope".to_string()).await.is_err());
    }
}
