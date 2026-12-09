# memo-core

Engine-independent building blocks for turning a long recording into a
word-for-word memo. Nothing here touches audio devices, models or the UI, so
the whole crate builds and tests in seconds on any machine.

| Module | What it does |
| --- | --- |
| `chunking` | Decides where a recording is cut into pieces for the speech model |
| `stitch` | Joins the text of two pieces that share audio, keeping repeated words once |
| `memory` | Estimates the memory a given piece length needs |

## Splitting modes

All three implement `ChunkPlanner`, so they can be swapped and compared on the
same audio. A planner only sees *when* speech happens (spans from a voice
detector) and returns chunk boundaries in milliseconds.

| Mode | How it cuts | Modelled on |
| --- | --- | --- |
| `hybrid` (default) | Packs speech into chunks of up to the time span, cuts only at pauses, overlaps as a last resort | this crate |
| `pause_split` | Ends a chunk at every 2 s silence, splits anything over 25 s | Meetily's file import |
| `fixed_overlap` | Cuts every 60 s regardless of content, with 4 s shared between neighbours | CapsWriter-Offline |

### Hybrid mode

- A silence of `max_inner_gap_ms` (5 s) or more always ends a chunk and is not
  sent to the model.
- Otherwise speech is packed up to `target_span_ms` (60 s, accepted range 10 to
  300 s). When a chunk has to end, the planner searches the last third of the
  span for the latest pause of at least 2 s, then 0.5 s, then 0.2 s
  (`pause_ladder_ms`). If the last third has none, it repeats the search
  earlier in the span.
- If speech has no usable pause at all, the chunk is cut at the full span and
  the next one starts `overlap_ms` (4 s) earlier. Only these seams need
  stitching, and each chunk's `seam` field says which kind it is.

```rust
use memo_core::chunking::{plan_chunks, SpeechSpan, SplitterConfig};

let speech = vec![SpeechSpan::new(1_000, 48_000), SpeechSpan::new(49_200, 95_000)];
let config = SplitterConfig::hybrid_with_span_secs(60);
let chunks = plan_chunks(&config, &speech, 96_000)?;
for chunk in &chunks {
    let samples = &audio_16k[chunk.sample_range(16_000)];
    // transcribe `samples`, then join the text according to `chunk.seam`
}
```

## Trying it

```sh
cargo test -p memo-core
cargo run -p memo-core --example plan_demo
```

The example runs all three modes on a synthetic meeting and prints the memory
estimate for several time spans.

## Not here yet

Running the voice detector, calling a speech model and writing the memo file
belong to the application crate. This crate is not wired into Meetily's import
pipeline yet.

## Credits

The fixed-overlap mode and the text stitching follow
[CapsWriter-Offline](https://github.com/HaujetZhao/CapsWriter-Offline) (MIT).
The pause-split mode follows Meetily's own file import.
