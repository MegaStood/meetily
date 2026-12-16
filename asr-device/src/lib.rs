//! Chooses where the speech models run: one graphics chip, or the processor.
//!
//! Whisper (inside the app) and Qwen3-ASR (inside `llama-helper`) both run on
//! ggml, which lists every graphics chip that has a working Vulkan driver.
//! On a laptop that is often two: the integrated chip (Intel) and a separate
//! card (Nvidia). This crate holds the one rule both engines follow, so they
//! always agree:
//!
//! 1. A separate card, the one with the most memory.
//! 2. Otherwise an integrated chip, the one with the most memory, for an
//!    engine whose [`AutoRule`] allows it.
//! 3. Otherwise the processor.
//!
//! Timed on a Core Ultra 9 275HX with its Intel graphics and an RTX 5090
//! (12-minute memo): Whisper took 286 s on the Intel chip (flash attention
//! off) against 708 s on the processor, but Qwen3-ASR took 317 s on the Intel
//! chip against 202 s on the processor. So Whisper may pick an integrated
//! chip by itself and Qwen3-ASR may not.
//!
//! The environment variable [`DEVICE_ENV`] overrides the rule for tests on a
//! real PC: `cpu`, a part of the chip's name (`nvidia`, `intel`, `rtx`), or
//! the chip's position in the list that the engines log (`gpu:0`, `gpu:1`).
//!
//! Nothing here talks to ggml; the engines turn ggml's device list into
//! [`GpuDevice`] values and act on the [`Choice`].

use std::fmt;

/// Environment variable that overrides the automatic choice.
pub const DEVICE_ENV: &str = "MEETILY_ASR_DEVICE";

/// The two kinds of graphics chip ggml tells apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuKind {
    /// A card of its own with its own memory (ggml's `GPU`).
    Discrete,
    /// A chip that shares the computer's memory (ggml's `IGPU`).
    Integrated,
}

/// One graphics chip as ggml lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuDevice {
    /// ggml's backend device index (counts the processor too).
    pub index: usize,
    /// ggml's short name, such as `Vulkan1`.
    pub name: String,
    /// The driver's name for the chip, such as `NVIDIA GeForce RTX 5090`.
    pub description: String,
    pub kind: GpuKind,
    /// Memory in bytes, as the driver reports it (shared memory for an
    /// integrated chip).
    pub total_memory: u64,
}

/// What an engine's automatic choice may pick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoRule {
    /// A separate card, else an integrated chip, else the processor.
    AnyGraphicsChip,
    /// A separate card, else the processor: integrated chips are slower
    /// than the processor for this engine. They can still be asked for.
    SeparateCardOnly,
}

/// What the person (or a test) asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Preference {
    /// The rule in the crate documentation.
    Auto,
    /// No graphics chip at all.
    Cpu,
    /// The first chip, in the rule's order, whose name contains this text
    /// (compared without case).
    Named(String),
    /// The chip at this position of the device list (0 = first listed).
    Position(usize),
}

impl Preference {
    /// Reads a preference as written in [`DEVICE_ENV`]. Missing, empty and
    /// `auto` mean [`Preference::Auto`].
    pub fn parse(raw: Option<&str>) -> Self {
        let Some(text) = raw.map(str::trim).filter(|t| !t.is_empty()) else {
            return Self::Auto;
        };
        let lower = text.to_lowercase();
        match lower.as_str() {
            "auto" => return Self::Auto,
            "cpu" | "processor" | "none" => return Self::Cpu,
            _ => {}
        }
        let number = lower.strip_prefix("gpu:").unwrap_or(&lower);
        if let Ok(position) = number.parse::<usize>() {
            return Self::Position(position);
        }
        Self::Named(lower)
    }

    /// The preference set in [`DEVICE_ENV`] for this process.
    pub fn from_env() -> Self {
        Self::parse(std::env::var(DEVICE_ENV).ok().as_deref())
    }
}

