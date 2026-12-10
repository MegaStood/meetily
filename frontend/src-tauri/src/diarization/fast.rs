//! The "Fast" speaker engine: the `polyvoice` crate (MIT).
//!
//! Neural speech segmentation, WeSpeaker ResNet34 voice embeddings and VBx
//! clustering, all INT8 on polyvoice's own CPU kernels, so it does not touch
//! the app's ONNX Runtime. About 60 times faster than real time on a 4-core
//! processor. Its model files (about 8.4 MB) ship in `resources/diarization/`.

use std::path::Path;
use std::time::Instant;

use anyhow::{anyhow, Context, Result};
use memo_core::speakers::SpeakerTurn;

use super::turns::{log_turns, to_turns};
use super::SAMPLE_RATE;

/// Folder of the bundled model files, relative to the app's resources.
pub const MODELS_RESOURCE_DIR: &str = "resources/diarization";

/// Longest recording accepted, in hours. The crate's own default is one hour.
const MAX_HOURS: usize = 6;

/// Finds who spoke when in 16 kHz mono `audio`. Speakers are numbered from 1
/// in the order they first speak. Blocking and CPU-heavy (about a minute per
/// hour of audio on a laptop): call it from a blocking task.
pub fn diarize(models_dir: &Path, audio: &[f32]) -> Result<Vec<SpeakerTurn>> {
    use polyvoice::models::ModelRegistry;
    use polyvoice::types::{Profile, SampleRate};
    use polyvoice::{Pipeline, PipelineConfig};

    let started = Instant::now();
    let registry = ModelRegistry::with_local_dir(models_dir)
        .with_context(|| format!("Speaker models missing in {}", models_dir.display()))?;
    let mut config = PipelineConfig::default();
    config.profile = Profile::Balanced;
    // VBx clustering reads its PLDA parameters from the same folder.
    config.vbx_plda_dir = Some(models_dir.to_path_buf());
    let pipeline = Pipeline::builder()
        .config(config)
        .with_models_from(registry)
        .max_audio_samples(MAX_HOURS * 3600 * SAMPLE_RATE as usize)
        .build()
        .map_err(|e| anyhow!("Speaker models could not be loaded: {}", e))?;
    let rate = SampleRate::new(SAMPLE_RATE).expect("16 kHz is a valid rate");
    let result = pipeline
        .run(audio, rate)
        .map_err(|e| anyhow!("Finding speakers failed: {}", e))?;

    let turns = to_turns(
        result
            .turns
            .iter()
            .map(|t| (t.time.start, t.time.end, t.speaker.0)),
    );
    log_turns("Fast (polyvoice)", &turns, audio.len(), started.elapsed());
    Ok(turns)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diarization::turns::{count_speakers, read_test_wav};

    /// Runs polyvoice on a WAV file. Needs the model files and a 16 kHz mono
    /// 16-bit WAV:
    /// `MEETILY_DIARIZATION_MODELS=<dir> MEETILY_DIARIZATION_WAV=<file>
    ///  cargo test -p meetily --lib diarization::fast -- --ignored`
    #[test]
    #[ignore]
    fn real_models_find_speakers() {
        let dir = std::env::var("MEETILY_DIARIZATION_MODELS").expect("models dir");
        let audio = read_test_wav();
        let turns = diarize(Path::new(&dir), &audio).unwrap();
        assert!(count_speakers(&turns) >= 2, "{turns:?}");
    }
}
