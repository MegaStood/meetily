import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

import { CdpError, PageSilent } from '../lib/cdp.mjs';
import { Report } from '../lib/report.mjs';
import {
  DEFAULT_OPTIONS,
  ENGINES,
  EXPORT_BUTTON,
  GLOSSARY_BOX,
  LAST_MODEL_KEY,
  MIXED_MEETING_NOTE,
  RETRANSCRIBE_BUTTON,
  engineChoice,
  importArguments,
  runImportScenario,
  splitterSetting,
  toRows,
  waitForImport,
} from '../lib/scenario.mjs';
import { CommandFailed } from '../lib/tauri-app.mjs';

const script = JSON.parse(readFileSync(new URL('../sample-script.json', import.meta.url), 'utf8'));
const glossaryScript = JSON.parse(readFileSync(new URL('../glossary-script.json', import.meta.url), 'utf8'));
const speakersScript = JSON.parse(readFileSync(new URL('../speakers-script.json', import.meta.url), 'utf8'));

function fakeClock() {
  let time = 0;
  return { now: () => time, pause: async (ms) => { time += ms; } };
}

/** Transcript rows as the app returns them: one row per two sentences. */
function appTranscripts(sentences = script.sentences) {
  const rows = [];
  for (let index = 0; index < sentences.length; index += 2) {
    rows.push({
      id: `row-${index}`,
      text: sentences.slice(index, index + 2).map((sentence) => sentence.text).join(' '),
      audio_start_time: index * 10,
      audio_end_time: index * 10 + 19,
    });
  }
  return rows;
}

/**
 * The re-transcribe dialog as the page reports it, for the model the dialog
 * was told to start with: 450 x 600 px in the middle of a 1100 x 660 window.
 */
function dialogFor(remembered = '') {
  const qwen = remembered.startsWith('qwen-asr:');
  const choices = qwen
    ? ['Auto Detect', '🌏 Qwen3-ASR 1.7B (2.3 GB)', 'Standard']
    : remembered.startsWith('whisper:')
      ? ['Auto Detect (Original Language)', '🏠 Whisper: base (142 MB)', 'Standard']
      : ['⚡ Parakeet: parakeet-tdt-0.6b-v3-int8 (670 MB)', 'Standard'];
  return {
    text: `Retranscribe Meeting Language ${qwen ? `Meeting mixes Chinese with English? ${MIXED_MEETING_NOTE}: ...` : ''} Model ${choices.join(' ')} Glossary`,
    choices,
    dialog: { left: 325, top: 30, right: 775, bottom: 630 },
    viewport: { width: 1100, height: 660 },
    content: { scrollWidth: 448, clientWidth: 448 },
    glossary: { disabled: !qwen && !remembered.startsWith('whisper:') },
    start: { left: 560, top: 570, right: 750, bottom: 606, disabled: false },
  };
}

