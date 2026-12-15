# Windows installer smoke test

Checks a Windows build on a clean GitHub machine, without a person at the
keyboard. It runs in the workflow `.github/workflows/smoke-windows.yml`.

## What it checks

1. **Install and start** (`install-and-launch.mjs`)
   - the `.msi` installs silently, puts the app in place and uninstalls again;
   - the setup `.exe` installs silently, with `llama-helper.exe` and
     `ffmpeg.exe` next to the app;
   - the app starts and is still running after 20 seconds.
2. **Import with audio splitting** (`import-smoke.mjs`)
   - the installed app is started with a debugging connection to its page
     (the DevTools protocol of WebView2, on this machine only), so the test can
     call the same commands the app's own pages call. GitHub's Windows machines
     run everything as administrator, and WebView2 then ignores the usual
     `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` variable, so the test writes the
     machine-wide setting `HKLM\Software\Policies\Microsoft\Edge\WebView2\AdditionalBrowserArguments`
     for `meetily.exe` and removes it afterwards. Never do this on a real PC:
     the port lets any local program control the app's page;
   - the app creates its database and downloads the speech model itself:
     Parakeet (`parakeet-tdt-0.6b-v3-int8`, 670 MB), the app's default engine,
     which runs on the processor;
   - a synthetic recording is imported with "Split at pauses" set to 20 s;
   - the transcript must have several rows, contain at least 70 % of the
     script's keywords, keep the spoken order, and have row times inside the
     recording with no row longer than the requested piece;
   - extra, reported but not required: the meeting page shows the transcript
     and the Export button with its formats (screenshots are saved);
   - extra: the re-transcribe dialog of that meeting is opened with the model
     under test preselected. It must fit in the app window with its start
     button in view, show that model, and have the glossary box switched on or
     off as the engine can or cannot use one. Nothing is started;
   - speaker labels (`--speaker-sample`): a conversation of the two English
     Windows voices taking turns (`speakers-script.json`, a sentence's `voice`
     picks the voice) is imported with "Label speakers" on. Required: every
     row gets a speaker, which means the bundled speaker models load and run
     on this machine. Extra: each voice keeps one label and the two voices
     get different ones (synthetic voices are easy; real meetings are not).
     The import asks for the Accurate engine: these machines have no Nvidia
     card, so the app must offer Accurate greyed out
     (`get_speaker_engines_command`) and, asked anyway, fall back to Fast with
     the warning "Fast speaker labels were used" (both required). Accurate on
     a real card can only be tried on a PC that has one.
3. **Import with Qwen3-ASR and a glossary** (`import-smoke.mjs --engine qwen`)
   - the app downloads the Qwen3-ASR model (two files, 2.4 GB) itself and
     checks their sizes and SHA-256;
   - the same sample is imported with it, language English, with the same
     checks on the transcript as above. The model runs in `llama-helper.exe`,
     which the Windows build makes for the processor, so no graphics card is
     involved;
   - extra, reported but not required: a second short recording full of
     unusual names (`glossary-script.json`) is imported without and with a
     glossary of those names, and the report shows how the names were written
     each time.
4. **Speech helper with models in a non-English folder** (`helper-check.mjs`)
   - `llama-helper.exe` is started directly and loads the downloaded model
     from a folder named in Chinese and accented characters, as it would be
     below a Windows user name with such characters. llama.cpp opens the audio
     encoder file through a narrow-character path, which the helper prepares
     for at start. It must transcribe the first 25 s of the sample; the report
     gives the time the work took per second of audio;
   - the request carries a made-up glossary term, and the helper's diagnostic
     output must not repeat it: a person's glossary does not belong there.

The recording is made on the test machine by `make-sample.ps1`: the Windows
text-to-speech voice reads `sample-script.json`, with pauses of known length
between the sentences. No real recording or transcript is involved.

## What it does not check

- Whisper and anything on a graphics card. GitHub's machines have no graphics
  card and no Vulkan driver, only the Vulkan loader. Measured there: when the
  Vulkan build loads a Whisper model, the app prints `fatal runtime error: Rust
  cannot catch foreign exceptions, aborting` and ends with code `0xc0000409`.
  Read in the source of the bundled whisper.cpp (whisper-rs-sys 0.11.1), not
  measured: it starts Vulkan whenever a model is loaded, also when it is told
  to use the processor, and that start fails without a driver. So Whisper
  needs a PC with a Vulkan-capable graphics driver; `--engine whisper` runs
  the test with it.
- Saving a memo file: the Export button opens a Windows "Save as" window that
  the test does not operate.
- Qwen3-ASR on a graphics card, and Cantonese, Mandarin or mixed speech: the
  Windows voice of the test machine speaks English only.
- The glossary with Whisper (Whisper cannot run here, see above).
- Recording from a microphone, summaries, other languages than English.
- The import dialog: it opens after a Windows "Open file" window, which the
  test does not operate. It shares its options with the re-transcribe dialog.
- How the app looks beyond the saved screenshots and the measured dialog.

## How to run it

- A push to a `feature/**` branch whose commit message contains `[win-build]`
  builds the installers and then runs this test on them.
- A push whose message contains `[win-smoke]` (and not `[win-build]`) tests
  the newest successful build of that branch again, which takes a few minutes.

The tags are looked for anywhere in the commit message, so do not mention a
tag in the message of a commit that should not start that job. A new push to a
branch also cancels a build of that branch that is still running.

The job summary shows every check. The uploaded `smoke-windows-…` file holds
the reports, the screenshots, the app's own logs, everything the app printed
(`app-output.log`, which includes messages of the speech libraries that are in
no log file) and the sample recording.

When a check fails, the report also says what Windows knows about the app at
that moment: whether its process still runs and responds, how much processor
time it uses, any crash or hang record Windows wrote, and the last lines the
app printed. A page that stops answering is reported after 20 s as such.

## Layout

| File | Purpose |
| --- | --- |
| `lib/checks.mjs` | pure checks on a transcript |
| `lib/scenario.mjs` | the steps taken inside the app |
| `lib/helper-check.mjs` | reading the sample, the request for the helper and judging its answer |
| `lib/tauri-app.mjs` | calling the app's commands from its page |
| `lib/cdp.mjs`, `lib/app-process.mjs` | starting the app and the DevTools connection to its page |
| `lib/windows.mjs`, `lib/installer.mjs` | Windows specifics |
| `lib/diagnostics.mjs` | what Windows knows about the app when a check fails |
| `lib/report.mjs` | the summary table |
| `test/*.test.mjs` | unit tests; they run anywhere: `node --test ".github/smoke-windows/test/*.test.mjs"` (set `SMOKE_BROWSER_BIN` to a Chromium-based browser to also test the connection against a real one) |

