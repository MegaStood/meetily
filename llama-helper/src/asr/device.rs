//! Which graphics chip (or the processor) runs Qwen3-ASR.
//!
//! The rule itself lives in the `asr-device` crate, shared with Whisper in the
//! app. This module turns llama.cpp's device list into that crate's terms and
//! its answer into the settings llama.cpp and the audio encoder take.

use super::c_env;
use asr_device::{choose_with, describe_list, AutoRule, Choice, GpuDevice, GpuKind, Preference};
use llama_cpp_2::{list_llama_ggml_backend_devices, LlamaBackendDevice, LlamaBackendDeviceType};

/// Asks llama.cpp to put every layer on the chosen chip.
pub const ALL_GPU_LAYERS: u32 = 999;

/// Environment variable read by llama.cpp's audio encoder (`clip.cpp`) to
/// pick its device by ggml name. Without it the encoder takes the first
/// separate card, or the first integrated chip, which may not be the chip
/// the text model is on.
const ENCODER_DEVICE_ENV: &str = "MTMD_BACKEND_DEVICE";

/// The settings that follow from a [`Choice`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placement {
    pub choice: Choice,
    /// Layers of the text model on the chip (0 = all on the processor).
    pub gpu_layers: u32,
    /// ggml device indices the text model may use (empty = none).
    pub devices: Vec<usize>,
    /// ggml name of the chip for the audio encoder (`None` = processor).
    pub encoder_device: Option<String>,
}

impl Placement {
    pub fn on_gpu(&self) -> bool {
        self.encoder_device.is_some()
    }
}

/// The graphics chips in a llama.cpp device list, in its order.
pub fn graphics_chips(devices: &[LlamaBackendDevice]) -> Vec<GpuDevice> {
    devices
        .iter()
        .filter_map(|d| {
            let kind = match d.device_type {
                LlamaBackendDeviceType::Gpu => GpuKind::Discrete,
                LlamaBackendDeviceType::IntegratedGpu => GpuKind::Integrated,
                _ => return None,
            };
            Some(GpuDevice {
                index: d.index,
                name: d.name.clone(),
                description: d.description.clone(),
                kind,
                total_memory: d.memory_total as u64,
            })
        })
        .collect()
}

/// Where to run, given the chips, whether the app allows a chip at all (it
/// asks for the processor after a failed attempt on the chip), and the
/// person's preference.
pub fn placement(chips: &[GpuDevice], app_allows_gpu: bool, preference: &Preference) -> Placement {
    let preference = if app_allows_gpu {
        preference.clone()
    } else {
        Preference::Cpu
    };
    // On an Intel Core Ultra 9 275HX, Qwen3-ASR ran a 12-minute memo in
    // 202 s on the processor and 317 s on its integrated graphics, so the
    // automatic choice takes only a separate card.
    let choice = choose_with(chips, &preference, AutoRule::SeparateCardOnly);
    match choice.device() {
        Some(device) => Placement {
            gpu_layers: ALL_GPU_LAYERS,
            devices: vec![device.index],
            encoder_device: Some(device.name.clone()),
            choice,
        },
        None => Placement {
            gpu_layers: 0,
            devices: Vec::new(),
            encoder_device: None,
            choice,
        },
    }
}

/// Decides for this process and logs the decision. Also points the audio
/// encoder at the same chip as the text model.
pub fn place_for_this_process(app_allows_gpu: bool) -> Placement {
    let chips = graphics_chips(&list_llama_ggml_backend_devices());
    let placement = placement(&chips, app_allows_gpu, &Preference::from_env());
    eprintln!("🎮 Graphics chips: {}", describe_list(&chips));
    if app_allows_gpu {
        eprintln!("🎮 Speech model runs on: {}", placement.choice);
    } else {
        eprintln!("🎮 Speech model runs on: processor [the app asked for it]");
    }
    // The helper is single-threaded when it loads a model, so nothing reads
    // the environment at the same time. A ggml device name holds no NUL.
    if let Err(error) = c_env::set(ENCODER_DEVICE_ENV, placement.encoder_device.as_deref()) {
        eprintln!("⚠️ Could not point the audio encoder at the chosen chip: {error}");
    }
    placement
}

#[cfg(test)]
mod tests {
    use super::*;
    use asr_device::Reason;

    fn llama_device(
        index: usize,
        name: &str,
        description: &str,
        kind: LlamaBackendDeviceType,
        memory: usize,
    ) -> LlamaBackendDevice {
        LlamaBackendDevice {
            index,
            name: name.to_string(),
            description: description.to_string(),
            backend: if name == "CPU" { "CPU" } else { "Vulkan" }.to_string(),
            memory_total: memory,
            memory_free: memory / 2,
            device_type: kind,
        }
    }