/** An app stand-in that behaves like a freshly installed Meetily. */
function fakeApp(overrides = {}) {
  const state = {
    firstLaunchAnswers: [true, false],
    modelStatus: 'Missing',
    busyAnswers: [true, true, false],
    events: [[{ name: 'import-progress', payload: { stage: 'vad' } }], [{ name: 'import-progress', payload: { stage: 'transcribing' } }]],
    transcripts: appTranscripts(),
    exportButton: { disabled: false },
    menuItems: ['Word .docx', 'Markdown .md', 'Plain text .txt', 'Subtitles .srt'],
    retranscribeButton: true,
    dialog: dialogFor, // or a function that returns another dialog state
    meetingCreated: true,
    ...overrides,
  };
  const calls = [];
  const navigated = [];
  const startedTitles = [];
  const app = {
    calls,
    navigated,
    async waitUntilReady() { return { title: 'meetily', url: 'http://tauri.localhost/' }; },
    async recordEvents() { return true; },
    async takeEvents() { return state.events.shift() ?? []; },
    async navigate(path) { navigated.push(path); },
    async evaluate(script, args = []) {
      if (script.includes('localStorage.setItem')) {
        if (!state.retranscribeButton) return null;
        assert.deepEqual(args.slice(0, 2), [RETRANSCRIBE_BUTTON, LAST_MODEL_KEY]);
        app.remembered = args[2];
        return true;
      }
      if (script.includes('[role="combobox"]')) {
        assert.deepEqual(args, [GLOSSARY_BOX]);
        return state.dialog(app.remembered);
      }
      if (script.includes("'Cancel'")) {
        app.dialogClosed = true;
        return true;
      }
      if (script.includes('pointerdown')) return true;
      if (script.includes('menuitem')) return state.menuItems;
      if (script.includes('document.querySelector(selector)')) return state.exportButton;
      throw new Error('unexpected page script');
    },
    async invoke(command, payload) {
      calls.push({ command, payload });
      switch (command) {
        case 'check_first_launch':
          return state.firstLaunchAnswers.length > 1 ? state.firstLaunchAnswers.shift() : state.firstLaunchAnswers[0];
        case 'parakeet_init':
          state.parakeetReady = true;
          return null;
        case 'parakeet_get_available_models':
          if (!state.parakeetReady) throw new CommandFailed(command, 'Parakeet engine not initialized');
          return [
            { name: 'parakeet-tdt-0.6b-v2-int8', status: 'Missing', size_mb: 661 },
            { name: 'parakeet-tdt-0.6b-v3-int8', status: state.modelStatus, size_mb: 670 },
          ];
        case 'whisper_get_available_models':
          return [
            { name: 'tiny', status: 'Missing', size_mb: 74 },
            { name: 'base', status: state.modelStatus, size_mb: 142 },
          ];
        case 'qwen_asr_get_available_models':
          return [{ name: 'qwen3-asr-1.7b-q8', status: state.modelStatus, size_mb: 2403 }];
        case 'parakeet_download_model':
        case 'whisper_download_model':
        case 'qwen_asr_download_model':
          if (state.downloadError) throw new CommandFailed(command, state.downloadError);
          state.modelStatus = 'Available';
          return null;
        case 'validate_audio_file_command':
          return { path: payload.path, filename: 'sample.wav', duration_seconds: 80, size_bytes: 1, format: 'WAV' };
        case 'start_import_audio_command':
          if (state.failImportOf?.(payload)) throw new CommandFailed(command, 'Import already in progress');
          startedTitles.push(payload.title);
          return { message: 'Import started' };
        case 'is_import_in_progress_command':
          return state.busyAnswers.length > 1 ? state.busyAnswers.shift() : state.busyAnswers[0];
        case 'api_get_meetings':
          return startedTitles.length && state.meetingCreated && state.busyAnswers.length <= 1
            ? [{ id: 'old', title: 'Other' }, ...startedTitles.map((title, index) => ({ id: `m-${index + 1}`, title }))]
            : [{ id: 'old', title: 'Other' }];
        case 'api_get_meeting_transcripts': {
          // Later imports (the glossary trial) can have their own transcript.
          const title = startedTitles[Number(payload.meetingId.slice(2)) - 1];
          const transcripts = state.transcriptsOf?.(title) ?? state.transcripts;
          return { transcripts, total_count: transcripts.length, has_more: false };
        }
        case 'get_speaker_engines_command':
          return state.speakerEngines ?? { accurateAvailable: false, accurateNote: 'Needs a graphics chip: an Nvidia RTX card, or any DirectX 12 chip on Windows', accelerator: null, gpu: { state: 'noCard' } };
        case 'builtin_ai_get_recommended_model':
          return 'gemma3:1b';
        case 'complete_onboarding':
          return null;
        default:
          throw new CommandFailed(command, 'unknown command');
      }
    },
  };
  return app;
}

async function runWith(overrides, optionOverrides = {}) {
  const app = fakeApp(overrides);
  const report = new Report('test');
  const shots = [];
  await runImportScenario({
    app,
    report,
    script,
    options: { ...DEFAULT_OPTIONS, samplePath: 'C:\\smoke\\sample.wav', pageTimeoutMs: 4000, ...optionOverrides },
    artifacts: { screenshot: async (name) => { shots.push(name); } },
    timing: fakeClock(),
  });
  return { app, report, shots };
}

const failedNames = (report) => report.checks.filter((check) => check.status === 'fail').map((check) => check.name);

test('splitterSetting matches what the import dialog sends', () => {
  assert.deepEqual(splitterSetting(20), { mode: 'hybrid', hybrid: { target_span_ms: 20000 } });
});

test('toRows maps and sorts the app rows', () => {
  assert.deepEqual(
    toRows([
      { text: 'b', audio_start_time: 5, audio_end_time: 6, speaker: 'Speaker 2' },
      { text: 'a', audio_start_time: 1, audio_end_time: 2 },
    ]),
    [
      { text: 'a', start: 1, end: 2, speaker: null },
      { text: 'b', start: 5, end: 6, speaker: 'Speaker 2' },
    ],
  );
});

