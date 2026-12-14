//! Where the Accurate speaker engine runs: an Nvidia RTX card through CUDA
//! when one is ready (fastest), otherwise any DirectX 12 graphics chip through
//! DirectML (Windows), otherwise nowhere (Fast is used instead).
//!
//! `MEETILY_ACCURATE_DEVICE` overrides the choice for testing: `cuda`,
//! `directml` (best DirectML chip, even with an RTX card), or `directml:N`
//! (DXGI adapter N).

use std::sync::OnceLock;

use serde::Serialize;

use super::directml::{self, Adapter};
use super::gpu::{self, GpuStatus};

/// Name of the environment variable that overrides the choice.
pub const OVERRIDE_VAR: &str = "MEETILY_ACCURATE_DEVICE";

/// The device the Accurate engine runs on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Accelerator {
    /// The first Nvidia card, with speakrs's own CUDA kernels.
    #[serde(rename_all = "camelCase")]
    Cuda { name: String },
    /// A DirectX 12 chip through ONNX Runtime's DirectML provider.
    #[serde(rename = "directml", rename_all = "camelCase")]
    DirectMl { adapter: u32, name: String },
}

impl Accelerator {
    /// One line for the person choosing an engine.
    pub fn note(&self) -> String {
        match self {
            Accelerator::Cuda { name } => format!("Uses your {name}"),
            Accelerator::DirectMl { name, .. } => format!("Uses your {name} (DirectML)"),
        }
    }

    /// For the log.
    pub fn describe(&self) -> String {
        match self {
            Accelerator::Cuda { name } => format!("{name} (CUDA)"),
            Accelerator::DirectMl { adapter, name } => {
                format!("{name} (DirectML, adapter {adapter})")
            }
        }
    }
}

/// What the override variable asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Wanted {
    #[default]
    Auto,
    Cuda,
    /// DirectML, on this adapter or the best one.
    DirectMl(Option<u32>),
}

impl Wanted {
    /// Reads the override; anything unknown means the normal choice.
    pub fn parse(value: Option<&str>) -> Self {
        let value = value.unwrap_or("").trim().to_ascii_lowercase();
        match value.as_str() {
            "cuda" => Wanted::Cuda,
            "directml" => Wanted::DirectMl(None),
            other => match other.strip_prefix("directml:").map(str::parse::<u32>) {
                Some(Ok(index)) => Wanted::DirectMl(Some(index)),
                _ => Wanted::Auto,
            },
        }
    }
}

/// Picks the device, or says why there is none.
pub fn pick(
    nvidia: &GpuStatus,
    adapters: &Result<Vec<Adapter>, String>,
    wanted: Wanted,
) -> Result<Accelerator, String> {
    let cuda = || match nvidia {
        GpuStatus::Ready { name, .. } => Some(Accelerator::Cuda { name: name.clone() }),
        _ => None,
    };
    let directml = |index: Option<u32>| -> Result<Accelerator, String> {
        let adapters = adapters.as_ref().map_err(Clone::clone)?;
        let chosen = match index {
            Some(index) => directml::by_index(adapters, index)
                .ok_or_else(|| format!("graphics adapter {index} cannot run DirectML"))?,
            None => directml::choose(adapters)
                .ok_or_else(|| "no DirectX 12 graphics chip found".to_string())?,
        };
        Ok(Accelerator::DirectMl {
            adapter: chosen.index,
            name: chosen.name.clone(),
        })
    };
    match wanted {
        Wanted::Cuda => cuda().ok_or_else(|| nvidia.describe()),
        Wanted::DirectMl(index) => directml(index),
        Wanted::Auto => match cuda() {
            Some(found) => Ok(found),
            None => directml(None).map_err(|why| format!("{}; {}", nvidia.describe(), why)),
        },
    }
}

/// The device of this machine, decided once per session. Blocking the first
/// time (asks the Nvidia driver and DXGI): call from a blocking task.
pub fn accelerator() -> &'static Result<Accelerator, String> {
    static CHOSEN: OnceLock<Result<Accelerator, String>> = OnceLock::new();
    CHOSEN.get_or_init(|| {
        let wanted = Wanted::parse(std::env::var(OVERRIDE_VAR).ok().as_deref());
        let chosen = pick(gpu::status(), directml::adapters(), wanted);
        match &chosen {
            Ok(device) => log::info!(
                "Accurate speaker labels run on {} ({:?})",
                device.describe(),
                wanted
            ),
            Err(why) => log::info!("Accurate speaker labels are unavailable: {why}"),
        }
        chosen
    })
}

