//! Environment variables meant for llama.cpp's C code, which reads them with
//! `getenv`.
//!
//! On Windows the C runtime keeps its own copy of the environment, and
//! `std::env::set_var` (`SetEnvironmentVariableW`) does not update it, so
//! `getenv` there never saw the value (an older llama.cpp's audio encoder
//! ignored a device chosen that way on Richard's PC). `_putenv_s` updates the C runtime
//! and the process environment together. llama.cpp is built against the
//! same dynamic C runtime (`/MD`) as Rust, so they share that copy.

// Only the Intel graphics (SYCL) build sets variables today (src/sycl_env.rs).
#![cfg_attr(not(feature = "sycl"), allow(dead_code))]

use std::ffi::{CString, NulError};

/// Sets `name` to `value`, or removes it for `None`, so that both Rust and
/// C (`getenv`) see the change. Call it only while no other thread reads or
/// writes the environment.
pub fn set(name: &str, value: Option<&str>) -> Result<(), NulError> {
    let c_name = CString::new(name)?;
    // An empty value removes the variable for `_putenv_s`.
    let c_value = CString::new(value.unwrap_or(""))?;
    platform_set(&c_name, &c_value);
    match value {
        Some(value) => std::env::set_var(name, value),
        None => std::env::remove_var(name),
    }
    Ok(())
}

#[cfg(windows)]
fn platform_set(name: &CString, value: &CString) {
    extern "C" {
        fn _putenv_s(name: *const std::os::raw::c_char, value: *const std::os::raw::c_char) -> i32;
    }
    // SAFETY: both strings are NUL-terminated and outlive the call.
    unsafe {
        _putenv_s(name.as_ptr(), value.as_ptr());
    }
}

#[cfg(not(windows))]
fn platform_set(_name: &CString, _value: &CString) {
    // glibc's and macOS's getenv read the same environment std::env writes.
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CStr;
    use std::os::raw::c_char;

    extern "C" {
        fn getenv(name: *const c_char) -> *const c_char;
    }

    fn c_getenv(name: &str) -> Option<String> {
        let name = CString::new(name).unwrap();
        // SAFETY: the returned pointer is read at once, before any change.
        unsafe {
            let ptr = getenv(name.as_ptr());
            (!ptr.is_null()).then(|| CStr::from_ptr(ptr).to_string_lossy().into_owned())
        }
    }

    #[test]
    fn c_code_sees_the_value_and_its_removal() {
        let name = "MEETILY_C_ENV_TEST_ONLY";
        set(name, Some("Vulkan0")).unwrap();
        assert_eq!(c_getenv(name).as_deref(), Some("Vulkan0"));
        assert_eq!(std::env::var(name).as_deref(), Ok("Vulkan0"));

        set(name, Some("Vulkan1")).unwrap();
        assert_eq!(c_getenv(name).as_deref(), Some("Vulkan1"));

        set(name, None).unwrap();
        assert_eq!(c_getenv(name), None);
        assert!(std::env::var(name).is_err());
    }

    #[test]
    fn a_nul_in_the_value_is_refused() {
        assert!(set("MEETILY_C_ENV_TEST_NUL", Some("a\0b")).is_err());
    }
}