test('a healthy app passes every check', async () => {
  const { app, report, shots } = await runWith();
  assert.deepEqual(failedNames(report), []);
  assert.ok(report.ok);
  assert.deepEqual(shots, ['01-first-launch', '02-meeting-page', '03-export-formats', '04-retranscribe-dialog']);

  const started = app.calls.find((call) => call.command === 'start_import_audio_command');
  assert.deepEqual(started.payload, {
    sourcePath: 'C:\\smoke\\sample.wav',
    title: DEFAULT_OPTIONS.title,
    language: null,
    model: 'parakeet-tdt-0.6b-v3-int8',
    provider: 'parakeet',
    splitter: { mode: 'hybrid', hybrid: { target_span_ms: 20000 } },
    glossary: null,
  });
  assert.deepEqual(app.calls.find((call) => call.command === 'parakeet_download_model').payload, {
    modelName: 'parakeet-tdt-0.6b-v3-int8',
  });
  assert.ok(
    app.calls.findIndex((call) => call.command === 'parakeet_init') <
      app.calls.findIndex((call) => call.command === 'parakeet_get_available_models'),
    'the engine is started before its models are listed',
  );
  assert.match(report.toMarkdown(), /Parakeet parakeet-tdt-0\.6b-v3-int8 \(670 MB\) downloaded by the app/);
  assert.deepEqual(app.navigated, ['/meeting-details?id=m-1', '/meeting-details?id=m-1']);
  assert.match(report.toMarkdown(), /stages: vad, transcribing/);
  assert.match(report.toMarkdown(), /Word for word: 0 of the \d+ script words were replaced, left out or added \(word error rate 0\.0 %\)/);
  assert.equal(report.tables[0].rows.length, 4);
});

test('Whisper can be chosen instead, with the language of the recording', async () => {
  const { app, report } = await runWith({}, { engine: 'whisper' });
  assert.ok(report.ok);
  const started = app.calls.find((call) => call.command === 'start_import_audio_command');
  assert.equal(started.payload.provider, 'whisper');
  assert.equal(started.payload.model, 'base');
  assert.equal(started.payload.language, 'en');
  assert.deepEqual(app.calls.find((call) => call.command === 'whisper_download_model').payload, { modelName: 'base' });
  assert.equal(app.calls.some((call) => call.command.startsWith('parakeet_')), false);
  assert.match(report.toMarkdown(), /Whisper base \(142 MB\) downloaded by the app/);
});

test('engineChoice names the engine and model, and refuses an unknown engine', () => {
  assert.deepEqual(engineChoice({ engine: 'parakeet', model: null }), { engine: ENGINES.parakeet, model: 'parakeet-tdt-0.6b-v3-int8' });
  assert.deepEqual(engineChoice({ engine: 'whisper', model: 'small' }), { engine: ENGINES.whisper, model: 'small' });
  assert.equal(engineChoice(DEFAULT_OPTIONS).engine, ENGINES.parakeet);
  assert.deepEqual(engineChoice({ engine: 'qwen', model: null }), { engine: ENGINES.qwen, model: 'qwen3-asr-1.7b-q8' });
  assert.throws(() => engineChoice({ engine: 'vosk' }), /unknown speech engine "vosk" \(known: parakeet, whisper, qwen\)/);
});

test('Qwen3-ASR is downloaded through its own commands and imports with language and provider', async () => {
  const { app, report } = await runWith({}, { engine: 'qwen', title: 'Qwen meeting' });
  assert.deepEqual(failedNames(report), []);
  assert.ok(report.ok);
  assert.deepEqual(app.calls.find((call) => call.command === 'qwen_asr_download_model').payload, {
    modelName: 'qwen3-asr-1.7b-q8',
  });
  const started = app.calls.find((call) => call.command === 'start_import_audio_command');
  assert.deepEqual(started.payload, {
    sourcePath: 'C:\\smoke\\sample.wav',
    title: 'Qwen meeting',
    language: 'en',
    model: 'qwen3-asr-1.7b-q8',
    provider: 'qwen-asr',
    splitter: { mode: 'hybrid', hybrid: { target_span_ms: 20000 } },
    glossary: null,
  });
  assert.equal(app.calls.some((call) => /^(parakeet|whisper)_/.test(call.command)), false);
  assert.match(report.toMarkdown(), /Qwen3-ASR qwen3-asr-1\.7b-q8 \(2403 MB\) downloaded by the app/);
  assert.equal(app.calls.filter((call) => call.command === 'start_import_audio_command').length, 1, 'no glossary trial unless asked');
});

