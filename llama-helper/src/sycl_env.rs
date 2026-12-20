//! Runtime settings for the Intel graphics (oneAPI / SYCL) build of the helper.
//!
//! Intel's SYCL runtime reads these from the environment the first time ggml
//! asks it for devices, which happens after `main` starts. The helper sets
//! only the ones the person (or the app) has not set already, so each can be
//! overridden for a test.
//!
//! The pure part (`missing_defaults`) is compiled and tested in every build;
//! only the SYCL build calls [`apply`].
#![cfg_attr(not(feature = "sycl"), allow(dead_code))]

/// What the SYCL build sets when the variable is absent, and why.
pub const DEFAULTS: &[(&str, &str)] = &[
    // Only Intel graphics chips through Level Zero (part of the normal Intel
    // graphics driver). Without it the runtime also offers the processor
    // through OpenCL, which ggml does not need: the helper already runs on the
    // processor by itself.
    ("ONEAPI_DEVICE_SELECTOR", "level_zero:gpu"),
    // NOT SYCL_CACHE_PERSISTENT=1: with it the helper crashed in its first
    // matrix multiply on a Core Ultra 9 275HX (ucrtbase access violation),
    // and ran fine without it (PC tests 2026-12-18..20). The graphics
    // driver's own cache still makes later starts fast.
    // Lets ggml ask the driver how much graphics memory is free.
    ("ZES_ENABLE_SYSMAN", "1"),
];

/// The defaults whose variable `lookup` does not find (or finds empty).
pub fn missing_defaults(
    lookup: impl Fn(&str) -> Option<String>,
) -> Vec<(&'static str, &'static str)> {
    DEFAULTS
        .iter()
        .copied()
        .filter(|(name, _)| lookup(name).map_or(true, |value| value.is_empty()))
        .collect()
}

/// Sets the missing defaults for this process. Call it at the start of
/// `main`, before anything touches llama.cpp, while no other thread runs.
#[cfg(feature = "sycl")]
pub fn apply() {
    let missing = missing_defaults(|name| std::env::var(name).ok());
    for (name, value) in &missing {
        if let Err(error) = crate::asr::c_env::set(name, Some(value)) {
            eprintln!("⚠️ Could not set {name} for the Intel graphics runtime: {error}");
        }
    }
    let set: Vec<String> = missing.iter().map(|(n, v)| format!("{n}={v}")).collect();
    eprintln!(
        "🎮 Intel graphics (SYCL) build; runtime defaults set: {}",
        if set.is_empty() { "none".to_string() } else { set.join(", ") }
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn lookup_in<'a>(map: &'a HashMap<&str, &str>) -> impl Fn(&str) -> Option<String> + 'a {
        move |name| map.get(name).map(|v| v.to_string())
    }

    #[test]
    fn all_defaults_apply_to_an_empty_environment() {
        let env = HashMap::new();
        assert_eq!(missing_defaults(lookup_in(&env)), DEFAULTS.to_vec());
    }

    #[test]
    fn a_value_already_set_is_kept() {
        let env = HashMap::from([("ONEAPI_DEVICE_SELECTOR", "level_zero:1")]);
        let missing = missing_defaults(lookup_in(&env));
        assert!(!missing.iter().any(|(n, _)| *n == "ONEAPI_DEVICE_SELECTOR"));
        assert_eq!(missing.len(), DEFAULTS.len() - 1);
    }

    #[test]
    fn an_empty_value_counts_as_unset() {
        let env = HashMap::from([("ZES_ENABLE_SYSMAN", "")]);
        assert!(missing_defaults(lookup_in(&env)).contains(&("ZES_ENABLE_SYSMAN", "1")));
    }

    #[test]
    fn the_persistent_kernel_cache_stays_off() {
        assert!(!DEFAULTS.iter().any(|(name, _)| *name == "SYCL_CACHE_PERSISTENT"));
    }

    #[test]
    fn only_intel_graphics_through_level_zero() {
        assert!(DEFAULTS.contains(&("ONEAPI_DEVICE_SELECTOR", "level_zero:gpu")));
    }
}
