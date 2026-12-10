//! Is there an Nvidia graphics card the Accurate speaker engine can use?
//!
//! Asked once, through the Nvidia driver alone (`nvcuda.dll` on Windows,
//! `libcuda.so` on Linux), which is loaded at run time: a machine without it
//! simply has no card. The answer is kept for the rest of the session.

use std::sync::OnceLock;

use log::{info, warn};
use serde::Serialize;

/// Oldest card generation speakrs has kernels for: compute capability 7.5,
/// the RTX 20 series (and GTX 16 series and T4) onwards.
pub const MIN_CAPABILITY: (i32, i32) = (7, 5);

/// What the driver says about the first Nvidia card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum GpuStatus {
    /// A card that can run the Accurate engine.
    #[serde(rename_all = "camelCase")]
    Ready {
        name: String,
        capability: String,
        memory_mb: u64,
    },
    /// An Nvidia card older than the RTX 20 series.
    #[serde(rename_all = "camelCase")]
    TooOld { name: String, capability: String },
    /// No Nvidia driver, or the driver sees no card.
    NoCard,
    /// The driver is there but could not be asked.
    Failed { reason: String },
}

impl GpuStatus {
    pub fn is_ready(&self) -> bool {
        matches!(self, GpuStatus::Ready { .. })
    }

    /// One line for the person choosing an engine.
    pub fn note(&self) -> String {
        match self {
            GpuStatus::Ready { name, .. } => format!("Uses your {}", name),
            GpuStatus::TooOld { name, .. } => format!(
                "Needs an Nvidia RTX 20 series or newer graphics card (found {})",
                name
            ),
            GpuStatus::NoCard => "Needs an Nvidia RTX graphics card".to_string(),
            GpuStatus::Failed { .. } => {
                "Needs an Nvidia RTX graphics card (the Nvidia driver did not answer)".to_string()
            }
        }
    }

    /// One line for the log and for the warning when Fast is used instead.
    pub fn describe(&self) -> String {
        match self {
            GpuStatus::Ready {
                name,
                capability,
                memory_mb,
            } => format!("{} (compute {}, {} MB)", name, capability, memory_mb),
            GpuStatus::TooOld { name, capability } => format!(
                "{} (compute {}) is older than the RTX 20 series",
                name, capability
            ),
            GpuStatus::NoCard => "no Nvidia graphics card found".to_string(),
            GpuStatus::Failed { reason } => format!("the Nvidia driver failed: {}", reason),
        }
    }
}

/// The status for a card the driver described.
pub fn judge(name: &str, capability: (i32, i32), memory_bytes: usize) -> GpuStatus {
    let name = name.trim().to_string();
    let text = format!("{}.{}", capability.0, capability.1);
    if capability >= MIN_CAPABILITY {
        GpuStatus::Ready {
            name,
            capability: text,
            memory_mb: (memory_bytes / (1024 * 1024)) as u64,
        }
    } else {
        GpuStatus::TooOld {
            name,
            capability: text,
        }
    }
}

/// The card of this machine, asked once. Blocking the first time (loading the
/// driver can take a moment): call from a blocking task.
pub fn status() -> &'static GpuStatus {
    static STATUS: OnceLock<GpuStatus> = OnceLock::new();
    STATUS.get_or_init(|| {
        let status = detect();
        match &status {
            GpuStatus::Failed { .. } => {
                warn!("Graphics card for speaker labels: {}", status.describe())
            }
            _ => info!("Graphics card for speaker labels: {}", status.describe()),
        }
        status
    })
}

/// Asks the driver, turning a panic inside the driver bindings (a symbol an
/// old driver lacks) into [`GpuStatus::Failed`].
fn detect() -> GpuStatus {
    std::panic::catch_unwind(probe).unwrap_or_else(|_| GpuStatus::Failed {
        reason: "the driver could not be queried".to_string(),
    })
}

fn probe() -> GpuStatus {
    use cudakit::cudarc::driver::sys::{is_culib_present, CUresult};
    use cudakit::cudarc::driver::{CudaContext, DriverError};

    // SAFETY: only checks whether the driver library can be opened.
    if !unsafe { is_culib_present() } {
        return GpuStatus::NoCard;
    }
    let failed = |e: DriverError| GpuStatus::Failed {
        reason: format!("{:?}", e),
    };
    match CudaContext::device_count() {
        Ok(count) if count > 0 => {}
        Ok(_) | Err(DriverError(CUresult::CUDA_ERROR_NO_DEVICE)) => return GpuStatus::NoCard,
        Err(e) => return failed(e),
    }
    let context = match CudaContext::new(0) {
        Ok(context) => context,
        Err(e) => return failed(e),
    };
    let name = context
        .name()
        .unwrap_or_else(|_| "Nvidia graphics card".to_string());
    let capability = match context.compute_capability() {
        Ok(capability) => capability,
        Err(e) => return failed(e),
    };
    let memory = context.total_mem().unwrap_or(0);
    judge(&name, capability, memory)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rtx_20_series_and_newer_are_ready() {
        let rtx50 = judge(
            " NVIDIA GeForce RTX 5080 ",
            (12, 0),
            16 * 1024 * 1024 * 1024,
        );
        assert_eq!(
            rtx50,
            GpuStatus::Ready {
                name: "NVIDIA GeForce RTX 5080".to_string(),
                capability: "12.0".to_string(),
                memory_mb: 16_384,
            }
        );
        assert!(rtx50.is_ready());
        assert_eq!(rtx50.note(), "Uses your NVIDIA GeForce RTX 5080");
        assert!(judge("RTX 2060", (7, 5), 0).is_ready());
        assert!(judge("RTX 4070", (8, 9), 0).is_ready());
    }

    #[test]
    fn older_cards_and_no_card_are_not_ready() {
        let gtx1080 = judge("GeForce GTX 1080", (6, 1), 8 << 30);
        assert!(!gtx1080.is_ready());
        assert_eq!(
            gtx1080.note(),
            "Needs an Nvidia RTX 20 series or newer graphics card (found GeForce GTX 1080)"
        );
        assert!(!judge("Tesla V100", (7, 0), 0).is_ready());
        assert!(!GpuStatus::NoCard.is_ready());
        assert_eq!(
            GpuStatus::NoCard.note(),
            "Needs an Nvidia RTX graphics card"
        );
    }

    #[test]
    fn the_status_reaches_the_page_as_tagged_json() {
        let json = serde_json::to_value(judge("RTX 3060", (8, 6), 12 << 30)).unwrap();
        assert_eq!(
            json,
            serde_json::json!({ "state": "ready", "name": "RTX 3060", "capability": "8.6", "memoryMb": 12288 })
        );
        assert_eq!(
            serde_json::to_value(GpuStatus::NoCard).unwrap(),
            serde_json::json!({ "state": "noCard" })
        );
    }

    #[test]
    fn a_machine_without_the_driver_has_no_card() {
        // The build machines have no Nvidia driver; with one, this is Ready
        // or TooOld instead, never a panic.
        let status = status();
        if std::env::var("MEETILY_EXPECT_NVIDIA").is_err() {
            assert_eq!(status, &GpuStatus::NoCard);
        }
    }
}
