Unofficial build of [Meetily](https://github.com/Zackriya-Solutions/meetily) 0.5.0 with this fork's changes, for 64-bit Windows. It is not made or supported by the Meetily team.

**Install:** download `meetily_0.5.0_x64-setup.exe` below and run it. The `.msi` holds the same app.

The installers are not code-signed. Windows SmartScreen will warn about an unknown publisher, and Smart App Control blocks them while it is switched on.

**Added compared with the official 0.5.0**

- Qwen3-ASR as a third engine for imports and re-transcription, with a glossary box and a language list
- Speaker labels: Fast, and Accurate on Nvidia or DirectX 12 graphics
- Whisper and Qwen3-ASR can run on Intel or Nvidia graphics (Vulkan)
- Audio splitting options for long recordings
- Word-for-word memo export: Word, Markdown, text and SRT

**Fixed**

- Noisy or old recordings are no longer dropped as "not speech"
- About 4 seconds of repeated text where two pieces of audio join
- Search crash on Japanese and Cantonese text
- Enter that confirms an input-method word no longer submits a title
- Hang when switching Whisper models
- Heap-corruption crash (Tauri updated to 2.13.1)
- Meeting folders are named in local time

The app no longer offers updates from the official Meetily, because those would replace this build. New versions appear on this page.
