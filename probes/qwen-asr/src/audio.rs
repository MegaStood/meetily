//! WAV loading for the probe. Qwen3-ASR's audio encoder expects 16 kHz mono f32.
//! Resampling is deliberately out of scope here (convert inputs with ffmpeg first);
//! in Meetily the existing pipeline already resamples to 16 kHz.

use anyhow::{bail, Context, Result};
use std::path::Path;

pub const SAMPLE_RATE: u32 = 16_000;

/// Load a 16 kHz WAV (mono, or multi-channel averaged to mono) as f32 in [-1, 1].
pub fn load_wav_16k_mono(path: &Path) -> Result<Vec<f32>> {
    let reader = hound::WavReader::open(path).with_context(|| format!("open {}", path.display()))?;
    let spec = reader.spec();
    if spec.sample_rate != SAMPLE_RATE {
        bail!(
            "{} is {} Hz; convert to {} Hz first (e.g. ffmpeg -ar 16000 -ac 1)",
            path.display(),
            spec.sample_rate,
            SAMPLE_RATE
        );
    }
    let interleaved: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader.into_samples::<f32>().collect::<Result<_, _>>()?,
        hound::SampleFormat::Int => {
            let scale = 1.0 / (1i64 << (spec.bits_per_sample - 1)) as f32;
            reader
                .into_samples::<i32>()
                .map(|s| s.map(|v| v as f32 * scale))
                .collect::<Result<_, _>>()?
        }
    };
    Ok(downmix(&interleaved, spec.channels as usize))
}

/// Average interleaved channels into mono.
pub fn downmix(interleaved: &[f32], channels: usize) -> Vec<f32> {
    if channels <= 1 {
        return interleaved.to_vec();
    }
    interleaved
        .chunks_exact(channels)
        .map(|frame| frame.iter().sum::<f32>() / channels as f32)
        .collect()
}

/// First `seconds` of audio (or all of it if shorter).
pub fn take_seconds(samples: &[f32], seconds: f32) -> &[f32] {
    let n = ((seconds * SAMPLE_RATE as f32) as usize).min(samples.len());
    &samples[..n]
}

pub fn duration_secs(samples: &[f32]) -> f32 {
    samples.len() as f32 / SAMPLE_RATE as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_wav(path: &Path, rate: u32, channels: u16, data: &[i16]) {
        let spec = hound::WavSpec {
            channels,
            sample_rate: rate,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut w = hound::WavWriter::create(path, spec).unwrap();
        for s in data {
            w.write_sample(*s).unwrap();
        }
        w.finalize().unwrap();
    }

    #[test]
    fn loads_mono_int16_scaled() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.wav");
        write_wav(&p, 16_000, 1, &[0, 16384, -32768]);
        let s = load_wav_16k_mono(&p).unwrap();
        assert_eq!(s, vec![0.0, 0.5, -1.0]);
    }

    #[test]
    fn downmixes_stereo() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("b.wav");
        write_wav(&p, 16_000, 2, &[16384, 0, -16384, -16384]);
        let s = load_wav_16k_mono(&p).unwrap();
        assert_eq!(s, vec![0.25, -0.5]);
    }

    #[test]
    fn rejects_wrong_rate() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("c.wav");
        write_wav(&p, 44_100, 1, &[0; 10]);
        assert!(load_wav_16k_mono(&p).is_err());
    }

    #[test]
    fn take_and_duration() {
        let s = vec![0.0; 48_000];
        assert_eq!(duration_secs(&s), 3.0);
        assert_eq!(take_seconds(&s, 1.5).len(), 24_000);
        assert_eq!(take_seconds(&s, 10.0).len(), 48_000);
    }
}