/// Why the choice came out as it did (for the log).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reason {
    /// The automatic rule picked it.
    Auto,
    /// [`DEVICE_ENV`] asked for exactly this.
    Requested,
    /// [`DEVICE_ENV`] named a chip that is not in the list; the automatic
    /// rule was used instead.
    NotFound(String),
    /// There is no graphics chip with a working driver.
    NoGraphicsChip,
    /// Only integrated chips, which this engine runs faster without.
    IntegratedSlower,
}

/// Where the speech model will run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
    Gpu { device: GpuDevice, reason: Reason },
    Cpu { reason: Reason },
}

impl Choice {
    /// The chosen chip, if any.
    pub fn device(&self) -> Option<&GpuDevice> {
        match self {
            Self::Gpu { device, .. } => Some(device),
            Self::Cpu { .. } => None,
        }
    }
}

impl fmt::Display for Choice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let why = |reason: &Reason| match reason {
            Reason::Auto => "automatic".to_string(),
            Reason::Requested => format!("set by {DEVICE_ENV}"),
            Reason::NotFound(asked) => {
                format!("{DEVICE_ENV}={asked} matched no graphics chip, automatic")
            }
            Reason::NoGraphicsChip => "no graphics chip with a Vulkan driver".to_string(),
            Reason::IntegratedSlower => {
                "only integrated graphics, slower than the processor for this engine".to_string()
            }
        };
        match self {
            Self::Gpu { device, reason } => write!(
                f,
                "{} ({}, {}, {} MB) [{}]",
                device.description,
                device.name,
                match device.kind {
                    GpuKind::Discrete => "separate card",
                    GpuKind::Integrated => "integrated",
                },
                device.total_memory / (1024 * 1024),
                why(reason)
            ),
            Self::Cpu { reason } => write!(f, "processor [{}]", why(reason)),
        }
    }
}

/// One line per chip, for the log, with the position [`Preference::Position`]
/// refers to.
pub fn describe_list(devices: &[GpuDevice]) -> String {
    if devices.is_empty() {
        return "no graphics chips".to_string();
    }
    devices
        .iter()
        .enumerate()
        .map(|(position, d)| format!("gpu:{position} = {} ({})", d.description, d.name))
        .collect::<Vec<_>>()
        .join("; ")
}

/// Applies `preference` to `devices` (in ggml's order), with the automatic
/// rule [`AutoRule::AnyGraphicsChip`].
pub fn choose(devices: &[GpuDevice], preference: &Preference) -> Choice {
    choose_with(devices, preference, AutoRule::AnyGraphicsChip)
}

/// Applies `preference` to `devices` (in ggml's order). `rule` limits only
/// the automatic choice; a chip asked for by name or position is used.
pub fn choose_with(devices: &[GpuDevice], preference: &Preference, rule: AutoRule) -> Choice {
    match preference {
        Preference::Cpu => Choice::Cpu {
            reason: Reason::Requested,
        },
        Preference::Auto => automatic(devices, rule, Reason::Auto),
        Preference::Position(position) => match devices.get(*position) {
            Some(device) => Choice::Gpu {
                device: device.clone(),
                reason: Reason::Requested,
            },
            None => automatic(devices, rule, Reason::NotFound(format!("gpu:{position}"))),
        },
        Preference::Named(text) => {
            let matching: Vec<GpuDevice> = devices
                .iter()
                .filter(|d| {
                    d.description.to_lowercase().contains(text.as_str())
                        || d.name.to_lowercase().contains(text.as_str())
                })
                .cloned()
                .collect();
            match best(&matching) {
                Some(device) => Choice::Gpu {
                    device: device.clone(),
                    reason: Reason::Requested,
                },
                None => automatic(devices, rule, Reason::NotFound(text.clone())),
            }
        }
    }
}

fn automatic(devices: &[GpuDevice], rule: AutoRule, reason: Reason) -> Choice {
    let allowed: Vec<GpuDevice> = devices
        .iter()
        .filter(|d| rule == AutoRule::AnyGraphicsChip || d.kind == GpuKind::Discrete)
        .cloned()
        .collect();
    match best(&allowed) {
        Some(device) => Choice::Gpu {
            device: device.clone(),
            reason,
        },
        None => Choice::Cpu {
            reason: match reason {
                Reason::Auto if devices.is_empty() => Reason::NoGraphicsChip,
                Reason::Auto => Reason::IntegratedSlower,
                other => other,
            },
        },
    }
}

