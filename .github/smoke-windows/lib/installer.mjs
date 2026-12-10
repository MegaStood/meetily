// Installs the app silently from the build's installers and checks that it
// starts. Programs are run through an injected `runner`, and file checks
// through an injected `exists`, so the decisions can be tested anywhere.

import { spawn } from 'node:child_process';
import { existsSync } from 'node:fs';
import { win32 as winPath } from 'node:path';

import { sleep } from './tauri-app.mjs';
import { endAppProcesses, findInstalledExe, parseWindowTitle, run } from './windows.mjs';

/** Programs the app needs next to its own .exe. */
export const HELPERS = ['llama-helper.exe', 'ffmpeg.exe'];

/** msiexec exit codes that mean success (3010: success, restart wanted). */
const MSI_OK = new Set([0, 3010]);

/** Picks the setup .exe and the .msi out of the files of a build. */
export function findInstallers(files) {
  const byEnding = (ending) => files.find((file) => file.toLowerCase().endsWith(ending)) ?? null;
  return { nsis: byEnding('-setup.exe'), msi: byEnding('.msi') };
}

/** Installs the .msi, checks the app is there, removes it again. */
export function checkMsi(msi, report, { productName, logPath, runner = run, exists = existsSync, env = process.env }) {
  const install = runner('msiexec', ['/i', msi, '/qn', '/norestart', '/l*v', logPath]);
  const exe = findInstalledExe(productName, { env, runner, exists });
  report.check(
    'The .msi installs without questions',
    MSI_OK.has(install.status) && exe !== null,
    `msiexec exit code ${install.status}; app ${exe ? `at ${exe}` : 'not found'}`,
  );
  if (exe === null) return;

  const remove = runner('msiexec', ['/x', msi, '/qn', '/norestart']);
  const left = exists(exe);
  report.check(
    'The .msi uninstalls again',
    MSI_OK.has(remove.status) && !left,
    `msiexec exit code ${remove.status}; app ${left ? 'still there' : 'removed'}`,
  );
}

/** Runs the setup .exe silently and returns the installed app's path, or null. */
export function installWithSetup(setupExe, report, { productName, runner = run, exists = existsSync, env = process.env }) {
  const install = runner(setupExe, ['/S']);
  const exe = findInstalledExe(productName, { env, runner, exists });
  report.check(
    'The setup .exe installs without questions',
    install.status === 0 && exe !== null,
    `setup exit code ${install.status}; app ${exe ? `at ${exe}` : 'not found'}`,
  );
  if (exe === null) return null;

  const folder = winPath.dirname(exe);
  const missing = HELPERS.filter((name) => !exists(winPath.join(folder, name)));
  report.check(
    'The helper programs are installed next to the app',
    missing.length === 0,
    missing.length ? `missing: ${missing.join(', ')}` : HELPERS.join(', '),
  );
  return exe;
}

/**
 * Starts the app the way a user would and checks that it is still running
 * after `settleMs`. The app is closed again afterwards.
 */
export async function launchCheck(appExe, report, { settleMs = 20_000, runner = run, spawnImpl = spawn, pause = sleep } = {}) {
  const child = spawnImpl(appExe, [], { stdio: 'ignore', detached: true });
  child.unref?.();
  let stopped = null;
  child.on('exit', (code, signal) => { stopped = { code, signal }; });
  child.on('error', (error) => { stopped = { error: error.message }; });

  let title = null;
  for (let waited = 0; waited < settleMs && !stopped; waited += 2000) {
    await pause(2000);
    if (!title && child.pid) {
      const listing = runner('tasklist', ['/V', '/FO', 'CSV', '/NH', '/FI', `PID eq ${child.pid}`]);
      title = parseWindowTitle(listing.stdout, child.pid);
    }
  }

  report.check(
    'The app starts and keeps running',
    !stopped,
    stopped ? `it stopped right after starting: ${JSON.stringify(stopped)}` : `still running after ${settleMs / 1000} s`,
  );
  report.add(
    'The app opens a window',
    title ? 'pass' : 'info',
    title ? `window title "${title}"` : 'no window title reported by Windows; the next stage checks the page itself',
    { required: false },
  );

  if (child.pid) runner('taskkill', ['/PID', String(child.pid), '/T', '/F']);
  endAppProcesses(winPath.basename(appExe), runner);
  await pause(3000);
}
