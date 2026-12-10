//! What llama.cpp's audio code may print.
//!
//! The multimodal library prints the prompt it is given at debug level
//! (`add_text: <|im_start|>system ...`). The prompt holds the glossary, which
//! is the user's own text and has no place in diagnostic output. Debug
//! messages of that library are therefore dropped; everything else (model
//! loading, timings, warnings, errors) is printed as before.

use std::ffi::CStr;
use std::io::Write;
use std::os::raw::{c_char, c_void};
use std::sync::atomic::{AtomicBool, Ordering};

use llama_cpp_sys_2::{ggml_log_level, GGML_LOG_LEVEL_CONT, GGML_LOG_LEVEL_DEBUG};

/// The kinds of message that are told apart here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Debug,
    /// More text for the message before it.
    Continued,
    /// Information, warnings and errors.
    Other,
}

impl Level {
    fn from_raw(level: ggml_log_level) -> Self {
        if level == GGML_LOG_LEVEL_DEBUG {
            Level::Debug
        } else if level == GGML_LOG_LEVEL_CONT {
            Level::Continued
        } else {
            Level::Other
        }
    }
}

/// Whether a message is dropped. A continuation shares the fate of the
/// message it continues.
pub fn is_hidden(level: Level, previous_hidden: bool) -> bool {
    match level {
        Level::Debug => true,
        Level::Continued => previous_hidden,
        Level::Other => false,
    }
}

/// Whether the message printed last was dropped.
static PREVIOUS_HIDDEN: AtomicBool = AtomicBool::new(false);

/// From now on the audio library prints no debug messages, and with them no
/// prompts. Safe to call more than once.
pub fn keep_prompts_out_of_the_log() {
    // SAFETY: the callback is a plain function that lives as long as the
    // program and needs no user data.
    unsafe { llama_cpp_sys_2::mtmd_log_set(Some(print_unless_debug), std::ptr::null_mut()) };
}

unsafe extern "C" fn print_unless_debug(
    level: ggml_log_level,
    text: *const c_char,
    _user_data: *mut c_void,
) {
    let hidden = is_hidden(
        Level::from_raw(level),
        PREVIOUS_HIDDEN.load(Ordering::Relaxed),
    );
    PREVIOUS_HIDDEN.store(hidden, Ordering::Relaxed);
    if hidden || text.is_null() {
        return;
    }
    // SAFETY: the library passes a NUL-terminated string that stays valid for
    // the duration of the call.
    let message = unsafe { CStr::from_ptr(text) };
    // Nothing useful can be done when the diagnostic output is closed.
    let _ = std::io::stderr().write_all(message.to_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;
    use llama_cpp_sys_2::{GGML_LOG_LEVEL_ERROR, GGML_LOG_LEVEL_INFO, GGML_LOG_LEVEL_WARN};

    #[test]
    fn debug_messages_are_hidden_and_the_rest_is_printed() {
        assert!(is_hidden(Level::Debug, false));
        assert!(is_hidden(Level::Debug, true));
        assert!(!is_hidden(Level::Other, false));
        assert!(!is_hidden(Level::Other, true));
    }

    #[test]
    fn a_continuation_shares_the_fate_of_the_message_before_it() {
        assert!(is_hidden(Level::Continued, true));
        assert!(!is_hidden(Level::Continued, false));
    }

    #[test]
    fn a_prompt_spread_over_several_messages_stays_hidden_until_the_next_real_message() {
        // `add_text: <prompt>` at debug level, continued twice, then a timing line.
        let levels = [
            Level::Debug,
            Level::Continued,
            Level::Continued,
            Level::Other,
            Level::Continued,
        ];
        let mut previous = false;
        let hidden: Vec<bool> = levels
            .iter()
            .map(|level| {
                previous = is_hidden(*level, previous);
                previous
            })
            .collect();
        assert_eq!(hidden, [true, true, true, false, false]);
    }

    #[test]
    fn the_levels_of_the_library_are_told_apart() {
        assert_eq!(Level::from_raw(GGML_LOG_LEVEL_DEBUG), Level::Debug);
        assert_eq!(Level::from_raw(GGML_LOG_LEVEL_CONT), Level::Continued);
        for level in [
            GGML_LOG_LEVEL_INFO,
            GGML_LOG_LEVEL_WARN,
            GGML_LOG_LEVEL_ERROR,
        ] {
            assert_eq!(Level::from_raw(level), Level::Other);
        }
    }

    #[test]
    fn the_callback_remembers_whether_it_dropped_the_last_message() {
        let text = b"audio_tokens->n_tokens = 104\n\0";
        // SAFETY: `text` is NUL-terminated and outlives the calls.
        unsafe {
            print_unless_debug(
                GGML_LOG_LEVEL_DEBUG,
                text.as_ptr().cast(),
                std::ptr::null_mut(),
            );
            assert!(PREVIOUS_HIDDEN.load(Ordering::Relaxed));
            print_unless_debug(
                GGML_LOG_LEVEL_CONT,
                text.as_ptr().cast(),
                std::ptr::null_mut(),
            );
            assert!(PREVIOUS_HIDDEN.load(Ordering::Relaxed));
            // A missing text is skipped without a fault.
            print_unless_debug(GGML_LOG_LEVEL_WARN, std::ptr::null(), std::ptr::null_mut());
            assert!(!PREVIOUS_HIDDEN.load(Ordering::Relaxed));
        }
    }
}
