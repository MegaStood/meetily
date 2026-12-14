//! The app's one ONNX Runtime environment.
//!
//! `ort` allows one environment per process, and every session (Parakeet,
//! Silero VAD, and on Windows the Accurate speaker engine on DirectML) is
//! built in it. On Windows it comes from the bundled `onnxruntime.dll` (the
//! DirectML build), loaded at start-up with [`init_from_library`]; elsewhere
//! `ort` links its own runtime and the environment is made on first use.
//!
//! A failure is kept and returned to every caller, so a missing or broken
//! runtime turns into a readable error instead of a crash.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::OnceLock;

use ort::environment::{Environment, EnvironmentBuilder};

static ENVIRONMENT: OnceLock<Result<Environment, String>> = OnceLock::new();

/// Creates the environment from the ONNX Runtime library at `library` (the
/// bundled DLL on Windows). Call once at start-up, before any model loads; a
/// later call returns the first result.
#[cfg(target_os = "windows")]
pub fn init_from_library(library: &std::path::Path) -> Result<Environment, String> {
    ENVIRONMENT
        .get_or_init(|| {
            let result = build(|| {
                ort::init_from(library).map_err(|error| {
                    format!(
                        "Failed to load ONNX Runtime from {}: {}",
                        library.display(),
                        error
                    )
                })
            });
            log_result(&result, &library.display().to_string());
            result
        })
        .clone()
}

/// Records why the bundled runtime could not even be located, so callers get
/// that reason instead of a second attempt.
#[cfg(target_os = "windows")]
pub fn record_missing_library(reason: String) {
    log::error!("{reason}");
    let _ = ENVIRONMENT.set(Err(reason));
}

/// The environment, created on first use where `ort` links its own runtime.
pub fn environment() -> anyhow::Result<Environment> {
    ENVIRONMENT
        .get_or_init(|| {
            let result = build(|| Ok(ort::init()));
            log_result(&result, "the linked ONNX Runtime");
            result
        })
        .clone()
        .map_err(|error| anyhow::anyhow!("{error}"))
}

fn build(
    builder: impl FnOnce() -> Result<EnvironmentBuilder, String>,
) -> Result<Environment, String> {
    let environment = catch_panic(|| {
        builder()?
            .with_name("meetily")
            .with_telemetry(false)
            .build()
            .map_err(|error| error.to_string())
    })?;
    share_with_speaker_engine(&environment);
    Ok(environment)
}

/// The Accurate speaker engine (speakrs) builds its DirectML sessions in the
/// app's environment rather than trying to make a second one.
fn share_with_speaker_engine(environment: &Environment) {
    #[cfg(target_os = "windows")]
    if speakrs::inference::use_ort_environment(environment.clone()).is_err() {
        log::warn!("The speaker engine already had an ONNX Runtime environment");
    }
    #[cfg(not(target_os = "windows"))]
    let _ = environment;
}

fn log_result(result: &Result<Environment, String>, source: &str) {
    match result {
        Ok(_) => log::info!("Initialized ONNX Runtime from {source}"),
        Err(error) => log::error!("ONNX Runtime is unavailable: {error}"),
    }
}

/// Runs `init`, turning a panic inside the runtime loader into an error.
pub(crate) fn catch_panic<T, F>(init: F) -> Result<T, String>
where
    F: FnOnce() -> Result<T, String>,
{
    match catch_unwind(AssertUnwindSafe(init)) {
        Ok(result) => result,
        Err(payload) => {
            let message = payload
                .downcast_ref::<&str>()
                .copied()
                .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
                .unwrap_or("unknown panic");
            Err(format!("ONNX Runtime initialization panicked: {message}"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catch_panic_converts_errors_and_panics() {
        assert_eq!(catch_panic(|| Ok::<_, String>(7)), Ok(7));
        assert_eq!(
            catch_panic(|| Err::<(), _>("initializer error".to_string())),
            Err("initializer error".to_string())
        );
        let error = catch_panic(|| -> Result<(), String> {
            panic!("synthetic loader panic");
        })
        .unwrap_err();
        assert!(error.contains("synthetic loader panic"), "{error}");
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn the_environment_is_made_once_and_shared() {
        let first = environment().expect("linked ONNX Runtime");
        let second = environment().expect("the same environment again");
        assert!(std::ptr::eq(
            ort::AsPointer::ptr(&first),
            ort::AsPointer::ptr(&second)
        ));
    }
}
