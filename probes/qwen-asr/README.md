# Qwen3-ASR probe (llama-cpp-2 `mtmd`)

Standalone check that Qwen3-ASR-1.7B transcribes through the same Rust binding
Meetily's `llama-helper` uses. Kept outside the Cargo workspace so it builds
without the Tauri crate.

## Run

```bash
# models: ggml-org/Qwen3-ASR-1.7B-GGUF (Qwen3-ASR-1.7B-Q8_0.gguf + mmproj-Qwen3-ASR-1.7B-Q8_0.gguf)
cargo build --release
target/release/qwen-asr-probe --model ~/models/Qwen3-ASR-1.7B-Q8_0.gguf \
  --mmproj ~/models/mmproj-Qwen3-ASR-1.7B-Q8_0.gguf --wav clip16k.wav \
  [--seconds 60] [--language Chinese] [--context "names, terms"] [--n-ctx 4096] [--threads 4]
cargo test --release   # unit tests (audio, prompt, metrics, engine helpers)
```

Input must be 16 kHz WAV (`ffmpeg -i in -ar 16000 -ac 1 out.wav`). Output is one JSON line.
`scripts/` builds test clips from public data (FLEURS dev, ASCEND test) and runs/prints them.

## Findings (2026-12-09, Linux cloud VM, 4 vCPU, CPU only, Q8_0)

**Meetily's pin `llama-cpp-2 =0.1.146` does not work for Qwen3-ASR.** Its bundled
llama.cpp has an early `qwen3a` graph (no 100-frame conv chunking, Whisper
preprocessor, `<|audio_bos|>` markers the model lacks). The model runs but answers
`language None` (hears no speech); forcing English yields "This is for you." twice.
**0.1.147 is the first release that works**; `llama-helper` compiles against it with
no code changes. This probe only needed two new `MtmdContextParams` fields.

Error = WER for Latin words + CER for CJK chars, case and punctuation ignored.
Clips are consecutive FLEURS dev utterances cut at an utterance boundary.

| Clip | Length | Error | RTF | Prompt tokens |
| --- | --- | --- | --- | --- |
| English | 30 / 56 / 117 s | 4.3 / 4.5 / 5.3 % | 0.56 / 0.57 / 0.60 | 418 / 743 / 1549 |
| Mandarin | 30 / 54 / 114 s | 4.3 / 3.4 / 5.4 % | 0.52 / 0.50 / 0.51 | 405 / 730 / 1497 |
| Cantonese | 23 / 59 / 119 s | 0.0 / 3.4 / 5.7 % | 0.50 / 0.49 / 0.57 | 314 / 782 / 1562 |
| Mixed zh-en (ASCEND), auto language | 30 / 60 / 120 s | 82 / 103 / 374 % | 0.64 / 0.92 / 2.53 | |
| Mixed zh-en, `--language Chinese` | 30 / 60 / 120 s | 26 / 19 / 17 % | 0.60 / 0.66 / 0.73 | |

- Audio costs ~13 tokens/s; one pass handles 120 s with no visible quality drop.
- Mixed speech: auto-detect picks English, **translates** the Chinese and then falls
  into repetition loops (hit the token cap at 120 s). Forcing `Chinese` keeps both
  languages verbatim. ASCEND is casual, fragmented dialogue and its references
  spell acronyms as letters, so 17-26 % overstates the real error.
- Context prompt works: `--context "Local beers: Manta, Number One. Auckland harbours."`
  fixed the names, English 30 s error 4.3 % -> 1.4 %.
- Peak RSS 2.8-3.1 GB. Dominated by the Q8_0 weights (2.1 GB + 0.36 GB mmproj, mmapped)
  and KV cache sized by `n_ctx` (4096 -> ~3.1 GB, 1024 -> 2.78 GB, 2048 at 117 s -> 2.9 GB).
  Span length barely moves it (+16 MB from 30 to 120 s at fixed `n_ctx`).
- Speed: prefill (encoder + prompt) ~0.26 s per audio second; decode ~80 ms/token.
  Q4 quantisation and a GPU (Vulkan) were not tested here.

## Cantonese mixed with English or Mandarin (2026-12-10, 0.1.147)

Error here is scored after converting both sides to Simplified (OpenCC t2s, `scripts/rescore.py`),
so the Traditional/Simplified choice is not counted as an error.
"Context" is the system prompt: *This recording may switch between Cantonese, Mandarin and English.
Transcribe each sentence in the language spoken; do not translate.*

| Clip | Length | Auto | Cantonese | Chinese | Cantonese + context | Chinese + context |
| --- | --- | --- | --- | --- | --- | --- |
| MCE, real yue-en code-switching in a sentence | 55 / 109 s | 6.8 / 5.6 % | 5.6 / 5.6 % | 6.8 / 5.9 % | – / 5.9 % | |
| Spliced yue + cmn sentences (FLEURS) | 50 / 117 s | 5.1 / 4.1 % | 4.0 / 4.1 % | 4.6 / 3.8 % | – / 4.6 % | |
| Spliced yue + en sentences (FLEURS) | 60 / 106 s | 41 / 40 % | 41 / 51 % | 16 / 17 % | 3.6 / 17.6 % | 3.6 / 10.0 % |
| ASCEND, real cmn-en conversation | 60 s | 103 % (loop) | | 19 % | | 19 % (auto + context still loops) |

- Mixing **inside sentences** (typical Hong Kong speech, MCE) works in every mode, with English words kept verbatim.
- Cantonese with Mandarin works in every mode. The script follows the language setting: Cantonese and auto give
  Traditional with a few stray Simplified characters (户, 雾, 刚), while Chinese gives Simplified. Both keep Cantonese words (嘅, 咗, 佢).
- **Whole English sentences** between Cantonese sentences get dropped or **translated into Chinese**
  (auto and Cantonese keep 0-17 of 110 English words). Forcing Chinese helps, and the context prompt fixes it at 60 s.
  At 106 s, 18-33 % of English words are still lost, so mixed meetings want spans of 60 s or less.
- **Colloquial Cantonese + Mandarin** (14 words.hk example sentences full of 嘅/咗/佢/唔/喺 spliced with 7 FLEURS
  Mandarin sentences, 57 / 119 s): 8.5 / 9.3-9.6 % in every mode (auto, Cantonese, Chinese, Chinese + context gave
  near-identical text). **No translation either way**: 41 of 46 Cantonese marker characters kept (misses are
  homophones such as 啋→猜 or 噉→咁), and Mandarin sentences stay Mandarin (的, 了, 我们). Output was all Simplified
  in every mode on this clip, which again shows that the script doesn't follow the language setting.
- Auto detection is unsafe for Mandarin-English: it picks English, translates and loops, even with the context prompt.
- Caveats: the spliced clips switch at sentence boundaries with a change of speaker, and FLEURS Cantonese is read
  written-style text, so this is weaker evidence than real meetings. MCE is a training split, and whether Qwen trained on it is unknown.
  Each setting was run once with greedy decoding.
