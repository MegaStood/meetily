# Meetily copy of llama-cpp-2

Copied from https://github.com/utilityai/llama-cpp-rs at e01797f (crate 0.1.162,
llama.cpp b12977, 2026-12-04), MIT/Apache-2.0 (see LICENSE-*). Only `llama-cpp-2`
is copied; `llama-cpp-sys-2` comes from the same git revision.

Changes:
- `Cargo.toml`: workspace-inherited fields written out, examples and lints removed,
  `llama-cpp-sys-2` taken from git at the same revision.
- `src/mtmd.rs`: `MtmdContextParams::device` (ggml device index). From this
  llama.cpp on, the audio encoder no longer reads `MTMD_BACKEND_DEVICE`; it takes
  the device from `mtmd_context_params.device`, which the upstream wrapper does
  not expose. The helper needs it to keep the encoder on the same chip as the
  text model.

Drop this copy once upstream exposes the device.
