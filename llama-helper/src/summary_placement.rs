//! Where the summary model runs.
//!
//! With a separate graphics card, llama.cpp measures the model and the card's
//! free memory itself and puts as many layers on the card as fit. Without one
//! (or when measuring fails), the caller keeps its cautious estimate.

use std::ffi::CString;
use std::path::Path;
use std::pin::Pin;

use llama_cpp_2::context::params::LlamaContextParams;
use llama_cpp_2::model::params::LlamaModelParams;
use llama_cpp_2::{LlamaBackendDevice, LlamaBackendDeviceType};

/// Memory left free on the card for the screen and other programs.
const FREE_MARGIN_BYTES: usize = 1024 * 1024 * 1024;

/// The separate card with the most free memory, if there is one.
pub fn separate_card(devices: &[LlamaBackendDevice]) -> Option<&LlamaBackendDevice> {
    devices
        .iter()
        .filter(|d| matches!(d.device_type, LlamaBackendDeviceType::Gpu))
        .max_by_key(|d| d.memory_free)
}

/// Settles the number of layers on the card in `params`, which must still
/// have its default layer count. Returns whether llama.cpp found a fit; when
/// it did not, `params` must not be used.
pub fn fit_to_card(
    params: Pin<&mut LlamaModelParams>,
    model_path: &Path,
    mut context: LlamaContextParams,
) -> bool {
    let Some(path) = model_path.to_str().and_then(|p| CString::new(p).ok()) else {
        return false;
    };
    let context_size = context.n_ctx().map_or(0, |n| n.get());
    let mut margins = vec![FREE_MARGIN_BYTES; llama_cpp_2::max_devices()];
    match params.fit_params(
        &path,
        &mut context,
        &mut margins,
        context_size,
        llama_cpp_sys_2::GGML_LOG_LEVEL_ERROR,
    ) {
        Ok(_) => true,
        Err(error) => {
            eprintln!("⚠️ Could not fit the summary model to the card: {error}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(index: usize, kind: LlamaBackendDeviceType, free: usize) -> LlamaBackendDevice {
        LlamaBackendDevice {
            index,
            name: format!("Vulkan{index}"),
            description: String::new(),
            backend: "Vulkan".into(),
            memory_total: free,
            memory_free: free,
            device_type: kind,
        }
    }

    #[test]
    fn a_separate_card_wins_over_integrated_graphics_with_more_memory() {
        let devices = [
            device(0, LlamaBackendDeviceType::IntegratedGpu, 64 << 30),
            device(1, LlamaBackendDeviceType::Gpu, 8 << 30),
            device(2, LlamaBackendDeviceType::Gpu, 23 << 30),
            device(3, LlamaBackendDeviceType::Cpu, 128 << 30),
        ];
        assert_eq!(separate_card(&devices).map(|d| d.index), Some(2));
    }

    #[test]
    fn no_separate_card_keeps_the_cautious_estimate() {
        let devices = [
            device(0, LlamaBackendDeviceType::IntegratedGpu, 64 << 30),
            device(1, LlamaBackendDeviceType::Cpu, 128 << 30),
        ];
        assert!(separate_card(&devices).is_none());
    }
}