    /// llama.cpp's list on a laptop like Richard's: the processor last.
    fn laptop() -> Vec<LlamaBackendDevice> {
        vec![
            llama_device(
                0,
                "Vulkan0",
                "Intel(R) Graphics",
                LlamaBackendDeviceType::IntegratedGpu,
                16 << 30,
            ),
            llama_device(
                1,
                "Vulkan1",
                "NVIDIA GeForce RTX 5090 Laptop GPU",
                LlamaBackendDeviceType::Gpu,
                24 << 30,
            ),
            llama_device(
                2,
                "CPU",
                "Intel(R) Core(TM) Ultra 9 275HX",
                LlamaBackendDeviceType::Cpu,
                64 << 30,
            ),
        ]
    }

    #[test]
    fn the_processor_is_not_a_graphics_chip() {
        let chips = graphics_chips(&laptop());
        assert_eq!(chips.len(), 2);
        assert_eq!(chips[0].kind, GpuKind::Integrated);
        assert_eq!(chips[1].kind, GpuKind::Discrete);
        assert_eq!(chips[1].index, 1);
    }

    #[test]
    fn model_and_encoder_go_to_the_same_separate_card() {
        let chips = graphics_chips(&laptop());
        let placed = placement(&chips, true, &Preference::Auto);
        assert_eq!(placed.gpu_layers, ALL_GPU_LAYERS);
        assert_eq!(placed.devices, vec![1]);
        assert_eq!(placed.encoder_device.as_deref(), Some("Vulkan1"));
        assert!(placed.on_gpu());
    }

    #[test]
    fn the_test_switch_can_pick_the_intel_chip() {
        let chips = graphics_chips(&laptop());
        let placed = placement(&chips, true, &Preference::parse(Some("intel")));
        assert_eq!(placed.devices, vec![0]);
        assert_eq!(placed.encoder_device.as_deref(), Some("Vulkan0"));
    }

    /// The Intel graphics (SYCL) build: ggml's SYCL backend reports every
    /// chip as a separate card and sees only Intel graphics, so the automatic
    /// rule takes the Intel chip there, which is the point of that build.
    #[test]
    fn the_sycl_build_takes_the_intel_chip_automatically() {
        let sycl_list = vec![
            llama_device(
                0,
                "SYCL0",
                "Intel(R) Graphics",
                LlamaBackendDeviceType::Gpu,
                16 << 30,
            ),
            llama_device(
                1,
                "CPU",
                "Intel(R) Core(TM) i5-1245U",
                LlamaBackendDeviceType::Cpu,
                16 << 30,
            ),
        ];
        let chips = graphics_chips(&sycl_list);
        let placed = placement(&chips, true, &Preference::Auto);
        assert_eq!(placed.devices, vec![0]);
        assert_eq!(placed.encoder_device.as_deref(), Some("SYCL0"));
        let forced_cpu = placement(&chips, true, &Preference::parse(Some("cpu")));
        assert!(!forced_cpu.on_gpu());
    }

    #[test]
    fn the_apps_processor_retry_wins_over_everything() {
        let chips = graphics_chips(&laptop());
        let placed = placement(&chips, false, &Preference::parse(Some("nvidia")));
        assert_eq!(placed.gpu_layers, 0);
        assert!(placed.devices.is_empty());
        assert_eq!(placed.encoder_device, None);
        assert!(!placed.on_gpu());
    }

    #[test]
    fn without_a_driver_everything_stays_on_the_processor() {
        let cpu_only = vec![llama_device(
            0,
            "CPU",
            "Some processor",
            LlamaBackendDeviceType::Cpu,
            8 << 30,
        )];
        let placed = placement(&graphics_chips(&cpu_only), true, &Preference::Auto);
        assert_eq!(
            placed.choice,
            Choice::Cpu {
                reason: Reason::NoGraphicsChip
            }
        );
        assert_eq!(placed.gpu_layers, 0);
        assert!(placed.devices.is_empty());
    }

    #[test]
    fn an_intel_only_pc_runs_qwen_on_the_processor_unless_asked() {
        let intel_only = vec![
            llama_device(
                0,
                "Vulkan0",
                "Intel(R) Graphics",
                LlamaBackendDeviceType::IntegratedGpu,
                16 << 30,
            ),
            llama_device(
                1,
                "CPU",
                "Intel(R) Core(TM) Ultra 7",
                LlamaBackendDeviceType::Cpu,
                32 << 30,
            ),
        ];
        let chips = graphics_chips(&intel_only);
        let auto = placement(&chips, true, &Preference::Auto);
        assert_eq!(
            auto.choice,
            Choice::Cpu {
                reason: Reason::IntegratedSlower
            }
        );
        assert_eq!(auto.gpu_layers, 0);
        assert!(!auto.on_gpu());

        let asked = placement(&chips, true, &Preference::parse(Some("intel")));
        assert_eq!(asked.devices, vec![0]);
        assert_eq!(asked.encoder_device.as_deref(), Some("Vulkan0"));
    }
}
