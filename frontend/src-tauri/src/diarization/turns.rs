//! Turning a diarizer's output into numbered [`SpeakerTurn`]s, and describing
//! them in the log. Pure, shared by both speaker engines.

use std::collections::HashMap;
use std::time::Duration;

use log::info;
use memo_core::chunking::Ms;
use memo_core::speakers::{number_by_first_appearance, SpeakerTurn};

use super::SAMPLE_RATE;

/// How many turns the log shows at most.
const LOGGED_TURNS: usize = 40;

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

/// Like [`to_turns`] for diarizers that name their speakers with text
/// (`"SPEAKER_00"`): each distinct name becomes a number, then the turns are
/// numbered by first appearance as usual.
pub fn to_turns_from_names<'a>(
    raw: impl IntoIterator<Item = (f64, f64, &'a str)>,
) -> Vec<SpeakerTurn> {
    let mut ids: HashMap<&'a str, u32> = HashMap::new();
    let numbered: Vec<(f64, f64, u32)> = raw
        .into_iter()
        .map(|(start, end, name)| {
            let next = ids.len() as u32;
            (start, end, *ids.entry(name).or_insert(next))
        })
        .collect();
    to_turns(numbered)
}

/// Number of different speakers among `turns`.
pub fn count_speakers(turns: &[SpeakerTurn]) -> usize {
    let mut speakers: Vec<u32> = turns.iter().map(|t| t.speaker).collect();
    speakers.sort_unstable();
    speakers.dedup();
    speakers.len()
}

/// `"0.0-3.6 S1, 4.4-8.1 S2, ..."` for the first `limit` turns.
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

/// Writes what an engine found to the log: counts, speed, and the first turns
/// (times and speaker numbers only, never meeting content).
pub fn log_turns(engine: &str, turns: &[SpeakerTurn], samples: usize, took: Duration) {
    info!(
        "Diarization ({}): {} speakers, {} turns, {:.1}s of audio in {:.1}s",
        engine,
        count_speakers(turns),
        turns.len(),
        samples as f64 / f64::from(SAMPLE_RATE),
        took.as_secs_f64()
    );
    info!("Diarization turns: {}", describe_turns(turns, LOGGED_TURNS));
}

/// The audio of the WAV named by `MEETILY_DIARIZATION_WAV`, for the ignored
/// tests that run real models. A plain 44-byte-header 16 kHz mono 16-bit WAV,
/// as ffmpeg writes it.
#[cfg(test)]
pub fn read_test_wav() -> Vec<f32> {
    let wav = std::env::var("MEETILY_DIARIZATION_WAV").expect("wav file");
    let bytes = std::fs::read(wav).unwrap();
    bytes[44..]
        .chunks_exact(2)
        .map(|b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0)
        .collect()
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
    fn named_speakers_become_numbers_in_order_of_first_speech() {
        let turns = to_turns_from_names([
            (4.0, 6.0, "SPEAKER_00"),
            (0.0, 3.0, "SPEAKER_01"),
            (7.0, 8.0, "SPEAKER_01"),
            (9.0, 9.0, "SPEAKER_02"), // empty: dropped
        ]);
        assert_eq!(
            turns,
            vec![
                SpeakerTurn::new(0, 3_000, 1),
                SpeakerTurn::new(4_000, 6_000, 2),
                SpeakerTurn::new(7_000, 8_000, 1),
            ]
        );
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
}
