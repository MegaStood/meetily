#!/usr/bin/env node
// Drives the installed app through Microsoft Edge WebDriver: first launch,
// model download, import of the synthetic sample with audio splitting on,
// and a look at the meeting page. Writes a report, screenshots and logs.
//
// Usage: node import-smoke.mjs --app-exe <meetily.exe> --sample <wav>
//          --out <folder> [--script <json>] [--model base] [--span-secs 20]

import { appendFileSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { parseArgs } from 'node:util';

import { validateScript } from './lib/checks.mjs';
import { ensureEdgeDriver, startEdgeDriver } from './lib/edge-driver.mjs';
import { Report } from './lib/report.mjs';
import { DEFAULT_OPTIONS, runImportScenario } from './lib/scenario.mjs';
import { TauriApp, waitFor } from './lib/tauri-app.mjs';
import { WebDriverClient, webview2Capabilities } from './lib/webdriver.mjs';

const here = dirname(fileURLToPath(import.meta.url));

function readOptions() {
  const { values } = parseArgs({
    options: {
      'app-exe': { type: 'string' },
      sample: { type: 'string' },
      out: { type: 'string' },
      script: { type: 'string', default: join(here, 'sample-script.json') },
      model: { type: 'string', default: DEFAULT_OPTIONS.model },
      'span-secs': { type: 'string', default: String(DEFAULT_OPTIONS.spanSecs) },
      'driver-port': { type: 'string', default: '9515' },
    },
  });
  for (const name of ['app-exe', 'sample', 'out']) {
    if (!values[name]) throw new Error(`--${name} is required`);
  }
  return {
    appExe: resolve(values['app-exe']),
    outDir: resolve(values.out),
    scriptPath: resolve(values.script),
    driverPort: Number(values['driver-port']),
    scenario: {
      ...DEFAULT_OPTIONS,
      samplePath: resolve(values.sample),
      model: values.model,
      spanSecs: Number(values['span-secs']),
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

  let driver = null;
  let session = null;
  const artifacts = {
    async screenshot(name) {
      if (session) writeFileSync(join(options.outDir, `${name}.png`), await session.screenshot());
    },
  };

  try {
    const found = await ensureEdgeDriver({ workDir: options.outDir });
    report.pass('A matching Microsoft Edge WebDriver is available', found.detail);

    driver = startEdgeDriver(found.exe, options.driverPort, join(options.outDir, 'msedgedriver.log'));
    const client = new WebDriverClient(`http://127.0.0.1:${options.driverPort}`);
    await waitFor(() => client.isReady(), {
      timeoutMs: 30_000,
      intervalMs: 500,
      describe: () => 'Microsoft Edge WebDriver did not start',
    });

    session = await client.newSession(webview2Capabilities(options.appExe));
    await session.setTimeouts({ script: 60_000, pageLoad: 120_000 });
    report.pass('The installed app starts under test control', `WebView2 ${session.capabilities.browserVersion ?? 'version unknown'}`);

    const app = new TauriApp(session);
    await runImportScenario({ app, report, script, options: options.scenario, artifacts });
  } catch (error) {
    report.fail('The test runs to the end', error.message);
    await artifacts.screenshot('99-at-the-problem').catch(() => {});
  } finally {
    if (session) await session.close().catch(() => {});
    if (driver) driver.kill();
  }

  report.note(
    `Speech model: Whisper ${options.scenario.model}; pieces of at most ${options.scenario.spanSecs} s; ` +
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