/// Separate cards before integrated chips, then more memory, then the
/// earlier listed.
fn best(devices: &[GpuDevice]) -> Option<&GpuDevice> {
    devices.iter().min_by_key(|d| {
        (
            match d.kind {
                GpuKind::Discrete => 0u8,
                GpuKind::Integrated => 1,
            },
            std::cmp::Reverse(d.total_memory),
            d.index,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1024 * 1024 * 1024;

    fn device(index: usize, description: &str, kind: GpuKind, gb: u64) -> GpuDevice {
        GpuDevice {
            index,
            name: format!("Vulkan{}", index - 1),
            description: description.to_string(),
            kind,
            total_memory: gb * GB,
        }
    }

    /// Richard's laptop: Vulkan lists the Intel chip first.
    fn laptop() -> Vec<GpuDevice> {
        vec![
            device(1, "Intel(R) Graphics", GpuKind::Integrated, 16),
            device(
                2,
                "NVIDIA GeForce RTX 5090 Laptop GPU",
                GpuKind::Discrete,
                24,
            ),
        ]
    }

    fn chosen(choice: &Choice) -> Option<&str> {
        choice.device().map(|d| d.description.as_str())
    }

    #[test]
    fn parse_reads_every_form() {
        assert_eq!(Preference::parse(None), Preference::Auto);
        assert_eq!(Preference::parse(Some("  ")), Preference::Auto);
        assert_eq!(Preference::parse(Some("AUTO")), Preference::Auto);
        assert_eq!(Preference::parse(Some("cpu")), Preference::Cpu);
        assert_eq!(Preference::parse(Some("Processor")), Preference::Cpu);
        assert_eq!(Preference::parse(Some("gpu:1")), Preference::Position(1));
        assert_eq!(Preference::parse(Some("0")), Preference::Position(0));
        assert_eq!(
            Preference::parse(Some(" Intel ")),
            Preference::Named("intel".to_string())
        );
    }

    #[test]
    fn auto_prefers_the_separate_card_even_when_listed_second() {
        let choice = choose(&laptop(), &Preference::Auto);
        assert_eq!(chosen(&choice), Some("NVIDIA GeForce RTX 5090 Laptop GPU"));
        assert!(matches!(
            choice,
            Choice::Gpu {
                reason: Reason::Auto,
                ..
            }
        ));
    }

    #[test]
    fn auto_uses_the_integrated_chip_when_it_is_the_only_one() {
        let devices = vec![device(
            1,
            "Intel(R) Arc(TM) Graphics",
            GpuKind::Integrated,
            8,
        )];
        let choice = choose(&devices, &Preference::Auto);
        assert_eq!(chosen(&choice), Some("Intel(R) Arc(TM) Graphics"));
    }

    #[test]
    fn auto_without_chips_uses_the_processor() {
        assert_eq!(
            choose(&[], &Preference::Auto),
            Choice::Cpu {
                reason: Reason::NoGraphicsChip
            }
        );
    }

    #[test]
    fn auto_picks_the_card_with_most_memory_then_the_first_listed() {
        let devices = vec![
            device(1, "Small card", GpuKind::Discrete, 8),
            device(2, "Big card", GpuKind::Discrete, 16),
            device(3, "Big twin", GpuKind::Discrete, 16),
        ];
        assert_eq!(
            chosen(&choose(&devices, &Preference::Auto)),
            Some("Big card")
        );
    }

    #[test]
    fn a_name_selects_the_integrated_chip_for_testing() {
        let choice = choose(&laptop(), &Preference::parse(Some("intel")));
        assert_eq!(chosen(&choice), Some("Intel(R) Graphics"));
        assert!(matches!(
            choice,
            Choice::Gpu {
                reason: Reason::Requested,
                ..
            }
        ));
        let by_ggml_name = choose(&laptop(), &Preference::parse(Some("vulkan1")));
        assert_eq!(
            chosen(&by_ggml_name),
            Some("NVIDIA GeForce RTX 5090 Laptop GPU")
        );
    }

    #[test]
    fn a_position_selects_that_chip() {
        let choice = choose(&laptop(), &Preference::parse(Some("gpu:0")));
        assert_eq!(chosen(&choice), Some("Intel(R) Graphics"));
    }

    #[test]
    fn an_unknown_request_falls_back_to_the_rule_and_says_so() {
        let choice = choose(&laptop(), &Preference::parse(Some("amd")));
        assert_eq!(chosen(&choice), Some("NVIDIA GeForce RTX 5090 Laptop GPU"));
        assert!(
            matches!(choice, Choice::Gpu { reason: Reason::NotFound(ref t), .. } if t == "amd")
        );

        let past_end = choose(&laptop(), &Preference::Position(5));
        assert!(
            matches!(past_end, Choice::Gpu { reason: Reason::NotFound(ref t), .. } if t == "gpu:5")
        );

        let nothing = choose(&[], &Preference::parse(Some("nvidia")));
        assert_eq!(
            nothing,
            Choice::Cpu {
                reason: Reason::NotFound("nvidia".to_string())
            }
        );
    }

    #[test]
    fn cpu_is_honoured_even_with_chips_present() {
        assert_eq!(
            choose(&laptop(), &Preference::Cpu),
            Choice::Cpu {
                reason: Reason::Requested
            }
        );
    }

    #[test]
    fn log_lines_name_the_chip_and_the_reason() {
        let choice = choose(&laptop(), &Preference::Auto);
        let line = choice.to_string();
        assert!(line.contains("RTX 5090"), "{line}");
        assert!(line.contains("separate card"), "{line}");
        assert!(line.contains("24576 MB"), "{line}");
        assert!(line.contains("automatic"), "{line}");
        assert_eq!(
            describe_list(&laptop()),
            "gpu:0 = Intel(R) Graphics (Vulkan0); gpu:1 = NVIDIA GeForce RTX 5090 Laptop GPU (Vulkan1)"
        );
        assert_eq!(describe_list(&[]), "no graphics chips");
        assert!(choose(&[], &Preference::Auto)
            .to_string()
            .contains("no graphics chip with a Vulkan driver"));
    }

    #[test]
    fn separate_card_only_still_takes_the_card() {
        let choice = choose_with(&laptop(), &Preference::Auto, AutoRule::SeparateCardOnly);
        assert_eq!(chosen(&choice), Some("NVIDIA GeForce RTX 5090 Laptop GPU"));
    }

    #[test]
    fn separate_card_only_prefers_the_processor_to_an_integrated_chip() {
        let intel_only = vec![device(1, "Intel(R) Graphics", GpuKind::Integrated, 16)];
        let choice = choose_with(&intel_only, &Preference::Auto, AutoRule::SeparateCardOnly);
        assert_eq!(
            choice,
            Choice::Cpu {
                reason: Reason::IntegratedSlower
            }
        );
        assert!(choice.to_string().contains("slower than the processor"));
        let none = choose_with(&[], &Preference::Auto, AutoRule::SeparateCardOnly);
        assert_eq!(
            none,
            Choice::Cpu {
                reason: Reason::NoGraphicsChip
            }
        );
    }

    #[test]
    fn separate_card_only_still_obeys_a_request_for_the_integrated_chip() {
        let intel_only = vec![device(1, "Intel(R) Graphics", GpuKind::Integrated, 16)];
        let choice = choose_with(
            &intel_only,
            &Preference::parse(Some("intel")),
            AutoRule::SeparateCardOnly,
        );
        assert_eq!(chosen(&choice), Some("Intel(R) Graphics"));
        let unknown = choose_with(
            &intel_only,
            &Preference::parse(Some("nvidia")),
            AutoRule::SeparateCardOnly,
        );
        assert_eq!(
            unknown,
            Choice::Cpu {
                reason: Reason::NotFound("nvidia".to_string())
            }
        );
    }
}