test('importArguments sends language and glossary only to engines that take them', () => {
  const recording = { samplePath: 'a.wav', title: 'T', language: 'en', glossary: 'Acme' };
  assert.deepEqual(importArguments(engineChoice({ engine: 'qwen' }), recording), {
    sourcePath: 'a.wav', title: 'T', language: 'en', model: 'qwen3-asr-1.7b-q8', provider: 'qwen-asr', splitter: null, glossary: 'Acme',
  });
  const whisper = importArguments(engineChoice({ engine: 'whisper' }), recording);
  assert.equal(whisper.language, 'en');
  assert.equal(whisper.glossary, null);
  const parakeet = importArguments(engineChoice({ engine: 'parakeet' }), recording);
  assert.equal(parakeet.language, null);
  assert.equal(parakeet.glossary, null);
});

const glossaryTrial = { samplePath: 'C:\\smoke\\names.wav', script: glossaryScript };
const heardWithout = [{ id: 'g', text: 'Anna Kovalchik finished the Zintrix dashboard at Brightwater Quay.', audio_start_time: 0, audio_end_time: 9 }];
const heardWith = [{ id: 'g', text: 'Anna Kowalczyk finished the Zyntrix dashboard at Brightwater Quay.', audio_start_time: 0, audio_end_time: 9 }];

test('the glossary trial imports the names twice and reports how they were written', async () => {
  const { app, report } = await runWith(
    { transcriptsOf: (title) => (title.endsWith('without a glossary') ? heardWithout : title.endsWith('with the glossary') ? heardWith : null) },
    { engine: 'qwen', glossaryTrial },
  );
  assert.ok(report.ok);
  const imports = app.calls.filter((call) => call.command === 'start_import_audio_command').map((call) => call.payload);
  assert.equal(imports.length, 3);
  assert.deepEqual(imports[1], {
    sourcePath: 'C:\\smoke\\names.wav',
    title: `${DEFAULT_OPTIONS.title}, names without a glossary`,
    language: 'en',
    model: 'qwen3-asr-1.7b-q8',
    provider: 'qwen-asr',
    splitter: null,
    glossary: null,
  });
  assert.equal(imports[2].title, `${DEFAULT_OPTIONS.title}, names with the glossary`);
  assert.equal(imports[2].glossary, 'Zyntrix\nKowalczyk\nOkonkwo\nLumetra\nBrightwater Quay');

  const check = report.checks.find((entry) => entry.name === 'A glossary helps with the spelling of names');
  assert.equal(check.status, 'pass');
  assert.equal(check.required, false);
  assert.match(check.detail, /1 of 5 without it, 3 of 5 with it/);
  const table = report.tables.find((entry) => entry.title.startsWith('Unusual names'));
  assert.deepEqual(table.rows[0].slice(0, 3), ['without a glossary', 'Brightwater Quay', 'Zyntrix, Kowalczyk, Okonkwo, Lumetra']);
  assert.deepEqual(table.rows[1].slice(0, 2), ['with the glossary', 'Zyntrix, Kowalczyk, Brightwater Quay']);
});

test('a glossary that changes nothing, or a trial that breaks, is reported without failing the run', async () => {
  const same = await runWith({ transcriptsOf: (title) => (title.includes(', names ') ? [{ id: 'g', text: 'nothing like it', audio_start_time: 0, audio_end_time: 5 }] : null) }, { engine: 'qwen', glossaryTrial });
  const unchanged = same.report.checks.find((entry) => entry.name === 'A glossary helps with the spelling of names');
  assert.equal(unchanged.status, 'fail');
  assert.match(unchanged.detail, /0 of 5 without it, 0 of 5 with it/);
  assert.ok(same.report.ok, 'an extra does not fail the run');

  const broken = await runWith({ failImportOf: (payload) => payload.title.includes(', names ') }, { engine: 'qwen', glossaryTrial });
  const failed = broken.report.checks.find((entry) => entry.name === 'A glossary helps with the spelling of names');
  assert.equal(failed.status, 'fail');
  assert.match(failed.detail, /Import already in progress/);
  assert.ok(broken.report.ok);
});

