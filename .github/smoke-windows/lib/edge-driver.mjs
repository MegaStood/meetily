// Finds (or downloads) the Microsoft Edge WebDriver that fits the WebView2
// runtime on this machine and runs it.

import { spawn } from 'node:child_process';
import { existsSync, mkdirSync, openSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

import { chooseEdgeDriver, parseVersion, run, webview2Version } from './windows.mjs';

const DRIVER_EXE = 'msedgedriver.exe';

function versionOfDriver(exe, runner) {
  if (!exe || !existsSync(exe)) return null;
  return parseVersion(runner(exe, ['--version']).stdout);
}

/**
 * Returns `{ exe, detail }` for a driver that fits the installed WebView2
 * runtime. Throws when none can be had.
 */
export async function ensureEdgeDriver({ workDir, env = process.env, runner = run, fetchImpl = globalThis.fetch }) {
  const runtimeVersion = webview2Version(runner);
  const localExe = env.EDGEWEBDRIVER ? join(env.EDGEWEBDRIVER, DRIVER_EXE) : null;
  const decision = chooseEdgeDriver({ runtimeVersion, localDriverVersion: versionOfDriver(localExe, runner) });

  if (decision.action === 'fail') throw new Error(decision.reason);
  if (decision.action === 'use-local') return { exe: localExe, detail: decision.reason };

  const folder = join(workDir, 'edgedriver');
  mkdirSync(folder, { recursive: true });
  const response = await fetchImpl(decision.url, { signal: AbortSignal.timeout(120_000) });
  if (!response.ok) {
    throw new Error(`${decision.reason}; download of ${decision.url} failed with HTTP ${response.status}`);
  }
  const zip = join(folder, 'edgedriver.zip');
  writeFileSync(zip, Buffer.from(await response.arrayBuffer()));
  // Windows ships a tar that unpacks zip files.
  const unpack = runner('tar', ['-xf', zip, '-C', folder]);
  const exe = join(folder, DRIVER_EXE);
  if (unpack.status !== 0 || !existsSync(exe)) {
    throw new Error(`could not unpack ${zip}: ${unpack.stderr.trim()}`);
  }
  return { exe, detail: `${decision.reason}; downloaded ${runtimeVersion}` };
}

/** Starts the driver on `port`, writing its output to `logPath`. */
export function startEdgeDriver(exe, port, logPath) {
  const log = openSync(logPath, 'a');
  return spawn(exe, [`--port=${port}`], { stdio: ['ignore', log, log], windowsHide: true });
}
