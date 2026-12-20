# Meetily Intel graphics pack (test build)

This folder holds a second copy of Meetily's speech helper (`llama-helper.exe`),
built so that Qwen3-ASR runs on **Intel graphics through oneAPI / SYCL**
instead of Vulkan, together with the Intel runtime files it needs. Nothing
has to be installed: only the normal Intel graphics driver.

Made by `.github/workflows/build-intel-pack.yml` (commit `[intel-pack]`).

## Trying it

1. Unzip the pack anywhere, for example `C:\meetily-intel`.
2. Start Meetily from a terminal with the app pointed at this helper:

   ```powershell
   $env:MEETILY_LLAMA_HELPER = 'C:\meetily-intel\llama-helper.exe'
   $env:MEETILY_ASR_DEVICE   = 'intel'   # or 'cpu' for the processor
   & "$env:LOCALAPPDATA\Programs\meetily\meetily.exe"   # or where it is installed
   ```

3. Import or re-transcribe with the Qwen3-ASR model as usual. The log shows
   `Intel graphics (SYCL) build` and the chip it chose.

The first run on a chip compiles the graphics kernels (about 2.5 minutes on a
Core Ultra 9 275HX); the graphics driver keeps the result, so later runs start
quickly. Do not set `SYCL_CACHE_PERSISTENT=1`: with it the helper crashed on
the 275HX.

## Switches for comparisons

| Variable | Effect |
| --- | --- |
| `MEETILY_ASR_DEVICE=cpu` | processor only |
| `GGML_SYCL_DISABLE_DNN=1` | matrix products through oneMKL instead of oneDNN |
| `ONEAPI_DEVICE_SELECTOR` | which SYCL devices are offered (default `level_zero:gpu`) |
| `sycl-ls.exe` | lists the Intel devices the runtime sees |

The summary feature also uses `MEETILY_LLAMA_HELPER`; unset it afterwards.
