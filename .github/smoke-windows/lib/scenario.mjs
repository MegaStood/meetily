// What the smoke test does inside the running app, step by step. It only
// needs an `app` with `waitUntilReady`, `invoke`, `recordEvents`, `takeEvents`,
// `navigate` and `evaluate`, so the whole flow can be tested with a fake app.

import { CdpError, PageSilent } from './cdp.mjs';
import { evaluateTranscript, glossaryHits, wordAccuracy } from './checks.mjs';
import { sleep, waitFor } from './tauri-app.mjs';

export const IMPORT_EVENTS = ['import-progress', 'import-warning', 'import-error', 'import-complete'];
export const EXPORT_BUTTON = 'button[title="Save the transcript as a memo file"]';

/** The splitter setting the import dialog sends for "split at pauses". */
export function splitterSetting(spanSecs) {
  return { mode: 'hybrid', hybrid: { target_span_ms: Math.round(spanSecs * 1000) } };
}

/** Transcript rows of the app as `{ text, start, end }`, earliest first. */
export function toRows(transcripts) {
  return transcripts
    .map((row) => ({
      text: String(row.text ?? ''),
      start: Number(row.audio_start_time),
      end: Number(row.audio_end_time),
    }))
    .sort((a, b) => a.start - b.start);
}

function statusOf(model) {
  return typeof model?.status === 'string' ? model.status : JSON.stringify(model?.status ?? 'unknown');
}

/**
 * The speech engines an import can use, with the app commands for their
 * models. Parakeet is the app's default engine and runs on the processor.
 * Whisper in a Vulkan build needs a graphics card with a Vulkan driver: on a
 * machine without one the app ends as soon as Whisper starts.
 * Qwen3-ASR runs in the app's helper process; its model (2.4 GB) is
 * downloaded by the app on first use.
 */
export const ENGINES = Object.freeze({
  parakeet: Object.freeze({
    label: 'Parakeet',
    provider: 'parakeet',
    defaultModel: 'parakeet-tdt-0.6b-v3-int8',
    init: 'parakeet_init',
    list: 'parakeet_get_available_models',
    download: 'parakeet_download_model',
    sendsLanguage: false, // the import dialog hides the language choice for it
  }),
  whisper: Object.freeze({
    label: 'Whisper',
    provider: 'whisper',
    defaultModel: 'base',
    init: null,
    list: 'whisper_get_available_models',
    download: 'whisper_download_model',
    sendsLanguage: true,
  }),
  qwen: Object.freeze({
    label: 'Qwen3-ASR',
    provider: 'qwen-asr',
    defaultModel: 'qwen3-asr-1.7b-q8',
    init: null,
    list: 'qwen_asr_get_available_models',
    download: 'qwen_asr_download_model',
    sendsLanguage: true,
    takesGlossary: true,
  }),
});

/** The engine and model named by the options; throws for an unknown engine. */
export function engineChoice(options) {
  const engine = ENGINES[options.engine];
  if (!engine) {
    throw new Error(`unknown speech engine "${options.engine}" (known: ${Object.keys(ENGINES).join(', ')})`);
  }
  return { engine, model: options.model || engine.defaultModel };
}

/** Makes sure the speech model is on disk, downloading it when needed. */
export async function ensureModel(app, report, options, now = Date.now) {
  const name = 'The speech model is available';
  const { engine, model } = engineChoice(options);
  if (engine.init) await app.invoke(engine.init);
  const find = async () => (await app.invoke(engine.list)).find((candidate) => candidate.name === model);
  const listed = await find();
  if (!listed) {
    return report.fail(name, `the app does not list a ${engine.label} model called "${model}"`);
  }
  if (statusOf(listed) === 'Available') {
    return report.pass(name, `${engine.label} ${model} was already downloaded`);
  }
  const started = now();
  await app.invoke(engine.download, { modelName: model }, { timeoutMs: options.downloadTimeoutMs });
  const after = await find();
  const seconds = ((now() - started) / 1000).toFixed(0);
  return report.check(
    name,
    statusOf(after) === 'Available',
    `${engine.label} ${model} (${listed.size_mb} MB) downloaded by the app in ${seconds} s, status ${statusOf(after)}`,
  );
}

/** The arguments of the app's import command for one recording. */
export function importArguments({ engine, model }, { samplePath, title, language, splitter, glossary }) {
  return {
    sourcePath: samplePath,
    title,
    language: engine.sendsLanguage ? (language ?? null) : null,
    model,
    provider: engine.provider,
    splitter: splitter ?? null,
    glossary: engine.takesGlossary ? (glossary ?? null) : null,
  };
}

/**
 * Waits for the import to finish. Returns the new meeting, or throws with the
 * reason the app gave.
 */