/// The line shown under a greyed-out Accurate choice.
pub const UNAVAILABLE_NOTE: &str =
    "Needs a graphics chip: an Nvidia RTX card, or any DirectX 12 chip on Windows";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diarization::directml::tests::{adapter, intel_only};

    fn rtx() -> GpuStatus {
        gpu::judge("NVIDIA GeForce RTX 5090 Laptop GPU", (12, 0), 24 << 30)
    }

    fn with_rtx() -> Result<Vec<Adapter>, String> {
        Ok(vec![
            adapter(0, "Intel(R) Graphics", 0x8086, 128),
            adapter(1, "NVIDIA GeForce RTX 5090 Laptop GPU", 0x10de, 24_000),
        ])
    }

    #[test]
    fn a_ready_rtx_card_runs_cuda() {
        assert_eq!(
            pick(&rtx(), &with_rtx(), Wanted::Auto),
            Ok(Accelerator::Cuda {
                name: "NVIDIA GeForce RTX 5090 Laptop GPU".to_string()
            })
        );
    }

    #[test]
    fn without_cuda_directml_takes_the_integrated_chip() {
        let chosen = pick(&GpuStatus::NoCard, &Ok(intel_only()), Wanted::Auto).unwrap();
        assert_eq!(
            chosen,
            Accelerator::DirectMl {
                adapter: 0,
                name: "Intel(R) Graphics".to_string()
            }
        );
        assert_eq!(chosen.note(), "Uses your Intel(R) Graphics (DirectML)");
    }

    #[test]
    fn an_old_or_failing_nvidia_card_still_gets_directml() {
        let gtx = gpu::judge("GeForce GTX 1080", (6, 1), 8 << 30);
        let adapters = Ok(vec![adapter(0, "NVIDIA GeForce GTX 1080", 0x10de, 8_192)]);
        assert_eq!(
            pick(&gtx, &adapters, Wanted::Auto).unwrap(),
            Accelerator::DirectMl {
                adapter: 0,
                name: "NVIDIA GeForce GTX 1080".to_string()
            }
        );
    }

    #[test]
    fn nothing_usable_explains_both_reasons() {
        let runner = Ok(vec![adapter(0, "Microsoft Hyper-V Video", 0x1414, 0)]);
        assert_eq!(
            pick(&GpuStatus::NoCard, &runner, Wanted::Auto),
            Err("no Nvidia graphics card found; no DirectX 12 graphics chip found".to_string())
        );
        assert_eq!(
            pick(
                &GpuStatus::NoCard,
                &Err("DirectML needs Windows".into()),
                Wanted::Auto
            ),
            Err("no Nvidia graphics card found; DirectML needs Windows".to_string())
        );
    }

    #[test]
    fn the_override_can_force_directml_beside_an_rtx_card() {
        assert_eq!(
            pick(&rtx(), &with_rtx(), Wanted::DirectMl(Some(0))),
            Ok(Accelerator::DirectMl {
                adapter: 0,
                name: "Intel(R) Graphics".to_string()
            })
        );
        assert_eq!(
            pick(&rtx(), &with_rtx(), Wanted::DirectMl(None)).unwrap(),
            Accelerator::DirectMl {
                adapter: 1,
                name: "NVIDIA GeForce RTX 5090 Laptop GPU".to_string()
            }
        );
        assert!(pick(&rtx(), &with_rtx(), Wanted::DirectMl(Some(9))).is_err());
        assert_eq!(
            pick(&GpuStatus::NoCard, &with_rtx(), Wanted::Cuda),
            Err("no Nvidia graphics card found".to_string())
        );
    }

    #[test]
    fn the_override_is_read_leniently() {
        assert_eq!(Wanted::parse(None), Wanted::Auto);
        assert_eq!(Wanted::parse(Some("")), Wanted::Auto);
        assert_eq!(Wanted::parse(Some(" CUDA ")), Wanted::Cuda);
        assert_eq!(Wanted::parse(Some("directml")), Wanted::DirectMl(None));
        assert_eq!(Wanted::parse(Some("DirectML:2")), Wanted::DirectMl(Some(2)));
        assert_eq!(Wanted::parse(Some("directml:x")), Wanted::Auto);
        assert_eq!(Wanted::parse(Some("vulkan")), Wanted::Auto);
    }

    #[test]
    fn the_device_reaches_the_page_as_tagged_json() {
        assert_eq!(
            serde_json::to_value(Accelerator::DirectMl {
                adapter: 0,
                name: "Intel(R) Graphics".into()
            })
            .unwrap(),
            serde_json::json!({ "kind": "directml", "adapter": 0, "name": "Intel(R) Graphics" })
        );
        assert_eq!(
            serde_json::to_value(Accelerator::Cuda { name: "RTX".into() }).unwrap(),
            serde_json::json!({ "kind": "cuda", "name": "RTX" })
        );
    }
}
