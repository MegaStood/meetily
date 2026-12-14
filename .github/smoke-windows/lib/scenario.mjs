// What the smoke test does inside the running app, step by step. It only
// needs an `app` with `waitUntilReady`, `invoke`, `recordEvents`, `takeEvents`,
// `navigate` and `evaluate`, so the whole flow can be tested with a fake app.

import { CdpError, PageSilent } from './cdp.mjs';
import {
  dialogLayoutProblems,
  evaluateTranscript,
  glossaryHits,
  speakerAgreement,
  speakerLabelsOf,
  validateScript,
  wordAccuracy,
} from './checks.mjs';
import { sleep, waitFor } from './tauri-app.mjs';

export const IMPORT_EVENTS = ['import-progress', 'import-warning', 'import-error', 'import-complete'];
export const EXPORT_BUTTON = 'button[title="Save the transcript as a memo file"]';
export const RETRANSCRIBE_BUTTON = 'button[title="Retranscribe to enhance your recorded audio"]';
export const GLOSSARY_BOX = 'textarea[aria-label="Glossary"]';
/** Where the dialogs remember the model of the last import or re-transcription. */
export const LAST_MODEL_KEY = 'batchTranscriptionModel';
/** Part of the note the Qwen3-ASR language list shows for mixed meetings. */
export const MIXED_MEETING_NOTE = 'Choose Chinese (Mandarin)';

/** What the open dialog looks like; null until its model list is there. */
const DIALOG_STATE = `
  const dialog = document.querySelector('[role="dialog"]');
  if (!dialog) return null;
  const box = (node) => {
    const rect = node.getBoundingClientRect();
    return { left: rect.left, top: rect.top, right: rect.right, bottom: rect.bottom };
  };
  const text = dialog.innerText.replace(/\\s+/g, ' ').trim();
  if (!text.includes('Model')) return null;
  const glossary = dialog.querySelector(arguments[0]);
  const start = [...dialog.querySelectorAll('button')].find((button) => /start retranscription/i.test(button.innerText));
  return {
    text,
    choices: [...dialog.querySelectorAll('[role="combobox"]')].map((node) => node.innerText.replace(/\\s+/g, ' ').trim()),
    dialog: box(dialog),
    viewport: { width: window.innerWidth, height: window.innerHeight },
    content: { scrollWidth: dialog.scrollWidth, clientWidth: dialog.clientWidth },
    glossary: glossary ? { disabled: glossary.disabled } : null,
    start: start ? { ...box(start), disabled: start.disabled } : null,
  };`;

/** The splitter setting the import dialog sends for "split at pauses". */
export function splitterSetting(spanSecs) {
  return { mode: 'hybrid', hybrid: { target_span_ms: Math.round(spanSecs * 1000) } };
}