export async function waitForImport(app, options, { pause = sleep, now = Date.now } = {}) {
  const started = now();
  const deadline = started + options.importTimeoutMs;
  const stages = [];
  let idlePolls = 0;
  // Asks the page; a page that has stopped answering ends the wait with the
  // moment and the last stage, because nothing more can be learned from it.
  const ask = (question) =>
    question().catch((error) => {
      if (!(error instanceof PageSilent)) throw error;
      const reached = stages.length ? `the last stage it reported was "${stages.at(-1)}"` : 'it had reported no stage yet';
      throw new Error(`${error.message}, ${Math.round((now() - started) / 1000)} s after the import started; ${reached}`);
    });
  for (;;) {
    const events = await ask(() => app.takeEvents()).catch((error) => {
      if (error instanceof CdpError) return []; // events are not recorded
      throw error;
    });
    for (const event of events) {
      if (event.name === 'import-error') {
        throw new Error(`the app reported: ${JSON.stringify(event.payload)}`);
      }
      const stage = event.payload?.stage;
      if (event.name === 'import-progress' && stage && stages.at(-1) !== stage) stages.push(stage);
    }
    const busy = await ask(() => app.invoke('is_import_in_progress_command'));
    const meetings = await ask(() => app.invoke('api_get_meetings', {}));
    const meeting = meetings.find((candidate) => candidate.title === options.title);
    if (meeting && !busy) return { meeting, stages };

    idlePolls = busy ? 0 : idlePolls + 1;
    if (idlePolls >= 5) {
      throw new Error('the import stopped without creating a meeting (see the app log)');
    }
    if (now() >= deadline) {
      throw new Error(`the import was still running after ${Math.round(options.importTimeoutMs / 1000)} s`);
    }
    await pause(options.pollMs);
  }
}

/** Imports the sample with splitting on and checks the transcript. */
export async function importAndCheck(app, report, script, options, timing = {}) {
  const info = await app.invoke('validate_audio_file_command', { path: options.samplePath });
  report.check(
    'The app reads the sample recording',
    info.duration_seconds >= 20,
    `${info.filename}: ${Number(info.duration_seconds).toFixed(1)} s, ${info.format}`,
  );

  const now = timing.now ?? Date.now;
  const started = now();
  await app.invoke(
    'start_import_audio_command',
    importArguments(engineChoice(options), {
      samplePath: options.samplePath,
      title: options.title,
      language: script.language,
      splitter: splitterSetting(options.spanSecs),
    }),
  );

  let outcome;
  try {
    outcome = await waitForImport(app, options, timing);
  } catch (error) {
    report.fail('The import finishes and creates a meeting', error.message);
    return null;
  }
  const seconds = (now() - started) / 1000;
  report.pass(
    'The import finishes and creates a meeting',
    `done in ${seconds.toFixed(0)} s for ${Number(info.duration_seconds).toFixed(0)} s of audio` +
      (outcome.stages.length ? `; stages: ${outcome.stages.join(', ')}` : ''),
  );

  const page = await app.invoke('api_get_meeting_transcripts', {
    meetingId: outcome.meeting.id,
    limit: 500,
    offset: 0,
  });
  const rows = toRows(page.transcripts ?? []);
  for (const result of evaluateTranscript(script, rows, {
    audioSeconds: info.duration_seconds,
    minRows: options.minRows,
    minCoverage: options.minCoverage,
    maxRowSeconds: options.spanSecs,
  })) {
    report.check(result.name, result.ok, result.detail);
  }
  const accuracy = wordAccuracy(script, rows);
  report.note(
    `Word for word: ${accuracy.changes} of the ${accuracy.words} script words were replaced, left out or added ` +
      `(word error rate ${(accuracy.errorRate * 100).toFixed(1)} %). Not a pass or fail check.`,
  );
  report.table(
    'Transcript of the synthetic sample',
    ['From', 'To', 'Text'],
    rows.map((row) => [`${row.start.toFixed(1)} s`, `${row.end.toFixed(1)} s`, row.text]),
  );
  return { meeting: outcome.meeting, rows };
}

/**
 * Imports a short recording full of unusual names twice, without and with a
 * glossary of those names, and reports how the names were written. These are
 * extras: they show what the glossary does on this machine, they do not fail
 * the test.
 */
export async function compareGlossary(app, report, options, timing = {}) {
  const extra = { required: false };
  const name = 'A glossary helps with the spelling of names';
  const { samplePath, script } = options.glossaryTrial;
  const terms = script.glossary;
  const choice = engineChoice(options);
  if (!choice.engine.takesGlossary) {
    report.add(name, 'skip', `${choice.engine.label} takes no glossary`, extra);
    return;
  }
  try {
    const runs = [];
    for (const [label, glossary] of [
      ['without a glossary', null],
      ['with the glossary', terms.join('\n')],
    ]) {
      const title = `${options.title}, names ${label}`;
      await app.invoke(
        'start_import_audio_command',
        importArguments(choice, { samplePath, title, language: script.language, glossary }),
      );
      const { meeting } = await waitForImport(app, { ...options, title }, timing);
      const page = await app.invoke('api_get_meeting_transcripts', { meetingId: meeting.id, limit: 500, offset: 0 });
      const rows = toRows(page.transcripts ?? []);
      runs.push({ label, rows, hits: glossaryHits(terms, rows) });
    }
    const [without, withGlossary] = runs;
    report.check(
      name,
      withGlossary.hits.found.length > 0 && withGlossary.hits.found.length >= without.hits.found.length,
      `names written as in the glossary: ${without.hits.found.length} of ${terms.length} without it, ` +
        `${withGlossary.hits.found.length} of ${terms.length} with it`,
      extra,
    );
    report.table(
      `Unusual names, heard by ${choice.engine.label} (glossary: ${terms.join(', ')})`,
      ['Run', 'Written as in the glossary', 'Not written that way', 'Transcript'],
      runs.map((run) => [
        run.label,
        run.hits.found.join(', ') || 'none',
        run.hits.missing.join(', ') || 'none',
        run.rows.map((row) => row.text).join(' '),
      ]),
    );
  } catch (error) {
    report.fail(name, error.message, extra);
  }
}

