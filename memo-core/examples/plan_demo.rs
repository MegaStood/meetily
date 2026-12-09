//! Shows what each splitting mode does to the same synthetic meeting, and
//! what different time spans cost in memory.
//!
//! Run with: `cargo run -p memo-core --example plan_demo`

use memo_core::chunking::{plan_chunks, Chunk, Ms, Seam, SpeechSpan, SplitMode, SplitterConfig};
use memo_core::memory::{bytes_to_gb, estimate, ModelProfile};

/// A made-up ten-minute meeting: ordinary back-and-forth, a three-minute
/// monologue with only breath pauses, forty seconds of nobody talking, and a
/// minute and a half of speech with no pause at all.
fn synthetic_meeting() -> (Vec<SpeechSpan>, Ms) {
    let mut spans = Vec::new();
    let mut now: Ms = 1_500;
    let mut say = |speech_ms: Ms, pause_ms: Ms| {
        spans.push(SpeechSpan::new(now, now + speech_ms));
        now += speech_ms + pause_ms;
    };

    // Back-and-forth: 4 to 9 s turns separated by 0.3 to 2.5 s.
    for turn in 0..30u64 {
        say(4_000 + (turn * 1_700) % 5_000, 300 + (turn * 900) % 2_200);
    }
    // Monologue: 12 s phrases separated by 250 ms breaths.
    for _ in 0..14 {
        say(12_000, 250);
    }
    // One last phrase, then everyone reads a document in silence for 40 s.
    say(12_000, 40_000);
    // Somebody talks for 90 s without drawing breath.
    say(90_000, 1_000);
    // Wrap-up.
    for turn in 0..10u64 {
        say(5_000 + (turn * 1_300) % 4_000, 600);
    }
    (spans, now)
}

fn describe(mode: SplitMode, chunks: &[Chunk], speech_ms: Ms) {
    let count = |wanted: fn(&Seam) -> bool| chunks.iter().filter(|c| wanted(&c.seam)).count();
    let sent_ms: Ms = chunks.iter().map(Chunk::duration_ms).sum();
    let longest = chunks.iter().map(Chunk::duration_ms).max().unwrap_or(0);
    let shortest = chunks.iter().map(Chunk::duration_ms).min().unwrap_or(0);

    println!(
        "{:<13} {:>6} {:>9.1} {:>9.1} {:>9.1} {:>7} {:>8} {:>9} {:>9.0}%",
        format!("{mode:?}"),
        chunks.len(),
        sent_ms as f64 / chunks.len().max(1) as f64 / 1000.0,
        shortest as f64 / 1000.0,
        longest as f64 / 1000.0,
        count(|s| matches!(s, Seam::Pause { .. })),
        count(|s| matches!(s, Seam::Overlap { .. })),
        count(|s| matches!(s, Seam::HardCut)),
        sent_ms as f64 / speech_ms as f64 * 100.0,
    );
}

fn main() {
    let (speech, total_ms) = synthetic_meeting();
    let speech_ms: Ms = speech.iter().map(SpeechSpan::duration_ms).sum();
    println!(
        "Synthetic meeting: {:.1} min long, {:.1} min of speech in {} spans\n",
        total_ms as f64 / 60_000.0,
        speech_ms as f64 / 60_000.0,
        speech.len()
    );

    println!(
        "{:<13} {:>6} {:>9} {:>9} {:>9} {:>7} {:>8} {:>9} {:>10}",
        "mode", "chunks", "mean s", "min s", "max s", "pause", "overlap", "hard cut", "audio sent"
    );
    for mode in [
        SplitMode::Hybrid,
        SplitMode::PauseSplit,
        SplitMode::FixedOverlap,
    ] {
        let config = SplitterConfig {
            mode,
            ..SplitterConfig::default()
        };
        let chunks = plan_chunks(&config, &speech, total_ms).expect("default settings are valid");
        describe(mode, &chunks, speech_ms);
    }
    println!("\n\"audio sent\" is relative to the speech in the recording: above 100% means");
    println!("silence or repeated audio is also sent to the model.\n");

    println!("Hybrid mode at different time spans:");
    println!(
        "{:>7} {:>7} {:>8} {:>9} {:>12} {:>12} {:>10}",
        "span s", "chunks", "overlap", "ctx tok", "decoder GB", "encoder GB", "total GB"
    );
    let profile = ModelProfile::QWEN3_ASR_1_7B;
    for span_secs in [30, 60, 120, 300] {
        let config = SplitterConfig::hybrid_with_span_secs(span_secs);
        let chunks = plan_chunks(&config, &speech, total_ms).expect("span is within range");
        let overlaps = chunks
            .iter()
            .filter(|c| matches!(c.seam, Seam::Overlap { .. }))
            .count();
        let memory = estimate(&profile, config.max_chunk_ms(), 1);
        println!(
            "{:>7} {:>7} {:>8} {:>9} {:>12.2} {:>12.2} {:>10.1}",
            span_secs,
            chunks.len(),
            overlaps,
            memory.context_tokens,
            bytes_to_gb(memory.decoder_cache_bytes),
            bytes_to_gb(memory.encoder_peak_bytes),
            bytes_to_gb(memory.total_bytes()),
        );
    }
    println!(
        "\nMemory is an estimate for {} with one earlier chunk kept as context.",
        profile.name
    );
}
