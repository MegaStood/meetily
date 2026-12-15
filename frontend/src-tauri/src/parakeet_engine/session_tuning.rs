//! How Parakeet's ONNX Runtime sessions use the processor.
//!
//! Parakeet's three graphs are chains of operators, so running operators side
//! by side ("parallel execution") gains nothing and adds a second thread pool
//! per session that competes with the one doing the work. Measured on 4 vCPUs
//! (40 s of speech, int8 model): the encoder took 3.0 s in parallel mode and
//! 1.7 s in sequential mode, on ONNX Runtime 1.22 and 1.24 alike. On many-core
//! Intel chips ONNX Runtime 1.24 also waits longer in each spin (TPAUSE), which
//! makes the extra pool costlier still. Sequential is therefore the default.
//!
//! Spinning (waiting threads busy-loop instead of sleeping) is off by default
//! too. On Richard's 24-core Intel laptop with ONNX Runtime 1.24.4 (sequential,
//! same text every time): 713 s of speech took 76.1 s spinning and 28.7 s not
//! spinning; 330 s took 34.0 s and 15.6 s (the 1.22 build took 68-73 s and
//! 29.7 s). On 4 Linux vCPUs not spinning cost nothing measurable.
//!
//! `MEETILY_PARAKEET_ORT` overrides it for measurements on a real PC, as a
//! comma list: `parallel` (side by side), `spin` (waiting threads busy-loop),
//! and `threads=N` (operator threads per session).

use ort::session::builder::SessionBuilder;

/// Name of the environment variable read by [`SessionTuning::from_env`].
pub const ENV_VAR: &str = "MEETILY_PARAKEET_ORT";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionTuning {
    /// Run independent operators side by side (an inter-op thread pool).
    pub parallel: bool,
    /// Let waiting worker threads spin instead of sleeping.
    pub spinning: bool,
    /// Threads per operator; `None` keeps ONNX Runtime's choice (one per core).
    pub threads: Option<usize>,
}

impl Default for SessionTuning {
    fn default() -> Self {
        Self {
            parallel: false,
            spinning: false,
            threads: None,
        }
    }
}

impl SessionTuning {
    /// The default, changed by whatever `value` (the variable's text) asks.
    /// Returns the words it did not understand, so the caller can log them.
    pub fn parse(value: Option<&str>) -> (Self, Vec<String>) {
        let mut tuning = Self::default();
        let mut unknown = Vec::new();
        for word in value.unwrap_or("").split(',').map(str::trim) {
            match word.to_ascii_lowercase().as_str() {
                "" => {}
                "parallel" => tuning.parallel = true,
                "sequential" => tuning.parallel = false,
                "nospin" => tuning.spinning = false,
                "spin" => tuning.spinning = true,
                other => match other.strip_prefix("threads=").map(str::parse::<usize>) {
                    Some(Ok(threads)) if threads > 0 => tuning.threads = Some(threads),
                    _ => unknown.push(word.to_string()),
                },
            }
        }
        (tuning, unknown)
    }

    /// Reads [`ENV_VAR`] once per call; logs words it ignores.
    pub fn from_env() -> Self {
        let value = std::env::var(ENV_VAR).ok();
        let (tuning, unknown) = Self::parse(value.as_deref());
        if !unknown.is_empty() {
            log::warn!("{ENV_VAR}: ignored {:?}", unknown);
        }
        tuning
    }

    /// Applies the tuning to a session builder.
    pub fn apply(&self, builder: SessionBuilder) -> ort::Result<SessionBuilder> {
        let mut builder = builder
            .with_parallel_execution(self.parallel)?
            .with_intra_op_spinning(self.spinning)?;
        if self.parallel {
            builder = builder.with_inter_op_spinning(self.spinning)?;
        }
        if let Some(threads) = self.threads {
            builder = builder.with_intra_threads(threads)?;
            if self.parallel {
                builder = builder.with_inter_threads(threads)?;
            }
        }
        Ok(builder)
    }
}

impl std::fmt::Display for SessionTuning {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let threads = self
            .threads
            .map_or_else(|| "one per core".to_string(), |n| n.to_string());
        write!(
            f,
            "{} execution, spinning {}, operator threads {}",
            if self.parallel {
                "parallel"
            } else {
                "sequential"
            },
            if self.spinning { "on" } else { "off" },
            threads
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_sequential_without_spinning_and_runtime_threads() {
        let (tuning, unknown) = SessionTuning::parse(None);
        assert_eq!(tuning, SessionTuning::default());
        assert!(!tuning.parallel);
        assert!(!tuning.spinning);
        assert_eq!(tuning.threads, None);
        assert!(unknown.is_empty());
        assert_eq!(SessionTuning::parse(Some("  ")).0, SessionTuning::default());
    }

    #[test]
    fn words_change_the_default() {
        let (tuning, unknown) = SessionTuning::parse(Some("Parallel, nospin ,threads=8"));
        assert_eq!(
            tuning,
            SessionTuning {
                parallel: true,
                spinning: false,
                threads: Some(8)
            }
        );
        assert!(unknown.is_empty());
        let (later_wins, _) = SessionTuning::parse(Some("parallel,sequential,spin,nospin"));
        assert_eq!(later_wins, SessionTuning::default());
        assert!(SessionTuning::parse(Some("spin")).0.spinning);
    }

    #[test]
    fn unknown_or_bad_words_are_returned_and_ignored() {
        let (tuning, unknown) = SessionTuning::parse(Some("fast,threads=0,threads=x,spin"));
        assert_eq!(unknown, vec!["fast", "threads=0", "threads=x"]);
        assert!(tuning.spinning);
        assert_eq!(tuning.threads, None);
    }

    #[test]
    fn display_names_every_setting() {
        assert_eq!(
            SessionTuning::default().to_string(),
            "sequential execution, spinning off, operator threads one per core"
        );
        let tuning = SessionTuning {
            parallel: true,
            spinning: false,
            threads: Some(6),
        };
        assert_eq!(
            tuning.to_string(),
            "parallel execution, spinning off, operator threads 6"
        );
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn every_tuning_is_accepted_by_the_runtime() {
        let environment = crate::onnx_runtime::environment().expect("linked ONNX Runtime");
        for value in [
            "",
            "parallel",
            "nospin,threads=2",
            "parallel,nospin,threads=2",
        ] {
            let (tuning, _) = SessionTuning::parse(Some(value));
            let builder = ort::session::Session::builder(&environment).expect("session builder");
            tuning.apply(builder).expect(value);
        }
    }
}
