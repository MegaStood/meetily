import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

import { CdpError, PageSilent } from '../lib/cdp.mjs';
import { Report } from '../lib/report.mjs';
import {
  DEFAULT_OPTIONS,
  ENGINES,
  EXPORT_BUTTON,
  engineChoice,
  runImportScenario,
  splitterSetting,
  toRows,
  waitForImport,
} from '../lib/scenario.mjs';
import { CommandFailed } from '../lib/tauri-app.mjs';

const script = JSON.parse(readFileSync(new URL('../sample-script.json', import.meta.url), 'utf8'));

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
    meetingCreated: true,
    ...overrides,
  };
  const calls = [];
  const navigated = [];
  let importStarted = false;
  const app = {
    calls,
    navigated,
    async waitUntilReady() { return { title: 'meetily', url: 'http://tauri.localhost/' }; },
    async recordEvents() { return true; },
    async takeEvents() { return state.events.shift() ?? []; },
    async navigate(path) { navigated.push(path); },
    async evaluate(script) {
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
        case 'parakeet_download_model':
        case 'whisper_download_model':
          if (state.downloadError) throw new CommandFailed(command, state.downloadError);
          state.modelStatus = 'Available';
          return null;
        case 'validate_audio_file_command':
          return { path: payload.path, filename: 'sample.wav', duration_seconds: 80, size_bytes: 1, format: 'WAV' };
        case 'start_import_audio_command':
          importStarted = true;
          return { message: 'Import started' };
        case 'is_import_in_progress_command':
          return state.busyAnswers.length > 1 ? state.busyAnswers.shift() : state.busyAnswers[0];
        case 'api_get_meetings':
          return importStarted && state.meetingCreated && state.busyAnswers.length <= 1
            ? [{ id: 'old', title: 'Other' }, { id: 'm-1', title: DEFAULT_OPTIONS.title }]
            : [{ id: 'old', title: 'Other' }];
        case 'api_get_meeting_transcripts':
          return { transcripts: state.transcripts, total_count: state.transcripts.length, has_more: false };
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
      { text: 'b', audio_start_time: 5, audio_end_time: 6 },
      { text: 'a', audio_start_time: 1, audio_end_time: 2 },
    ]),
    [
      { text: 'a', start: 1, end: 2 },
      { text: 'b', start: 5, end: 6 },
    ],
  );
});

test('a healthy app passes every check', async () => {
  const { app, report, shots } = await runWith();
  assert.deepEqual(failedNames(report), []);
  assert.ok(report.ok);
  assert.deepEqual(shots, ['01-first-launch', '02-meeting-page', '03-export-formats']);

  const started = app.calls.find((call) => call.command === 'start_import_audio_command');
  assert.deepEqual(started.payload, {
    sourcePath: 'C:\\smoke\\sample.wav',
    title: DEFAULT_OPTIONS.title,
    language: null,
    model: 'parakeet-tdt-0.6b-v3-int8',
    provider: 'parakeet',
    splitter: { mode: 'hybrid', hybrid: { target_span_ms: 20000 } },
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
  assert.deepEqual(app.navigated, ['/meeting-details?id=m-1']);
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
  assert.throws(() => engineChoice({ engine: 'qwen' }), /unknown speech engine "qwen" \(known: parakeet, whisper\)/);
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
  await unrecorded.invoke('start_import_audio_command', {});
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

test('the Export button selector matches the component', () => {
  const component = readFileSync(
    new URL('../../../frontend/src/components/MeetingDetails/ExportMemoButton.tsx', import.meta.url),
    'utf8',
  );
  const title = EXPORT_BUTTON.match(/title="([^"]+)"/)[1];
  assert.ok(component.includes(`'${title}'`), 'the button title in the app changed; update EXPORT_BUTTON');
});
