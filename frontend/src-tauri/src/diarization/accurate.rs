//! The "Accurate" speaker engine: the `speakrs` crate (Apache-2.0).
//!
//! The pyannote community-1 recipe (segmentation-3.0, WeSpeaker ResNet34
//! embeddings, VBx clustering) at full precision. In the app it runs only on
//! a graphics chip ([`super::device`]):
//! - an Nvidia RTX card, with speakrs's own CUDA kernels: needs the Nvidia
//!   driver and nothing else (no CUDA toolkit, cuDNN or cuBLAS);
//! - any DirectX 12 chip on Windows, through ONNX Runtime's DirectML provider
//!   (the vendored speakrs patch), with ONNX models downloaded on first use
//!   ([`super::directml_models`]).
//!
//! On a 4-core processor the same engine runs at about real time, too slow to
//! offer; the tests use that mode because the build machines have no graphics
//! chip. The CUDA and processor modes share bundled safetensors weights
//! (about 32 MB) in `resources/diarization-accurate/`.

use std::path::Path;
use std::time::Instant;

use anyhow::{anyhow, Result};
use memo_core::speakers::SpeakerTurn;
use speakrs::{ExecutionMode, OwnedDiarizationPipeline};

use super::turns::{log_turns, to_turns_from_names};

/// Folder of the bundled model files, relative to the app's resources.
pub const MODELS_RESOURCE_DIR: &str = "resources/diarization-accurate";

/// Where the engine runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Device {
    /// The first Nvidia card, through CUDA (bundled safetensors weights).
    Cuda,
    /// A DirectX 12 chip through DirectML (downloaded ONNX models).
    DirectMl { adapter: u32 },
    /// The processor (tests only: about real time on 4 cores).
    #[cfg_attr(not(test), allow(dead_code))]
    Processor,
}

impl Device {
    pub fn mode(self) -> ExecutionMode {
        match self {
            Device::Cuda => ExecutionMode::Cuda,
            Device::DirectMl { adapter } => ExecutionMode::DirectMl { adapter },
            Device::Processor => ExecutionMode::Cpu,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Device::Cuda => "Accurate (speakrs, CUDA)",
            Device::DirectMl { .. } => "Accurate (speakrs, DirectML)",
            Device::Processor => "Accurate (speakrs, processor)",
        }
    }

    /// Whether the models are the downloaded ONNX files rather than the
    /// bundled weights.
    pub fn uses_onnx_models(self) -> bool {
        matches!(self, Device::DirectMl { .. })
    }
}

/// Finds who spoke when in 16 kHz mono `audio`, numbering speakers from 1 in
/// the order they first speak. Blocking: call it from a blocking task.
pub fn diarize(models_dir: &Path, audio: &[f32], device: Device) -> Result<Vec<SpeakerTurn>> {
    let started = Instant::now();
    let mut pipeline = OwnedDiarizationPipeline::from_dir(models_dir, device.mode())
        .map_err(|e| anyhow!("Accurate speaker models could not be loaded: {}", e))?;
    let result = pipeline
        .run(audio)
        .map_err(|e| anyhow!("Finding speakers (Accurate) failed: {}", e))?;
    let turns = to_turns_from_names(
        result
            .segments
            .iter()
            .map(|s| (s.start, s.end, s.speaker.as_str())),
    );
    log_turns(device.label(), &turns, audio.len(), started.elapsed());
    Ok(turns)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diarization::turns::{count_speakers, read_test_wav};

    #[test]
    fn devices_map_to_speakrs_modes() {
        assert_eq!(Device::Cuda.mode(), ExecutionMode::Cuda);
        assert_eq!(
            Device::DirectMl { adapter: 1 }.mode(),
            ExecutionMode::DirectMl { adapter: 1 }
        );
        assert_eq!(Device::Processor.mode(), ExecutionMode::Cpu);
        assert!(Device::DirectMl { adapter: 0 }.uses_onnx_models());
        assert!(!Device::Cuda.uses_onnx_models());
    }

    /// Off Windows the build has no DirectML backend: asking for it is an
    /// error the caller turns into Fast, never a panic.
    #[cfg(not(target_os = "windows"))]
    #[test]
    fn directml_without_the_backend_is_an_error() {
        let bundled = Path::new(env!("CARGO_MANIFEST_DIR")).join(MODELS_RESOURCE_DIR);
        let error = diarize(&bundled, &[0.0; 16_000], Device::DirectMl { adapter: 0 }).unwrap_err();
        assert!(error.to_string().contains("directml"), "{error}");
    }

    #[test]
    fn missing_models_are_an_error_not_a_panic() {
        let empty = std::env::temp_dir().join("meetily-no-speakrs-models");
        let _ = std::fs::create_dir_all(&empty);
        let audio = vec![0.0f32; 16_000];
        let error = diarize(&empty, &audio, Device::Processor).unwrap_err();
        assert!(error.to_string().contains("could not be loaded"), "{error}");
    }

    /// Runs speakrs on the processor on a WAV file. Needs the model files and
    /// a 16 kHz mono 16-bit WAV:
    /// `MEETILY_DIARIZATION_ACCURATE_MODELS=<dir> MEETILY_DIARIZATION_WAV=<file>
    ///  cargo test -p meetily --lib diarization::accurate -- --ignored`
    #[test]
    #[ignore]
    fn real_models_find_speakers_on_the_processor() {
        let dir = std::env::var("MEETILY_DIARIZATION_ACCURATE_MODELS").expect("models dir");
        let audio = read_test_wav();
        let turns = diarize(Path::new(&dir), &audio, Device::Processor).unwrap();
        assert!(count_speakers(&turns) >= 2, "{turns:?}");
    }
}
