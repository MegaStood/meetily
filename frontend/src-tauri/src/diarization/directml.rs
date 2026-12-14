//! Which DirectX 12 graphics chips the Accurate speaker engine can use through
//! DirectML (Windows only), and which one it picks.
//!
//! The chips are listed with DXGI in the order `IDXGIFactory1::EnumAdapters1`
//! numbers them, which is the device number ONNX Runtime's DirectML provider
//! takes. Picking is a pure function so it can be tested anywhere.

use std::sync::OnceLock;

use serde::Serialize;

/// PCI vendor id of Microsoft's own display adapters: the Basic Render Driver
/// (software), Hyper-V video and remote-desktop adapters. None can run DirectML
/// usefully.
pub const MICROSOFT_VENDOR_ID: u32 = 0x1414;

/// One graphics adapter as DXGI describes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Adapter {
    /// DXGI adapter index (the DirectML device number).
    pub index: u32,
    pub name: String,
    pub vendor_id: u32,
    /// Memory of its own; integrated chips have little or none.
    pub dedicated_mb: u64,
    /// DXGI flags it as a software adapter.
    pub software: bool,
}

impl Adapter {
    /// A real graphics chip that DirectML can run on.
    pub fn is_usable(&self) -> bool {
        !self.software && self.vendor_id != MICROSOFT_VENDOR_ID
    }
}

/// The chip to use: the usable one with the most memory of its own (a
/// separate card before an integrated chip), the first listed on a tie.
pub fn choose(adapters: &[Adapter]) -> Option<&Adapter> {
    adapters
        .iter()
        .filter(|adapter| adapter.is_usable())
        .max_by(|a, b| {
            a.dedicated_mb
                .cmp(&b.dedicated_mb)
                .then(b.index.cmp(&a.index))
        })
}

/// The chip with DXGI index `index`, if it is usable.
pub fn by_index(adapters: &[Adapter], index: u32) -> Option<&Adapter> {
    adapters
        .iter()
        .find(|adapter| adapter.index == index && adapter.is_usable())
}

/// The graphics adapters of this machine, listed once per session.
pub fn adapters() -> &'static Result<Vec<Adapter>, String> {
    static ADAPTERS: OnceLock<Result<Vec<Adapter>, String>> = OnceLock::new();
    ADAPTERS.get_or_init(|| {
        let listed = list();
        match &listed {
            Ok(found) => log::info!("Graphics adapters for DirectML: {:?}", found),
            Err(error) => log::warn!("Graphics adapters could not be listed: {error}"),
        }
        listed
    })
}

#[cfg(target_os = "windows")]
fn list() -> Result<Vec<Adapter>, String> {
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_ERROR_NOT_FOUND,
    };

    // SAFETY: plain COM calls; every returned interface is owned and released
    // by the `windows` crate wrappers.
    let factory: IDXGIFactory1 =
        unsafe { CreateDXGIFactory1() }.map_err(|e| format!("DXGI is unavailable: {e}"))?;
    let mut found = Vec::new();
    for index in 0u32.. {
        let adapter = match unsafe { factory.EnumAdapters1(index) } {
            Ok(adapter) => adapter,
            Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
            Err(e) => return Err(format!("listing adapter {index} failed: {e}")),
        };
        let desc = unsafe { adapter.GetDesc1() }
            .map_err(|e| format!("describing adapter {index} failed: {e}"))?;
        let name_len = desc
            .Description
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(desc.Description.len());
        found.push(Adapter {
            index,
            name: String::from_utf16_lossy(&desc.Description[..name_len])
                .trim()
                .to_string(),
            vendor_id: desc.VendorId,
            dedicated_mb: (desc.DedicatedVideoMemory / (1024 * 1024)) as u64,
            software: desc.Flags & (DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0,
        });
    }
    Ok(found)
}

#[cfg(not(target_os = "windows"))]
fn list() -> Result<Vec<Adapter>, String> {
    Err("DirectML needs Windows".to_string())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn adapter(index: u32, name: &str, vendor_id: u32, dedicated_mb: u64) -> Adapter {
        Adapter {
            index,
            name: name.to_string(),
            vendor_id,
            dedicated_mb,
            software: false,
        }
    }

    pub(crate) fn intel_only() -> Vec<Adapter> {
        vec![
            adapter(0, "Intel(R) Graphics", 0x8086, 128),
            Adapter {
                software: true,
                ..adapter(1, "Microsoft Basic Render Driver", MICROSOFT_VENDOR_ID, 0)
            },
        ]
    }

    #[test]
    fn an_integrated_chip_is_used_when_it_is_the_only_one() {
        assert_eq!(choose(&intel_only()).unwrap().name, "Intel(R) Graphics");
    }

    #[test]
    fn a_separate_card_wins_over_an_integrated_chip() {
        let laptop = vec![
            adapter(0, "Intel(R) Graphics", 0x8086, 128),
            adapter(1, "NVIDIA GeForce RTX 5090 Laptop GPU", 0x10de, 24_000),
        ];
        assert_eq!(choose(&laptop).unwrap().index, 1);
        let amd = vec![
            adapter(0, "AMD Radeon(TM) Graphics", 0x1002, 512),
            adapter(1, "AMD Radeon RX 7600", 0x1002, 8_176),
        ];
        assert_eq!(choose(&amd).unwrap().index, 1);
    }

    #[test]
    fn a_tie_keeps_the_first_listed() {
        let twins = vec![
            adapter(0, "Intel(R) Graphics", 0x8086, 0),
            adapter(1, "Intel(R) Arc(TM) Graphics", 0x8086, 0),
        ];
        assert_eq!(choose(&twins).unwrap().index, 0);
    }

    #[test]
    fn software_and_microsoft_adapters_are_never_used() {
        let runner = vec![
            adapter(0, "Microsoft Hyper-V Video", MICROSOFT_VENDOR_ID, 0),
            Adapter {
                software: true,
                ..adapter(1, "Microsoft Basic Render Driver", MICROSOFT_VENDOR_ID, 0)
            },
        ];
        assert_eq!(choose(&runner), None);
        assert_eq!(choose(&[]), None);
        let odd_software = Adapter {
            software: true,
            ..adapter(0, "Some software rasterizer", 0x1234, 4_096)
        };
        assert!(!odd_software.is_usable());
    }

    #[test]
    fn an_adapter_can_be_named_by_its_index() {
        let adapters = intel_only();
        assert_eq!(by_index(&adapters, 0).unwrap().name, "Intel(R) Graphics");
        assert_eq!(by_index(&adapters, 1), None, "software is never usable");
        assert_eq!(by_index(&adapters, 7), None);
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn only_windows_lists_adapters() {
        assert_eq!(list(), Err("DirectML needs Windows".to_string()));
    }
}
