//! The graphics chips whisper.cpp (ggml) can run on, in ggml's order.
//!
//! The choice between them follows the `asr-device` crate, shared with
//! Qwen3-ASR in `llama-helper`. whisper.cpp 1.8 counts integrated chips
//! (Intel) as GPUs too, and Vulkan often lists them before a separate card,
//! so `gpu_device: 0` alone could put Whisper on the slower chip.

use std::ffi::CStr;
use std::os::raw::c_char;

use asr_device::{GpuDevice, GpuKind};
use whisper_rs::whisper_rs_sys as sys;

/// One entry of ggml's device list, as read from the C library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawDevice {
    pub index: usize,
    pub name: String,
    pub description: String,
    /// ggml's `ggml_backend_dev_type` value.
    pub type_code: u32,
    pub total_memory: u64,
}

const TYPE_GPU: u32 = sys::ggml_backend_dev_type_GGML_BACKEND_DEVICE_TYPE_GPU as u32;
const TYPE_IGPU: u32 = sys::ggml_backend_dev_type_GGML_BACKEND_DEVICE_TYPE_IGPU as u32;

/// Keeps the graphics chips of `devices`, in order.
pub fn graphics_chips_of(devices: &[RawDevice]) -> Vec<GpuDevice> {
    devices
        .iter()
        .filter_map(|d| {
            let kind = match d.type_code {
                TYPE_GPU => GpuKind::Discrete,
                TYPE_IGPU => GpuKind::Integrated,
                _ => return None,
            };
            Some(GpuDevice {
                index: d.index,
                name: d.name.clone(),
                description: d.description.clone(),
                kind,
                total_memory: d.total_memory,
            })
        })
        .collect()
}

/// ggml's device list in this process. The first call registers the
/// backends; ggml's Vulkan backend reports no devices (instead of aborting)
/// when a PC has no Vulkan driver.
pub fn ggml_devices() -> Vec<RawDevice> {
    // SAFETY: plain queries of ggml's static device registry; the returned
    // strings belong to the registry and are copied at once.
    unsafe {
        (0..sys::ggml_backend_dev_count())
            .filter_map(|index| {
                let dev = sys::ggml_backend_dev_get(index);
                if dev.is_null() {
                    return None;
                }
                let (mut free, mut total) = (0usize, 0usize);
                sys::ggml_backend_dev_memory(dev, &mut free, &mut total);
                Some(RawDevice {
                    index,
                    name: text(sys::ggml_backend_dev_name(dev)),
                    description: text(sys::ggml_backend_dev_description(dev)),
                    type_code: sys::ggml_backend_dev_type(dev) as u32,
                    total_memory: total as u64,
                })
            })
            .collect()
    }
}

/// The graphics chips in this process, in ggml's order.
pub fn graphics_chips() -> Vec<GpuDevice> {
    graphics_chips_of(&ggml_devices())
}

unsafe fn text(ptr: *const c_char) -> String {
    if ptr.is_null() {
        String::new()
    } else {
        CStr::from_ptr(ptr).to_string_lossy().into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TYPE_CPU: u32 = sys::ggml_backend_dev_type_GGML_BACKEND_DEVICE_TYPE_CPU as u32;

    fn raw(index: usize, name: &str, description: &str, type_code: u32) -> RawDevice {
        RawDevice {
            index,
            name: name.into(),
            description: description.into(),
            type_code,
            total_memory: 8 << 30,
        }
    }

    #[test]
    fn keeps_both_kinds_of_graphics_chip_in_order_and_drops_the_processor() {
        let devices = vec![
            raw(0, "Vulkan0", "Intel(R) Graphics", TYPE_IGPU),
            raw(1, "Vulkan1", "NVIDIA GeForce RTX 5090", TYPE_GPU),
            raw(2, "CPU", "Intel(R) Core(TM) Ultra 9 275HX", TYPE_CPU),
        ];
        let chips = graphics_chips_of(&devices);
        assert_eq!(chips.len(), 2);
        assert_eq!((chips[0].index, chips[0].kind), (0, GpuKind::Integrated));
        assert_eq!((chips[1].index, chips[1].kind), (1, GpuKind::Discrete));
        assert_eq!(chips[1].description, "NVIDIA GeForce RTX 5090");
    }

    #[test]
    fn this_process_lists_the_processor_and_never_aborts() {
        // Holds in every build: a processor build has no graphics chips, and
        // a Vulkan build without a driver reports none instead of aborting.
        let devices = ggml_devices();
        assert!(
            devices.iter().any(|d| d.type_code == TYPE_CPU),
            "{devices:?}"
        );
        let chips = graphics_chips();
        assert!(chips.len() < devices.len());
    }
}
