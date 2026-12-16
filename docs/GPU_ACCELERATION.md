# GPU Acceleration Guide

Meetily supports GPU acceleration for transcription, which can significantly improve performance. This guide provides detailed information on how to set up and configure GPU acceleration for your system.

## Supported Backends

Meetily uses the `whisper-rs` library, which supports several GPU acceleration backends:

*   **CUDA:** For NVIDIA GPUs.
*   **Metal:** For Apple Silicon and modern Intel-based Macs.
*   **Core ML:** An additional acceleration layer for Apple Silicon.
*   **Vulkan:** A cross-platform solution for modern AMD and Intel GPUs.
*   **OpenBLAS:** A CPU-based optimization that can provide a significant speed-up over standard CPU processing.

## Automatic GPU Detection

The build scripts (`dev-gpu.sh`, `build-gpu.sh`) are designed to automatically detect your GPU and enable the appropriate feature flag during the build process. The detection is handled by the `scripts/auto-detect-gpu.js` script.

Here's the detection priority:

1.  **CUDA (NVIDIA)**
2.  **Metal (Apple)**
3.  **Vulkan (AMD/Intel)**
4.  **OpenBLAS (CPU)**

If no GPU is detected, the application will fall back to CPU-only processing.

## Manual Configuration

If you want to manually configure the GPU acceleration backend, you can do so by enabling the corresponding feature flag in the `frontend/src-tauri/Cargo.toml` file.

For example, to enable CUDA, you would modify the `[features]` section as follows:

```toml
[features]
default = ["cuda"]

# ... other features

cuda = ["whisper-rs/cuda"]
```

Then, you would build the application using the standard `pnpm tauri:build` command.

## Platform-Specific Instructions

### Linux

For detailed instructions on setting up GPU acceleration on Linux, please refer to the [Linux build instructions](BUILDING.md#--building-on-linux).

### macOS

On macOS, Metal GPU acceleration is enabled by default. No additional configuration is required.

### Windows

To enable GPU acceleration on Windows, you will need to install the appropriate toolkit for your GPU (e.g., the CUDA Toolkit for NVIDIA GPUs) and then build the application with the corresponding feature flag enabled.

## Choosing the Graphics Chip (Vulkan builds)

Whisper (in the app) and Qwen3-ASR (in `llama-helper`) follow one rule from the
[`asr-device`](../asr-device/src/lib.rs) crate when a machine has several chips,
for example an Intel integrated chip and an NVIDIA card:

1. A separate card, the one with the most memory.
2. Otherwise an integrated chip, for Whisper only. Qwen3-ASR runs faster on
   the processor than on integrated graphics (Core Ultra 9 275HX, 12-minute
   memo: 202 s against 317 s), while Whisper runs faster on them (286 s
   against 708 s).
3. Otherwise the processor (also when no Vulkan driver is installed).

Whisper uses flash attention on a separate card and not on an integrated chip
(RTX 5090: 25.7 s with, 30.6 s without; Intel graphics: 286 s without, 711 s
with). On the processor Whisper uses half the logical cores, 4 to 12 threads.

Both engines log the chips they see and the one they use. For testing, two
environment variables override the defaults:

| Variable | Values | Effect |
| --- | --- | --- |
| `MEETILY_ASR_DEVICE` | `auto`, `cpu`, part of a chip name (`nvidia`, `intel`), or `gpu:N` | Chip for Whisper and Qwen3-ASR |
| `MEETILY_WHISPER_FLASH_ATTN` | `1` or `0` | Whisper flash attention (by default on for a separate card, off for an integrated chip) |

If Qwen3-ASR fails on the chip, the app retries on the processor until it restarts.

The Windows workflow builds both the app (whisper-rs) and `llama-helper` with
`--features vulkan`. llama.cpp's Vulkan build needs the SPIRV-Headers CMake
package; the workflow installs it into `VULKAN_SDK/share/cmake/SPIRV-Headers`.
whisper.cpp and llama.cpp build their Vulkan shader generator as a CMake
ExternalProject, so the workflow uses the Ninja generator (the Visual Studio
generator ran its steps out of order) with `/FS` and without ccache.