/** Transcript rows of the app as `{ text, start, end, speaker }`, earliest first. */
export function toRows(transcripts) {
  return transcripts
    .map((row) => ({
      text: String(row.text ?? ''),
      start: Number(row.audio_start_time),
      end: Number(row.audio_end_time),
      speaker: row.speaker ? String(row.speaker) : null,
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
export function importArguments(
  { engine, model },
  { samplePath, title, language, splitter, glossary, speakerLabels, speakerEngine },
) {
  const args = {
    sourcePath: samplePath,
    title,
    language: engine.sendsLanguage ? (language ?? null) : null,
    model,
    provider: engine.provider,
    splitter: splitter ?? null,
    glossary: engine.takesGlossary ? (glossary ?? null) : null,
  };
  // Sent only when asked for, like the dialogs' "Label speakers" switch.
  if (speakerLabels) {
    args.speakerLabels = true;
    if (speakerEngine) args.speakerEngine = speakerEngine;
  }
  return args;
}

/**
 * Waits for the import to finish. Returns the new meeting, or throws with the
 * reason the app gave.
 */
export async function waitForImport(app, options, { pause = sleep, now = Date.now } = {}) {
  const started = now();
  const deadline = started + options.importTimeoutMs;
  const stages = [];
  const warnings = [];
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
      if (event.name === 'import-warning') {
        warnings.push([event.payload?.warning, event.payload?.details].filter(Boolean).join(': '));
      }
      const stage = event.payload?.stage;
      if (event.name === 'import-progress' && stage && stages.at(-1) !== stage) stages.push(stage);
    }
    const busy = await ask(() => app.invoke('is_import_in_progress_command'));
    const meetings = await ask(() => app.invoke('api_get_meetings', {}));
    const meeting = meetings.find((candidate) => candidate.title === options.title);
    if (meeting && !busy) return { meeting, stages, warnings };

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
 * Returns whether the page was shown.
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
    if (seen.error) return false;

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
    return true;
  } catch (error) {
    await artifacts.screenshot('02-meeting-page-problem').catch(() => {});
    report.fail('The meeting page shows the transcript and the Export button', error.message, extra);
    return false;
  }
}

/**
 * Opens the re-transcribe dialog of the meeting, with the model under test
 * remembered as the last one used, and looks at it: does it fit in the app
 * window, and does it offer the glossary box for this engine? Extras, like
 * the other page checks. Nothing is started; the dialog is closed again.
 */
export async function lookAtRetranscribeDialog(app, report, artifacts, meeting, options, timing = {}) {
  const extra = { required: false };
  const fits = 'The re-transcribe dialog fits in the app window';
  const offers = 'The re-transcribe dialog offers the model and the glossary box';
  const { engine, model } = engineChoice(options);
  try {
    // A fresh page: the format menu of the Export button is still open.
    await app.navigate(`/meeting-details?id=${encodeURIComponent(meeting.id)}`);
    await waitFor(
      () =>
        app.evaluate(
          `const [selector, key, value] = arguments;
           const button = document.querySelector(selector);
           if (!button) return null;
           window.localStorage.setItem(key, value);
           button.click();
           return true;`,
          [RETRANSCRIBE_BUTTON, LAST_MODEL_KEY, `${engine.provider}:${model}`],
        ),
      { timeoutMs: options.pageTimeoutMs, intervalMs: options.pollMs, describe: () => 'the re-transcribe button was not found', ...timing },
    );
    await waitFor(() => app.evaluate(DIALOG_STATE, [GLOSSARY_BOX]), {
      timeoutMs: options.pageTimeoutMs,
      intervalMs: options.pollMs,
      describe: () => 'the dialog did not open with a model list',
      ...timing,
    });
    // Measured once more after the opening animation.
    await (timing.pause ?? sleep)(1000);
    const seen = await app.evaluate(DIALOG_STATE, [GLOSSARY_BOX]);
    await artifacts.screenshot('04-retranscribe-dialog');

    const problems = dialogLayoutProblems(seen);
    const size = (box) => `${Math.round(box.right - box.left)} x ${Math.round(box.bottom - box.top)} px`;
    report.check(
      fits,
      problems.length === 0,
      problems.length
        ? problems.join('; ')
        : `dialog ${size(seen.dialog)} in a window of ${Math.round(seen.viewport.width)} x ${Math.round(seen.viewport.height)} px, start button in view`,
      extra,
    );

    const takesGlossary = Boolean(engine.takesGlossary);
    const missing = [];
    const selected = seen.choices.find((choice) => choice.includes(engine.label));
    if (!selected) missing.push(`no ${engine.label} model is selected (lists show: ${seen.choices.join(' / ')})`);
    if (!seen.glossary) missing.push('no glossary box');
    else if (seen.glossary.disabled === takesGlossary) {
      missing.push(takesGlossary ? 'the glossary box is switched off' : 'the glossary box is not switched off');
    }
    if (takesGlossary && !seen.text.includes(MIXED_MEETING_NOTE)) missing.push('no note about mixed meetings');
    report.check(
      offers,
      missing.length === 0,
      missing.length
        ? missing.join('; ')
        : `"${selected}" selected; glossary box ${takesGlossary ? 'ready for typing, note about mixed meetings shown' : 'switched off, as this engine cannot use one'}`,
      extra,
    );

    await app
      .evaluate(
        `const cancel = [...document.querySelectorAll('[role="dialog"] button')].find((button) => button.innerText.trim() === 'Cancel');
         if (cancel) cancel.click();
         return Boolean(cancel);`,
      )
      .catch(() => {});
  } catch (error) {
    await artifacts.screenshot('04-retranscribe-dialog-problem').catch(() => {});
    report.fail(fits, error.message, extra);
  }
}

/**
 * Imports a short conversation between two voices with speaker labels on.
 * Required: the import labels every row (this runs the bundled speaker models
 * on this machine). Extra: each voice keeps one label and the two voices get
 * different ones; with synthetic voices that is a hint, not proof, of how
 * real meetings go. Afterwards the meeting page is pictured with the names.
 */
export async function checkSpeakerLabels(app, report, artifacts, options, timing = {}) {
  const name = 'Speaker labels are made for every row';
  const told = 'The two voices get different speaker labels';
  const { samplePath, script } = options.speakerTrial;
  const problems = validateScript(script);
  if (problems.length) {
    report.fail(name, `speaker script: ${problems.join('; ')}`);
    return;
  }
  const title = `${options.title}, speakers`;
  const now = timing.now ?? Date.now;
  try {
    // Which engines does this machine offer? GitHub's machines have no
    // graphics chip (no Nvidia card, and only Microsoft's display and
    // software adapters for DirectML), so Accurate must be greyed out here,
    // and asking for it anyway must fall back to Fast with a warning: that is
    // what this import does.
    const engines = await app.invoke('get_speaker_engines_command');
    report.check(
      'Accurate speaker labels are offered only with a graphics chip',
      engines && engines.accurateAvailable === Boolean(engines.accelerator),
      `accurate ${engines?.accurateAvailable ? 'available' : 'greyed out'}: "${engines?.accurateNote}" (device: ${JSON.stringify(engines?.accelerator ?? null)}; Nvidia: ${JSON.stringify(engines?.gpu)})`,
    );
    const speakerEngine = 'accurate';
    const started = now();
    await app.invoke(
      'start_import_audio_command',
      importArguments(engineChoice(options), {
        samplePath,
        title,
        language: script.language,
        splitter: splitterSetting(options.spanSecs),
        speakerLabels: true,
        speakerEngine,
      }),
    );
    const outcome = await waitForImport(app, { ...options, title }, timing);
    const seconds = (now() - started) / 1000;
    const page = await app.invoke('api_get_meeting_transcripts', { meetingId: outcome.meeting.id, limit: 500, offset: 0 });
    const rows = toRows(page.transcripts ?? []).filter((row) => row.text.trim());
    const unlabelled = rows.filter((row) => !row.speaker).length;
    const labels = speakerLabelsOf(rows);
    report.check(
      name,
      rows.length > 0 && unlabelled === 0,
      unlabelled || rows.length === 0
        ? `${unlabelled} of ${rows.length} rows have no speaker` + (outcome.warnings.length ? `; the app warned: ${outcome.warnings.join(' / ')}` : '')
        : `${rows.length} rows, speakers ${labels.join(', ')}; import done in ${seconds.toFixed(0)} s` +
            (outcome.stages.length ? `; stages: ${outcome.stages.join(', ')}` : ''),
    );
    if (!engines?.accurateAvailable) {
      const fellBack = outcome.warnings.some((warning) => warning.startsWith('Fast speaker labels were used'));
      report.check(
        'Accurate without a graphics chip falls back to Fast and says so',
        fellBack,
        fellBack
          ? outcome.warnings.find((warning) => warning.startsWith('Fast speaker labels were used'))
          : `no fallback warning; warnings: ${outcome.warnings.join(' / ') || 'none'}`,
      );
    } else {
      report.note(`This machine has a graphics chip: Accurate ran on ${engines.accelerator?.name} (${engines.accelerator?.kind}).`);
    }
    const agreement = speakerAgreement(script, rows);
    report.check(
      told,
      agreement.ok,
      agreement.byVoice.map((entry) => `voice ${entry.voice} -> ${entry.labels.join(' + ')}`).join('; ') +
        (agreement.unfound ? `; ${agreement.unfound} sentences not found in the transcript` : ''),
      { required: false },
    );
    report.table(
      'Conversation of two synthetic voices, with speaker labels',
      ['From', 'To', 'Speaker', 'Text'],
      rows.map((row) => [`${row.start.toFixed(1)} s`, `${row.end.toFixed(1)} s`, row.speaker ?? '-', row.text]),
    );
    await app.navigate(`/meeting-details?id=${encodeURIComponent(outcome.meeting.id)}`);
    await (timing.pause ?? sleep)(3000);
    await artifacts.screenshot('05-speaker-labels');
  } catch (error) {
    await artifacts.screenshot('05-speaker-labels-problem').catch(() => {});
    report.fail(name, error.message);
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

  const pageShown = await lookAtMeetingPage(app, report, artifacts, imported.meeting, imported.rows, options, timing);
  if (pageShown) await lookAtRetranscribeDialog(app, report, artifacts, imported.meeting, options, timing);

  if (options.glossaryTrial) await compareGlossary(app, report, options, timing);
  if (options.speakerTrial) await checkSpeakerLabels(app, report, artifacts, options, timing);
}

export const DEFAULT_OPTIONS = Object.freeze({
  engine: 'parakeet',
  model: null, // the engine's default model
  spanSecs: 20,
  title: 'Smoke test meeting',
  glossaryTrial: null, // { samplePath, script } to compare a glossary's effect
  speakerTrial: null, // { samplePath, script } of a two-voice conversation for speaker labels
  minRows: 2,
  minCoverage: 0.7,
  pollMs: 2000,
  readyTimeoutMs: 120_000,
  databaseTimeoutMs: 90_000,
  downloadTimeoutMs: 15 * 60_000,
  importTimeoutMs: 15 * 60_000,
  pageTimeoutMs: 45_000,
});
