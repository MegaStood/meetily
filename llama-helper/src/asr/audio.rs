//! Reading the audio the app hands over.
//!
//! The app writes one piece of speech as raw 32-bit float samples (little
//! endian, mono, 16 kHz) to a temporary file and sends its path. A file keeps
//! megabytes of samples out of the JSON line protocol.

use std::path::Path;

use anyhow::{bail, Context, Result};

/// Sample rate Qwen3-ASR's audio encoder expects.
pub const SAMPLE_RATE: u32 = 16_000;

/// Turns raw little-endian f32 bytes into samples.
pub fn samples_from_bytes(bytes: &[u8]) -> Result<Vec<f32>> {
    if bytes.is_empty() {
        bail!("the audio is empty");
    }
    if bytes.len() % 4 != 0 {
        bail!(
            "the audio has {} bytes, which is not a whole number of samples",
            bytes.len()
        );
    }
    let samples: Vec<f32> = bytes
        .chunks_exact(4)
        .map(|chunk| f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect();
    if samples.iter().any(|sample| !sample.is_finite()) {
        bail!("the audio contains values that are not numbers");
    }
    Ok(samples)
}

/// Reads a raw f32 sample file written by the app.
pub fn read_samples(path: &Path) -> Result<Vec<f32>> {
    let bytes = std::fs::read(path)
        .with_context(|| format!("cannot read audio file {}", path.display()))?;
    samples_from_bytes(&bytes).with_context(|| format!("audio file {}", path.display()))
}

/// Length of the samples in seconds.
pub fn duration_secs(samples: &[f32]) -> f32 {
    samples.len() as f32 / SAMPLE_RATE as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes_of(samples: &[f32]) -> Vec<u8> {
        samples
            .iter()
            .flat_map(|sample| sample.to_le_bytes())
            .collect()
    }

    #[test]
    fn samples_survive_the_round_trip() {
        let samples = [0.0f32, 0.5, -1.0, 0.25];
        assert_eq!(samples_from_bytes(&bytes_of(&samples)).unwrap(), samples);
    }

    #[test]
    fn broken_audio_is_refused_with_a_reason() {
        assert!(samples_from_bytes(&[])
            .unwrap_err()
            .to_string()
            .contains("empty"));
        assert!(samples_from_bytes(&[0, 0, 0])
            .unwrap_err()
            .to_string()
            .contains("whole number"));
        assert!(samples_from_bytes(&bytes_of(&[f32::NAN]))
            .unwrap_err()
            .to_string()
            .contains("not numbers"));
    }

    #[test]
    fn a_missing_file_names_the_path() {
        let error = read_samples(Path::new("/no/such/piece.f32")).unwrap_err();
        assert!(format!("{error:#}").contains("piece.f32"));
    }

    #[test]
    fn a_file_is_read_back() {
        let path = std::env::temp_dir().join(format!(
            "llama-helper-audio-test-{}.f32",
            std::process::id()
        ));
        std::fs::write(&path, bytes_of(&[0.1, 0.2, 0.3])).unwrap();
        let samples = read_samples(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(samples, vec![0.1, 0.2, 0.3]);
    }

    #[test]
    fn duration_follows_the_sample_rate() {
        assert_eq!(duration_secs(&vec![0.0; 32_000]), 2.0);
    }
}