test('the glossary trial is skipped for an engine that takes no glossary', async () => {
  const { app, report } = await runWith({}, { engine: 'parakeet', glossaryTrial });
  const check = report.checks.find((entry) => entry.name === 'A glossary helps with the spelling of names');
  assert.equal(check.status, 'skip');
  assert.equal(app.calls.filter((call) => call.command === 'start_import_audio_command').length, 1);
});

test('the glossary script is usable: every name is spoken and the list is short', () => {
  const spoken = glossaryScript.sentences.map((sentence) => sentence.text).join(' ');
  for (const term of glossaryScript.glossary) assert.ok(spoken.includes(term), term);
  assert.ok(glossaryScript.glossary.join('').length < 500);
  assert.equal(glossaryScript.language, 'en');
});

test('a model that is already there is not downloaded again', async () => {
  const { app, report } = await runWith({ modelStatus: 'Available' });
  assert.ok(report.ok);
  assert.equal(app.calls.some((call) => call.command.endsWith('_download_model')), false);
  assert.match(report.toMarkdown(), /Parakeet parakeet-tdt-0\.6b-v3-int8 was already downloaded/);
});

test('an unknown model stops the run before the import', async () => {
  const { app, report } = await runWith({}, { model: 'huge' });
  assert.deepEqual(failedNames(report), ['The speech model is available']);
  assert.equal(app.calls.some((call) => call.command === 'start_import_audio_command'), false);
});

test('an import error reported by the app fails the run with its message', async () => {
  const { report } = await runWith({
    events: [[{ name: 'import-error', payload: { error: 'Failed to load model' } }]],
  });
  assert.deepEqual(failedNames(report), ['The import finishes and creates a meeting']);
  assert.match(report.toMarkdown(), /Failed to load model/);
  assert.equal(report.ok, false);
});

test('an import that stops without a meeting is noticed', async () => {
  const { report } = await runWith({ busyAnswers: [false], meetingCreated: false, events: [] });
  assert.deepEqual(failedNames(report), ['The import finishes and creates a meeting']);
  assert.match(report.toMarkdown(), /stopped without creating a meeting/);
});

test('waitForImport gives up after the time limit', async () => {
  const app = fakeApp({ busyAnswers: [true], events: [] });
  await assert.rejects(
    waitForImport(app, { ...DEFAULT_OPTIONS, importTimeoutMs: 10_000, pollMs: 2000 }, fakeClock()),
    /still running after 10 s/,
  );
});

test('a page that stops answering ends the wait with the moment and the last stage', async () => {
  const app = fakeApp({ busyAnswers: [true], events: [[{ name: 'import-progress', payload: { stage: 'transcribing' } }]] });
  const invoke = app.invoke;
  let polls = 0;
  app.invoke = async (command, payload) => {
    if (command === 'is_import_in_progress_command' && ++polls > 2) throw new PageSilent(20_000);
    return invoke(command, payload);
  };
  await assert.rejects(
    waitForImport(app, { ...DEFAULT_OPTIONS, pollMs: 2000 }, fakeClock()),
    { message: 'the app\'s page gave no answer for 20 s, 4 s after the import started; the last stage it reported was "transcribing"' },
  );

  const early = fakeApp({ events: [] });
  early.takeEvents = async () => { throw new PageSilent(20_000); };
  await assert.rejects(waitForImport(early, DEFAULT_OPTIONS, fakeClock()), /0 s after the import started; it had reported no stage yet/);
});

test('events that cannot be read do not stop the wait, other problems do', async () => {
  const unrecorded = fakeApp();
  unrecorded.takeEvents = async () => { throw new CdpError('script failed: no recorder'); };
  await unrecorded.invoke('start_import_audio_command', { title: DEFAULT_OPTIONS.title });
  assert.equal((await waitForImport(unrecorded, DEFAULT_OPTIONS, fakeClock())).meeting.id, 'm-1');

  const broken = fakeApp();
  broken.takeEvents = async () => { throw new TypeError('not a function'); };
  await assert.rejects(waitForImport(broken, DEFAULT_OPTIONS, fakeClock()), TypeError);
});

test('a transcript in one long row fails the splitting checks', async () => {
  const oneRow = [
    {
      text: script.sentences.map((sentence) => sentence.text).join(' '),
      audio_start_time: 0,
      audio_end_time: 80,
    },
  ];
  const { report } = await runWith({ transcripts: oneRow });
  assert.deepEqual(failedNames(report), [
    'The audio was split into several transcript rows',
    'No row is longer than the requested piece length',
  ]);
});

