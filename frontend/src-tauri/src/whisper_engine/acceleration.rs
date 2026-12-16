use asr_device::{Choice, GpuDevice, GpuKind};

use crate::audio::{GpuType, PerformanceTier};

/// Environment variable that turns flash attention on (`1`) or off (`0`)
/// whatever the rule below says, for timing both on a real PC.
pub const FLASH_ATTN_ENV: &str = "MEETILY_WHISPER_FLASH_ATTN";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhisperCompiledBackend {
    Metal,
    Cuda,
    Vulkan,
    HipBlas,
    Cpu,
}

impl WhisperCompiledBackend {
    pub fn current() -> Self {
        if cfg!(feature = "cuda") {
            Self::Cuda
        } else if cfg!(feature = "vulkan") {
            Self::Vulkan
        } else if cfg!(feature = "hipblas") {
            Self::HipBlas
        } else if cfg!(target_os = "macos") || cfg!(feature = "metal") {
            Self::Metal
        } else {
            Self::Cpu
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Metal => "Metal",
            Self::Cuda => "Cuda",
            Self::Vulkan => "Vulkan",
            Self::HipBlas => "HipBlas",
            Self::Cpu => "Cpu",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WhisperContextAcceleration {
    pub compiled_backend: WhisperCompiledBackend,
    pub runtime_detected_gpu: GpuType,
    pub use_gpu: bool,
    pub flash_attn: bool,
    pub gpu_device: i32,
    /// Processor threads for each transcription (`FullParams::n_threads`).
    pub n_threads: i32,
}

impl WhisperContextAcceleration {
    pub fn status_label(self) -> &'static str {
        match (self.compiled_backend, self.flash_attn) {
            (WhisperCompiledBackend::Metal, true) => "Metal GPU with Flash Attention (Ultra-Fast)",
            (WhisperCompiledBackend::Metal, false) => "Metal GPU acceleration",
            (WhisperCompiledBackend::Cuda, true) => "CUDA GPU with Flash Attention (Ultra-Fast)",
            (WhisperCompiledBackend::Cuda, false) => "CUDA GPU acceleration",
            (WhisperCompiledBackend::Vulkan, _) => "Vulkan GPU acceleration",
            (WhisperCompiledBackend::HipBlas, _) => "HIP BLAS GPU acceleration",
            (WhisperCompiledBackend::Cpu, _) => "CPU processing only",
        }
    }
}

pub fn whisper_context_acceleration_for(
    compiled_backend: WhisperCompiledBackend,
    runtime_detected_gpu: GpuType,
    performance_tier: PerformanceTier,
) -> WhisperContextAcceleration {
    let use_gpu = !matches!(compiled_backend, WhisperCompiledBackend::Cpu);
    let fast_tier = matches!(performance_tier, PerformanceTier::High | PerformanceTier::Ultra);
    let flash_attn = match compiled_backend {
        WhisperCompiledBackend::Metal | WhisperCompiledBackend::Cuda => fast_tier,
        // whisper.cpp 1.8 runs flash attention on every Vulkan chip and turns
        // it on by default; the tier says nothing about a Vulkan chip, since
        // the hardware profile cannot see its memory.
        WhisperCompiledBackend::Vulkan => true,
        WhisperCompiledBackend::HipBlas | WhisperCompiledBackend::Cpu => false,
    };

    WhisperContextAcceleration {
        compiled_backend,
        runtime_detected_gpu,
        use_gpu,
        flash_attn: use_gpu && flash_attn,
        gpu_device: 0,
        n_threads: WHISPER_DEFAULT_THREADS,
    }
}

/// whisper.cpp's own default (`min(4, cores)`), which the app always used.
const WHISPER_DEFAULT_THREADS: i32 = 4;

/// Most threads given to Whisper on the processor; more brings little and
/// leaves the rest of the app short.
const WHISPER_MAX_PROCESSOR_THREADS: usize = 12;

/// Threads for Whisper: whisper.cpp's default of 4 when a graphics chip does
/// the work; on the processor half the logical cores, at least 4 (or all of
/// them on smaller machines) and at most 12. On a 24-core Core Ultra 9 275HX
/// the 12-minute memo took 708 s with 4 threads.
pub fn whisper_threads(use_gpu: bool, logical_cores: usize) -> i32 {
    let cores = logical_cores.max(1);
    let threads = if use_gpu {
        WHISPER_DEFAULT_THREADS as usize
    } else {
        (cores / 2).clamp(WHISPER_DEFAULT_THREADS as usize, WHISPER_MAX_PROCESSOR_THREADS)
    };
    threads.min(cores) as i32
}

impl WhisperContextAcceleration {
    /// Applies the graphics chip choice (see the `asr-device` crate) to a
    /// GPU build. `chips` are ggml's graphics chips in its order: whisper.cpp
    /// counts `gpu_device` along that same list. Metal and processor builds
    /// are left alone.
    pub fn with_device_choice(self, choice: &Choice, chips: &[GpuDevice]) -> Self {
        if matches!(
            self.compiled_backend,
            WhisperCompiledBackend::Metal | WhisperCompiledBackend::Cpu
        ) {
            return self;
        }
        let position = choice
            .device()
            .and_then(|chosen| chips.iter().position(|chip| chip.index == chosen.index));
        match position {
            Some(position) => Self {
                use_gpu: true,
                gpu_device: position as i32,
                // Timed on Richard's PC (12-minute memo): RTX 5090 25.7 s
                // with flash attention, 30.6 s without; Intel integrated
                // graphics 286 s without, 711 s with.
                flash_attn: match self.compiled_backend {
                    WhisperCompiledBackend::Vulkan => chips[position].kind == GpuKind::Discrete,
                    _ => self.flash_attn,
                },
                ..self
            },
            None => Self {
                use_gpu: false,
                flash_attn: false,
                gpu_device: 0,
                ..self
            },
        }
    }

    /// Sets the processor threads for this machine (see [`whisper_threads`]).
    pub fn with_threads(self, logical_cores: usize) -> Self {
        Self {
            n_threads: whisper_threads(self.use_gpu, logical_cores),
            ..self
        }
    }

    /// Applies [`FLASH_ATTN_ENV`] (as read from the environment). Flash
    /// attention needs the GPU, so it stays off on the processor.
    pub fn with_flash_attn_override(self, raw: Option<&str>) -> Self {
        match parse_switch(raw) {
            Some(on) => Self {
                flash_attn: on && self.use_gpu,
                ..self
            },
            None => self,
        }
    }
}

/// `1`/`on`/`true`/`yes` and `0`/`off`/`false`/`no`; anything else is ignored.
fn parse_switch(raw: Option<&str>) -> Option<bool> {
    match raw?.trim().to_ascii_lowercase().as_str() {
        "1" | "on" | "true" | "yes" => Some(true),
        "0" | "off" | "false" | "no" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn acceleration_vulkan_backend_uses_flash_attention_whatever_the_runtime_detection() {
        let params = whisper_context_acceleration_for(
            WhisperCompiledBackend::Vulkan,
            GpuType::Cuda,
            PerformanceTier::High,
        );

        assert_eq!(params.compiled_backend, WhisperCompiledBackend::Vulkan);
        assert_eq!(params.runtime_detected_gpu, GpuType::Cuda);
        assert!(params.use_gpu);
        assert!(params.flash_attn);
    }

    #[test]
    fn acceleration_vulkan_backend_keeps_gpu_without_runtime_gpu_detection() {
        let params = whisper_context_acceleration_for(
            WhisperCompiledBackend::Vulkan,
            GpuType::None,
            PerformanceTier::Low,
        );

        assert!(params.use_gpu);
        assert!(params.flash_attn);
    }

    #[test]
    fn acceleration_cuda_backend_enables_flash_attention_for_fast_tiers() {
        let high = whisper_context_acceleration_for(
            WhisperCompiledBackend::Cuda,
            GpuType::Cuda,
            PerformanceTier::High,
        );
        let ultra = whisper_context_acceleration_for(
            WhisperCompiledBackend::Cuda,
            GpuType::Cuda,
            PerformanceTier::Ultra,
        );

        assert!(high.use_gpu);
        assert!(high.flash_attn);
        assert!(ultra.use_gpu);
        assert!(ultra.flash_attn);
    }

    #[test]
    fn acceleration_cpu_backend_disables_gpu_and_flash_attention() {
        for runtime_gpu in [GpuType::None, GpuType::Cuda, GpuType::Vulkan] {
            let params = whisper_context_acceleration_for(
                WhisperCompiledBackend::Cpu,
                runtime_gpu,
                PerformanceTier::Ultra,
            );

            assert!(!params.use_gpu);
            assert!(!params.flash_attn);
        }
    }

    use asr_device::{choose, Preference};

    fn chip(index: usize, description: &str, kind: GpuKind, gb: u64) -> GpuDevice {
        GpuDevice {
            index,
            name: format!("Vulkan{}", index),
            description: description.to_string(),
            kind,
            total_memory: gb << 30,
        }
    }

    /// ggml's chips on a laptop whose Vulkan lists the Intel chip first.
    fn laptop() -> Vec<GpuDevice> {
        vec![
            chip(0, "Intel(R) Graphics", GpuKind::Integrated, 16),
            chip(1, "NVIDIA GeForce RTX 5090 Laptop GPU", GpuKind::Discrete, 24),
        ]
    }

    fn vulkan() -> WhisperContextAcceleration {
        whisper_context_acceleration_for(
            WhisperCompiledBackend::Vulkan,
            GpuType::Vulkan,
            PerformanceTier::Medium,
        )
    }

    #[test]
    fn device_choice_points_whisper_at_the_separate_card() {
        let chips = laptop();
        let params = vulkan().with_device_choice(&choose(&chips, &Preference::Auto), &chips);
        assert!(params.use_gpu);
        assert_eq!(params.gpu_device, 1, "whisper.cpp counts the Intel chip as device 0");
        assert!(params.flash_attn);
    }

    #[test]
    fn device_choice_can_pick_the_intel_chip() {
        let chips = laptop();
        let choice = choose(&chips, &Preference::parse(Some("intel")));
        let params = vulkan().with_device_choice(&choice, &chips);
        assert!(params.use_gpu);
        assert_eq!(params.gpu_device, 0);
    }

    #[test]
    fn no_chip_means_the_processor_without_flash_attention() {
        let params = vulkan().with_device_choice(&choose(&[], &Preference::Auto), &[]);
        assert!(!params.use_gpu);
        assert!(!params.flash_attn);

        let chips = laptop();
        let asked = vulkan().with_device_choice(&choose(&chips, &Preference::Cpu), &chips);
        assert!(!asked.use_gpu);
    }

    #[test]
    fn device_choice_leaves_metal_and_processor_builds_alone() {
        let chips = laptop();
        let choice = choose(&chips, &Preference::Cpu);
        let metal = whisper_context_acceleration_for(
            WhisperCompiledBackend::Metal,
            GpuType::Metal,
            PerformanceTier::Ultra,
        );
        assert_eq!(metal.with_device_choice(&choice, &chips), metal);
        let cpu = whisper_context_acceleration_for(
            WhisperCompiledBackend::Cpu,
            GpuType::None,
            PerformanceTier::Low,
        );
        let gpu_choice = choose(&chips, &Preference::Auto);
        assert_eq!(cpu.with_device_choice(&gpu_choice, &chips), cpu);
    }

    #[test]
    fn flash_attention_switch_turns_it_off_and_on_but_never_on_the_processor() {
        assert!(!vulkan().with_flash_attn_override(Some("0")).flash_attn);
        assert!(vulkan().with_flash_attn_override(Some("off")).use_gpu);
        assert!(vulkan()
            .with_flash_attn_override(Some("0"))
            .with_flash_attn_override(Some(" ON "))
            .flash_attn);
        assert!(vulkan().with_flash_attn_override(None).flash_attn);
        assert!(vulkan().with_flash_attn_override(Some("maybe")).flash_attn);
        let cpu = vulkan().with_device_choice(&choose(&[], &Preference::Auto), &[]);
        assert!(!cpu.with_flash_attn_override(Some("1")).flash_attn);
    }

    #[test]
    fn flash_attention_follows_the_kind_of_chip() {
        let chips = laptop();
        let card = vulkan().with_device_choice(&choose(&chips, &Preference::Auto), &chips);
        assert!(card.flash_attn, "separate card: on");
        let intel = vulkan().with_device_choice(&choose(&chips, &Preference::parse(Some("intel"))), &chips);
        assert!(intel.use_gpu);
        assert!(!intel.flash_attn, "integrated chip: off");
        assert!(intel.with_flash_attn_override(Some("1")).flash_attn, "the switch still wins");

        let intel_only = vec![chip(0, "Intel(R) Graphics", GpuKind::Integrated, 16)];
        let auto = vulkan().with_device_choice(&choose(&intel_only, &Preference::Auto), &intel_only);
        assert!(auto.use_gpu, "Whisper takes an integrated chip by itself");
        assert!(!auto.flash_attn);
    }

    #[test]
    fn threads_stay_at_four_on_a_chip_and_grow_on_the_processor() {
        assert_eq!(whisper_threads(true, 24), 4);
        assert_eq!(whisper_threads(false, 24), 12);
        assert_eq!(whisper_threads(false, 64), 12);
        assert_eq!(whisper_threads(false, 16), 8);
        assert_eq!(whisper_threads(false, 8), 4);
        assert_eq!(whisper_threads(false, 2), 2);
        assert_eq!(whisper_threads(false, 0), 1);

        let chips = laptop();
        let cpu = vulkan()
            .with_device_choice(&choose(&chips, &Preference::Cpu), &chips)
            .with_threads(24);
        assert_eq!(cpu.n_threads, 12);
        let gpu = vulkan()
            .with_device_choice(&choose(&chips, &Preference::Auto), &chips)
            .with_threads(24);
        assert_eq!(gpu.n_threads, 4);
    }
}
