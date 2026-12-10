//! Speaker diarization: finding who spoke when, so transcript rows can be
//! labelled "Speaker 1", "Speaker 2", ...
//!
//! The work is done by the `polyvoice` crate (MIT): neural speech
//! segmentation, WeSpeaker ResNet34 voice embeddings and VBx clustering,
//! which also decides how many people there are. It runs on its own
//! hand-written CPU kernels, so it does not touch the app's ONNX Runtime.
//!
//! Its model files (about 8.7 MB) ship with the app as resources, in
//! `resources/diarization/`, so labels work offline from the first run.
//!
//! The pure part, turning the diarizer's output into numbered
//! [`SpeakerTurn`]s, lives in [`to_turns`] and is unit tested here; how turns
//! shape the pieces sent to the speech model is in `memo_core::speakers`.

use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{anyhow, Context, Result};
use log::info;
use memo_core::chunking::Ms;
use memo_core::speakers::{number_by_first_appearance, SpeakerTurn};
use tauri::{AppHandle, Manager, Runtime};

pub mod commands;

/// Sample rate the diarizer expects (the same as every engine in the app).
pub const SAMPLE_RATE: u32 = 16_000;

/// Longest recording accepted, in hours. The crate's own default is one hour.
const MAX_HOURS: usize = 6;

/// Folder of the bundled model files, relative to the app's resources.
pub const MODELS_RESOURCE_DIR: &str = "resources/diarization";

/// Where the bundled model files are on this machine.
pub fn models_dir<R: Runtime>(app: &AppHandle<R>) -> Result<PathBuf> {
    app.path()
        .resolve(MODELS_RESOURCE_DIR, tauri::path::BaseDirectory::Resource)
        .map_err(|e| anyhow!("Speaker models folder not found: {}", e))
}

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
    info!(
        "Diarization: {} speakers, {} turns, {:.1}s of audio in {:.1}s",
        count_speakers(&turns),
        turns.len(),
        audio.len() as f64 / f64::from(SAMPLE_RATE),
        started.elapsed().as_secs_f64()
    );
    // Times and speaker numbers only, never meeting content.
    info!(
        "Diarization turns: {}",
        describe_turns(&turns, LOGGED_TURNS)
    );
    Ok(turns)
}

/// Turns `(start_s, end_s, cluster)` triples into turns in milliseconds,
/// numbered by first appearance. Empty, reversed or non-finite turns are
/// dropped.
pub fn to_turns(raw: impl IntoIterator<Item = (f64, f64, u32)>) -> Vec<SpeakerTurn> {
    let to_ms = |s: f64| (s.max(0.0) * 1000.0).round() as Ms;
    let turns: Vec<SpeakerTurn> = raw
        .into_iter()
        .filter(|(start, end, _)| start.is_finite() && end.is_finite() && end > start)
        .map(|(start, end, speaker)| SpeakerTurn::new(to_ms(start), to_ms(end), speaker))
        .filter(|t| t.duration_ms() > 0)
        .collect();
    number_by_first_appearance(&turns)
}

/// How many turns the log shows at most.
const LOGGED_TURNS: usize = 40;

/// `"0.0-3.6 S1, 4.4-8.1 S1, ..."` for the first `limit` turns.
pub fn describe_turns(turns: &[SpeakerTurn], limit: usize) -> String {
    let mut text: Vec<String> = turns
        .iter()
        .take(limit)
        .map(|t| {
            format!(
                "{:.1}-{:.1} S{}",
                t.start_ms as f64 / 1000.0,
                t.end_ms as f64 / 1000.0,
                t.speaker
            )
        })
        .collect();
    if turns.len() > limit {
        text.push(format!("... {} more", turns.len() - limit));
    }
    text.join(", ")
}

/// Number of different speakers among `turns`.
pub fn count_speakers(turns: &[SpeakerTurn]) -> usize {
    let mut speakers: Vec<u32> = turns.iter().map(|t| t.speaker).collect();
    speakers.sort_unstable();
    speakers.dedup();
    speakers.len()
}

/// Runs [`diarize`] on a blocking thread and hands `audio` back.
///
/// Failure is not fatal for a transcription job: the caller gets the error
/// and carries on without labels.
pub async fn find_speakers<R: Runtime>(
    app: &AppHandle<R>,
    audio: Vec<f32>,
) -> (Result<Vec<SpeakerTurn>>, Vec<f32>) {
    let dir = match models_dir(app) {
        Ok(dir) => dir,
        Err(e) => return (Err(e), audio),
    };
    let joined = tokio::task::spawn_blocking(move || {
        let turns = diarize(&dir, &audio);
        (turns, audio)
    })
    .await;
    match joined {
        Ok(pair) => pair,
        // The audio went down with the task; callers only use it to slice
        // pieces, and an empty recording yields none.
        Err(e) => (
            Err(anyhow!("Finding speakers stopped unexpectedly: {}", e)),
            Vec::new(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turns_are_in_milliseconds_and_numbered_by_first_appearance() {
        let turns = to_turns([(3.0, 4.5, 0), (0.25, 2.0, 5), (5.0, 6.0, 5)]);
        assert_eq!(
            turns,
            vec![
                SpeakerTurn::new(250, 2_000, 1),
                SpeakerTurn::new(3_000, 4_500, 2),
                SpeakerTurn::new(5_000, 6_000, 1),
            ]
        );
        assert_eq!(count_speakers(&turns), 2);
    }

    #[test]
    fn turns_are_described_with_times_and_numbers_only() {
        let turns = vec![
            SpeakerTurn::new(0, 3_600, 1),
            SpeakerTurn::new(4_380, 8_080, 2),
            SpeakerTurn::new(9_000, 9_500, 1),
        ];
        assert_eq!(
            describe_turns(&turns, 5),
            "0.0-3.6 S1, 4.4-8.1 S2, 9.0-9.5 S1"
        );
        assert_eq!(describe_turns(&turns, 1), "0.0-3.6 S1, ... 2 more");
        assert_eq!(describe_turns(&[], 5), "");
    }

    #[test]
    fn broken_turns_are_dropped() {
        let turns = to_turns([
            (1.0, 1.0, 0),
            (2.0, 1.0, 0),
            (f64::NAN, 3.0, 0),
            (-0.5, 0.5, 1),
        ]);
        assert_eq!(turns, vec![SpeakerTurn::new(0, 500, 1)]);
    }

    /// Runs the real diarizer on a WAV file. Needs the model files and a
    /// 16 kHz mono 16-bit WAV:
    /// `MEETILY_DIARIZATION_MODELS=<dir> MEETILY_DIARIZATION_WAV=<file>
    ///  cargo test -p meetily --lib diarization -- --ignored`
    #[test]
    #[ignore]
    fn real_models_find_speakers() {
        let dir = std::env::var("MEETILY_DIARIZATION_MODELS").expect("models dir");
        let wav = std::env::var("MEETILY_DIARIZATION_WAV").expect("wav file");
        let bytes = std::fs::read(wav).unwrap();
        // Plain 44-byte header WAV, as ffmpeg writes it.
        let audio: Vec<f32> = bytes[44..]
            .chunks_exact(2)
            .map(|b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0)
            .collect();
        let turns = diarize(Path::new(&dir), &audio).unwrap();
        assert!(count_speakers(&turns) >= 2, "{turns:?}");
    }
}
