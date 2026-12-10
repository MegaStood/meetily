#!/usr/bin/env node
// Starts the installed app with a debugging connection to its page and takes
// it through: first launch, model download, import of the synthetic sample
// with audio splitting on, and a look at the meeting page. Writes a report
// and screenshots.
//
// Usage: node import-smoke.mjs --app-exe <meetily.exe> --sample <wav>
//          --out <folder> [--script <json>] [--engine parakeet|whisper|qwen]
//          [--model <name>] [--span-secs 20] [--title <meeting title>]
//          [--glossary-sample <wav> --glossary-script <json>]
//          [--speaker-sample <wav> --speaker-script <json>]

import { appendFileSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve, win32 as winPath } from 'node:path';
import { fileURLToPath } from 'node:url';
import { parseArgs } from 'node:util';

import { allowDebugging, disallowDebugging, startApp, stopApp, waitForDebugger } from './lib/app-process.mjs';
import { CdpSession, listTargets, pickPageTarget } from './lib/cdp.mjs';
import { validateScript } from './lib/checks.mjs';
import { describeAppState } from './lib/diagnostics.mjs';
import { Report } from './lib/report.mjs';
import { DEFAULT_OPTIONS, engineChoice, runImportScenario } from './lib/scenario.mjs';
import { TauriApp, waitFor } from './lib/tauri-app.mjs';
import { endAppProcesses, webviewCommandLines } from './lib/windows.mjs';

const here = dirname(fileURLToPath(import.meta.url));

function readOptions() {
  const { values } = parseArgs({
    options: {
      'app-exe': { type: 'string' },
      sample: { type: 'string' },
      out: { type: 'string' },
      script: { type: 'string', default: join(here, 'sample-script.json') },
      engine: { type: 'string', default: DEFAULT_OPTIONS.engine },
      model: { type: 'string' },
      'span-secs': { type: 'string', default: String(DEFAULT_OPTIONS.spanSecs) },
      title: { type: 'string', default: DEFAULT_OPTIONS.title },
      'glossary-sample': { type: 'string' },
      'glossary-script': { type: 'string', default: join(here, 'glossary-script.json') },
      'speaker-sample': { type: 'string' },
      'speaker-script': { type: 'string', default: join(here, 'speakers-script.json') },
      'debug-port': { type: 'string', default: '9333' },
    },
  });
  for (const name of ['app-exe', 'sample', 'out']) {
    if (!values[name]) throw new Error(`--${name} is required`);
  }
  return {
    appExe: resolve(values['app-exe']),
    outDir: resolve(values.out),
    scriptPath: resolve(values.script),
    debugPort: Number(values['debug-port']),
    scenario: {
      ...DEFAULT_OPTIONS,
      samplePath: resolve(values.sample),
      engine: values.engine,
      model: values.model ?? null,
      spanSecs: Number(values['span-secs']),
      title: values.title,
      // A second, short recording of unusual names: imported without and
      // with a glossary to show what the glossary does.
      glossaryTrial: values['glossary-sample']
        ? {
            samplePath: resolve(values['glossary-sample']),
            script: JSON.parse(readFileSync(resolve(values['glossary-script']), 'utf8')),
          }
        : null,
      // A conversation of two voices, imported with speaker labels on.
      speakerTrial: values['speaker-sample']
        ? {
            samplePath: resolve(values['speaker-sample']),
            script: JSON.parse(readFileSync(resolve(values['speaker-script']), 'utf8')),
          }
        : null,
    },
  };
}

async function main() {
  const options = readOptions();
  mkdirSync(options.outDir, { recursive: true });
  const script = JSON.parse(readFileSync(options.scriptPath, 'utf8'));
  const report = new Report('Import with audio splitting in the installed app');
  const scriptProblems = validateScript(script);
  if (scriptProblems.length) throw new Error(`sample script: ${scriptProblems.join('; ')}`);
  const { engine, model } = engineChoice(options.scenario);

  let process_ = null;
  let session = null;
  const exeName = winPath.basename(options.appExe);
  const appOutput = join(options.outDir, 'app-output.log');
  const artifacts = {
    async screenshot(name) {
      if (session) writeFileSync(join(options.outDir, `${name}.png`), await session.screenshot());
    },
  };

  try {
    endAppProcesses(exeName);
    const machineWide = allowDebugging(exeName, options.debugPort);
    process_ = startApp(options.appExe, options.debugPort, { outputPath: appOutput });
    const version = await waitForDebugger(process_, options.debugPort);
    report.pass(
      'The installed app starts and its page can be reached',
      `web view: ${version.Browser ?? 'unknown version'}; debugging port set ${machineWide ? 'machine-wide for the test' : 'through the environment'}`,
    );

    const target = await waitFor(async () => pickPageTarget(await listTargets(options.debugPort)), {
      timeoutMs: 60_000,
      intervalMs: 1000,
      describe: () => 'the app opened no page',
    });
    session = await CdpSession.attach(target.webSocketDebuggerUrl);

    const app = new TauriApp(session);
    await runImportScenario({ app, report, script, options: options.scenario, artifacts });
  } catch (error) {
    report.fail('The test runs to the end', error.message);
    await artifacts.screenshot('99-at-the-problem').catch(() => {});
    if (!session) {
      // Never connected: show how the app's web view was really started.
      const lines = webviewCommandLines().map((line) => line.slice(0, 700));
      report.note(lines.length ? `Web view process: \`${lines.join('` and `')}\`` : 'No web view process of the app was running.');
    }
  } finally {
    if (!report.ok && process_) {
      // Ask Windows what the app is doing before it is stopped.
      const appName = exeName.replace(/\.exe$/i, '');
      for (const note of describeAppState(process_, appName, { outputPath: appOutput })) report.note(note);
    }
    if (session) session.close();
    stopApp(process_);
    endAppProcesses(exeName);
    disallowDebugging(exeName);
  }

  report.note(
    `Speech model: ${engine.label} ${model}; pieces of at most ${options.scenario.spanSecs} s; ` +
      'the recording is synthetic speech made on the test machine.',
  );
  writeFileSync(join(options.outDir, 'import-report.json'), `${JSON.stringify(report, null, 2)}\n`);
  writeFileSync(join(options.outDir, 'import-report.md'), report.toMarkdown());
  if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, `${report.toMarkdown()}\n`);
  console.log(report.toMarkdown());
  process.exitCode = report.ok ? 0 : 1;
}

main()
  .catch((error) => {
    console.error(error);
    process.exitCode = 1;
  })
  .finally(() => {
    // Normally the process ends by itself here. Should a leftover handle keep
    // it alive, end it after a moment instead of holding up the job.
    setTimeout(() => process.exit(process.exitCode ?? 0), 5000).unref();
  });