test('a missing Export button is reported but does not fail the run', async () => {
  const { report } = await runWith({ exportButton: null });
  assert.ok(report.ok, 'page checks are extras');
  const extra = report.checks.find((check) => check.name.startsWith('The meeting page shows'));
  assert.equal(extra.status, 'fail');
  assert.equal(extra.required, false);
});

const dialogChecks = (report) => report.checks.filter((check) => check.name.startsWith('The re-transcribe dialog'));

test('the re-transcribe dialog is opened with the model under test, measured and closed again', async () => {
  const { app, report } = await runWith();
  assert.equal(app.remembered, 'parakeet:parakeet-tdt-0.6b-v3-int8');
  assert.equal(app.dialogClosed, true);
  const [fits, offers] = dialogChecks(report);
  assert.equal(fits.status, 'pass');
  assert.match(fits.detail, /dialog 450 x 600 px in a window of 1100 x 660 px, start button in view/);
  assert.equal(offers.status, 'pass');
  assert.match(offers.detail, /Parakeet: parakeet-tdt-0\.6b-v3-int8 \(670 MB\)" selected; glossary box switched off/);
});

test('with Qwen3-ASR the dialog has to offer the glossary box and the note about mixed meetings', async () => {
  const { app, report } = await runWith({}, { engine: 'qwen' });
  assert.equal(app.remembered, 'qwen-asr:qwen3-asr-1.7b-q8');
  const [fits, offers] = dialogChecks(report);
  assert.equal(fits.status, 'pass');
  assert.equal(offers.status, 'pass');
  assert.match(offers.detail, /Qwen3-ASR 1\.7B \(2\.3 GB\)" selected; glossary box ready for typing, note about mixed meetings shown/);

  const withoutNote = await runWith(
    { dialog: (remembered) => ({ ...dialogFor(remembered), text: 'Retranscribe Meeting Model Glossary' }) },
    { engine: 'qwen' },
  );
  assert.match(dialogChecks(withoutNote.report)[1].detail, /no note about mixed meetings/);
});

test('a dialog that does not fit, or lacks the glossary box, is reported without failing the run', async () => {
  const tooTall = await runWith({
    dialog: (remembered) => ({
      ...dialogFor(remembered),
      dialog: { left: 325, top: -60, right: 775, bottom: 720 },
      content: { scrollWidth: 518, clientWidth: 448 },
      start: { left: 560, top: 680, right: 750, bottom: 716, disabled: false },
    }),
  });
  assert.ok(tooTall.report.ok, 'dialog checks are extras');
  const [fits] = dialogChecks(tooTall.report);
  assert.equal(fits.status, 'fail');
  assert.equal(fits.required, false);
  assert.match(fits.detail, /780 px high, the window only 660 px; the content is 70 px wider than the dialog; the start button is outside the window/);

  const bare = await runWith({ dialog: (remembered) => ({ ...dialogFor(remembered), glossary: null, choices: ['Standard'] }) });
  const [, offers] = dialogChecks(bare.report);
  assert.equal(offers.status, 'fail');
  assert.match(offers.detail, /no Parakeet model is selected \(lists show: Standard\); no glossary box/);

  const wrongState = await runWith({ dialog: (remembered) => ({ ...dialogFor(remembered), glossary: { disabled: false } }) });
  assert.match(dialogChecks(wrongState.report)[1].detail, /the glossary box is not switched off/);
});

test('a re-transcribe button or dialog that never shows is reported without failing the run', async () => {
  const noButton = await runWith({ retranscribeButton: false });
  assert.ok(noButton.report.ok);
  assert.deepEqual(dialogChecks(noButton.report).map((check) => [check.status, check.detail]), [
    ['fail', 'the re-transcribe button was not found'],
  ]);
  assert.ok(noButton.shots.includes('04-retranscribe-dialog-problem'));

  const noDialog = await runWith({ dialog: () => null });
  assert.match(dialogChecks(noDialog.report)[0].detail, /the dialog did not open with a model list/);

  const noPage = await runWith({ exportButton: null });
  assert.deepEqual(dialogChecks(noPage.report), [], 'not tried when the meeting page did not show');
});

test('what the dialog check looks for is still in the app components', () => {
  const source = (path) => readFileSync(new URL(`../../../frontend/src/${path}`, import.meta.url), 'utf8');
  const attribute = (selector) => selector.match(/\[(.+)\]/)[1];
  assert.ok(
    source('components/MeetingDetails/TranscriptButtonGroup.tsx').includes(attribute(RETRANSCRIBE_BUTTON)),
    'the title of the re-transcribe button changed; update RETRANSCRIBE_BUTTON',
  );
  assert.ok(
    source('components/GlossaryField.tsx').includes(attribute(GLOSSARY_BOX)),
    'the label of the glossary box changed; update GLOSSARY_BOX',
  );
  assert.ok(
    source('lib/transcription-models.ts').includes(`'${LAST_MODEL_KEY}'`),
    'the key of the last used model changed; update LAST_MODEL_KEY',
  );
  assert.ok(
    source('lib/transcription-language.ts').includes(MIXED_MEETING_NOTE),
    'the note about mixed meetings changed; update MIXED_MEETING_NOTE',
  );
  const dialog = source('components/MeetingDetails/RetranscribeDialog.tsx');
  assert.ok(dialog.includes('Start Retranscription'), 'the start button of the dialog was renamed');
  assert.ok(dialog.includes('<GlossaryField'), 'the dialog no longer has the glossary box');
  for (const engine of Object.values(ENGINES)) {
    const where = engine.provider === 'qwen-asr' ? 'lib/qwen-asr.ts' : 'hooks/useTranscriptionModels.ts';
    assert.ok(source(where).includes(engine.label), `${engine.label} is no longer part of the model labels`);
  }
});

test('the Export button selector matches the component', () => {
  const component = readFileSync(
    new URL('../../../frontend/src/components/MeetingDetails/ExportMemoButton.tsx', import.meta.url),
    'utf8',
  );
  const title = EXPORT_BUTTON.match(/title="([^"]+)"/)[1];
  assert.ok(component.includes(`'${title}'`), 'the button title in the app changed; update EXPORT_BUTTON');
});

/** The two-voice conversation as the app returns it: one row per turn, labelled by `labelOf(voice)`. */
function conversationRows(labelOf = (voice) => `Speaker ${voice === 1 ? 1 : 2}`) {
  const rows = [];
  for (const sentence of speakersScript.sentences) {
    const last = rows.at(-1);
    if (last && last.voice === sentence.voice) last.text += ` ${sentence.text}`;
    else rows.push({ voice: sentence.voice, text: sentence.text });
  }
  return rows.map((row, index) => ({
    id: `s-${index}`,
    text: row.text,
    audio_start_time: index * 5,
    audio_end_time: index * 5 + 4.5,
    speaker: labelOf(row.voice),
  }));
}

const fallbackWarning = { name: 'import-warning', payload: { warning: 'Fast speaker labels were used', details: 'Accurate needs a graphics chip (no Nvidia graphics card found; no DirectX 12 graphics chip found), so Fast was used.' } };
/** Events of the main import, then of the speaker import (which warns `speakerEvents`). */
const eventsWith = (...speakerEvents) => [
  [{ name: 'import-progress', payload: { stage: 'vad' } }],
  [{ name: 'import-progress', payload: { stage: 'transcribing' } }],
  [],
  speakerEvents,
];
const speakerTrial = { samplePath: 'C:\\smoke\\two-voices.wav', script: speakersScript };
const speakerCheck = (report, name = 'Speaker labels are made for every row') => report.checks.find((entry) => entry.name === name);

test('the speaker trial imports the conversation with labels on and checks both voices', async () => {
  const { app, report, shots } = await runWith(
    { events: eventsWith(fallbackWarning), transcriptsOf: (title) => (title.endsWith(', speakers') ? conversationRows() : null) },
    { speakerTrial },
  );
  assert.deepEqual(failedNames(report), []);
  const imports = app.calls.filter((call) => call.command === 'start_import_audio_command').map((call) => call.payload);
  assert.equal(imports.length, 2);
  assert.equal(imports[0].speakerLabels, undefined, 'the main import leaves speaker labels off');
  assert.equal(imports[1].speakerLabels, true);
  assert.equal(imports[1].speakerEngine, 'accurate', 'asks for Accurate to try the fallback');
  assert.equal(speakerCheck(report, 'Accurate speaker labels are offered only with a graphics chip').status, 'pass');
  assert.match(speakerCheck(report, 'Accurate speaker labels are offered only with a graphics chip').detail, /greyed out: "Needs a graphics chip/);
  const fallback = speakerCheck(report, 'Accurate without a graphics chip falls back to Fast and says so');
  assert.equal(fallback.status, 'pass');
  assert.match(fallback.detail, /^Fast speaker labels were used: Accurate needs/);
  assert.equal(imports[1].sourcePath, 'C:\\smoke\\two-voices.wav');
  assert.equal(imports[1].title, `${DEFAULT_OPTIONS.title}, speakers`);
  assert.deepEqual(imports[1].splitter, splitterSetting(DEFAULT_OPTIONS.spanSecs));

  assert.equal(speakerCheck(report).status, 'pass');
  assert.match(speakerCheck(report).detail, /6 rows, speakers Speaker 1, Speaker 2/);
  const told = speakerCheck(report, 'The two voices get different speaker labels');
  assert.equal(told.status, 'pass');
  assert.equal(told.required, false);
  assert.equal(told.detail, 'voice 0 -> Speaker 2; voice 1 -> Speaker 1');
  assert.ok(report.tables.some((table) => table.title.startsWith('Conversation of two synthetic voices')));
  assert.equal(app.navigated.at(-1), '/meeting-details?id=m-2');
  assert.equal(shots.at(-1), '05-speaker-labels');
});

test('rows without speakers fail the run and show the app\'s warning', async () => {
  const { report } = await runWith(
    {
      events: eventsWith(fallbackWarning, { name: 'import-warning', payload: { warning: 'Speakers could not be labelled', details: 'model file missing' } }),
      transcriptsOf: (title) => (title.endsWith(', speakers') ? conversationRows(() => undefined) : null),
    },
    { speakerTrial },
  );
  assert.equal(report.ok, false);
  assert.deepEqual(failedNames(report), ['Speaker labels are made for every row', 'The two voices get different speaker labels']);
  assert.match(speakerCheck(report).detail, /6 of 6 rows have no speaker; the app warned: Fast speaker labels were used: .* \/ Speakers could not be labelled: model file missing/);
});

test('two voices under one label only fail the extra check', async () => {
  const { report } = await runWith(
    { events: eventsWith(fallbackWarning), transcriptsOf: (title) => (title.endsWith(', speakers') ? conversationRows(() => 'Speaker 1') : null) },
    { speakerTrial },
  );
  assert.ok(report.ok);
  const told = speakerCheck(report, 'The two voices get different speaker labels');
  assert.equal(told.status, 'fail');
  assert.equal(told.detail, 'voice 0 -> Speaker 1; voice 1 -> Speaker 1');
});

test('a speaker trial that breaks is reported as a failure', async () => {
  const { report, shots } = await runWith({ failImportOf: (payload) => payload.title.endsWith(', speakers') }, { speakerTrial });
  assert.equal(report.ok, false);
  assert.match(speakerCheck(report).detail, /Import already in progress/);
  assert.equal(shots.at(-1), '05-speaker-labels-problem');
});

test('the speaker script is a usable conversation of two voices', () => {
  const voices = speakersScript.sentences.map((sentence) => sentence.voice);
  assert.deepEqual([...new Set(voices)].sort(), [0, 1]);
  const turns = voices.filter((voice, index) => index === 0 || voices[index - 1] !== voice).length;
  assert.ok(turns >= 4, 'the voices take turns more than once');
  assert.equal(speakersScript.speakers, 2);
});

test('a missing fallback warning fails the run; a ready card skips that check', async () => {
  const silent = await runWith(
    { transcriptsOf: (title) => (title.endsWith(', speakers') ? conversationRows() : null) },
    { speakerTrial },
  );
  assert.deepEqual(failedNames(silent.report), ['Accurate without a graphics chip falls back to Fast and says so']);
  assert.match(speakerCheck(silent.report, 'Accurate without a graphics chip falls back to Fast and says so').detail, /no fallback warning; warnings: none/);

  const rtx = await runWith(
    {
      speakerEngines: { accurateAvailable: true, accurateNote: 'Uses your RTX 5080', accelerator: { kind: 'cuda', name: 'RTX 5080' }, gpu: { state: 'ready', name: 'RTX 5080' } },
      transcriptsOf: (title) => (title.endsWith(', speakers') ? conversationRows() : null),
    },
    { speakerTrial },
  );
  assert.deepEqual(failedNames(rtx.report), []);
  assert.ok(rtx.report.notes.some((note) => note.includes('Accurate ran on RTX 5080')));
});