/**
 * Opens the new meeting in the app's own window and looks for the transcript
 * and the Export button. These are extras: a failure here is reported but
 * does not fail the test, because it steps past the first-run setup pages.
 */
export async function lookAtMeetingPage(app, report, artifacts, meeting, rows, options, timing = {}) {
  const extra = { required: false };
  try {
    const model = await app.invoke('builtin_ai_get_recommended_model');
    await app.invoke('complete_onboarding', { model });
    await app.navigate(`/meeting-details?id=${encodeURIComponent(meeting.id)}`);

    const firstWords = rows.find((row) => row.text.trim())?.text.trim().split(/\s+/).slice(0, 3).join(' ') ?? '';
    const seen = await waitFor(
      () =>
        app.evaluate(
          `const [selector, words] = arguments;
           const text = document.body ? document.body.innerText : '';
           const button = document.querySelector(selector);
           return button && (!words || text.includes(words)) ? { disabled: button.disabled } : null;`,
          [EXPORT_BUTTON, firstWords],
        ),
      { timeoutMs: options.pageTimeoutMs, intervalMs: options.pollMs, describe: () => 'not found on the meeting page', ...timing },
    ).catch((error) => ({ error: error.message }));

    await artifacts.screenshot('02-meeting-page');
    report.check(
      'The meeting page shows the transcript and the Export button',
      !seen.error && seen.disabled === false,
      seen.error ?? (seen.disabled ? 'the Export button is there but switched off' : 'transcript text and an active Export button found'),
      extra,
    );
    if (seen.error) return;

    const formats = await app.evaluate(
      `const button = document.querySelector(arguments[0]);
       button.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true, cancelable: true, button: 0, pointerType: 'mouse' }));
       return true;`,
      [EXPORT_BUTTON],
    ).then(() =>
      waitFor(
        () =>
          app.evaluate(
            `const items = [...document.querySelectorAll('[role="menuitem"]')].map((item) => item.innerText.replace(/\\s+/g, ' ').trim());
             return items.length ? items : null;`,
          ),
        { timeoutMs: 10_000, intervalMs: 500, describe: () => 'the format menu did not open', ...timing },
      ),
    );
    await artifacts.screenshot('03-export-formats');
    report.check('The Export button offers the memo formats', formats.length >= 4, formats.join('; '), extra);
  } catch (error) {
    await artifacts.screenshot('02-meeting-page-problem').catch(() => {});
    report.fail('The meeting page shows the transcript and the Export button', error.message, extra);
  }
}

/** The whole flow, from the first page of the freshly installed app. */
export async function runImportScenario({ app, report, script, options, artifacts, timing = {} }) {
  const page = await app.waitUntilReady(options.readyTimeoutMs);
  report.pass('The app window loads its page', `"${page.title}" at ${page.url}`);
  await artifacts.screenshot('01-first-launch');

  await app.recordEvents(IMPORT_EVENTS).catch((error) => report.note(`App events are not recorded: ${error.message}`));

  await waitFor(async () => (await app.invoke('check_first_launch')) === false, {
    timeoutMs: options.databaseTimeoutMs,
    intervalMs: options.pollMs,
    describe: () => 'the app did not create its database',
    ...timing,
  });
  report.pass('The app creates its database on first launch', 'check_first_launch turned false');

  if (!(await ensureModel(app, report, options, timing.now))) return;

  const imported = await importAndCheck(app, report, script, options, timing);
  if (!imported) return;

  await lookAtMeetingPage(app, report, artifacts, imported.meeting, imported.rows, options, timing);

  if (options.glossaryTrial) await compareGlossary(app, report, options, timing);
}

export const DEFAULT_OPTIONS = Object.freeze({
  engine: 'parakeet',
  model: null, // the engine's default model
  spanSecs: 20,
  title: 'Smoke test meeting',
  glossaryTrial: null, // { samplePath, script } to compare a glossary's effect
  minRows: 2,
  minCoverage: 0.7,
  pollMs: 2000,
  readyTimeoutMs: 120_000,
  databaseTimeoutMs: 90_000,
  downloadTimeoutMs: 15 * 60_000,
  importTimeoutMs: 15 * 60_000,
  pageTimeoutMs: 45_000,
});
