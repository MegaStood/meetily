// Starts the installed app so that its web view accepts a debugging
// connection from this machine, and stops it again. Only meant for a test
// machine: a debugging port lets any local program control the app's page.

import { spawn } from 'node:child_process';
import { closeSync, openSync } from 'node:fs';

import { debuggerVersion } from './cdp.mjs';
import { sleep } from './tauri-app.mjs';
import { run } from './windows.mjs';

const BROWSER_ARGUMENTS = 'WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS';

/** Machine-wide WebView2 setting: extra browser arguments per app .exe name. */
export const POLICY_KEY = 'HKLM\\Software\\Policies\\Microsoft\\Edge\\WebView2\\AdditionalBrowserArguments';

/** Browser arguments that open a debugging port for programs on this machine. */
export function debuggingArguments(port) {
  return `--remote-debugging-port=${port} --remote-allow-origins=*`;
}

/**
 * The environment that makes WebView2 open the debugging port. WebView2 adds
 * these arguments to the ones the app passes itself, but only for an app that
 * does not run as administrator.
 */
export function debuggingEnv(env, port) {
  return { ...env, [BROWSER_ARGUMENTS]: [env[BROWSER_ARGUMENTS], debuggingArguments(port)].filter(Boolean).join(' ') };
}

/**
 * Writes the machine-wide setting that gives the app the debugging port.
 * An app that runs as administrator, as everything does on GitHub's Windows
 * machines, ignores the environment variable and only accepts this setting
 * (see "For an elevated host app" in Microsoft's WebView2 security guide).
 * Returns false when the setting could not be written, which is normal
 * without administrator rights.
 */
export function allowDebugging(exeName, port, runner = run) {
  const added = runner('reg', ['add', POLICY_KEY, '/v', exeName, '/t', 'REG_SZ', '/d', debuggingArguments(port), '/f']);
  return added.status === 0;
}

/** Removes the setting written by `allowDebugging`. */
export function disallowDebugging(exeName, runner = run) {
  runner('reg', ['delete', POLICY_KEY, '/v', exeName, '/f']);
}

/**
 * Starts the app; `stopped()` tells how it ended, or null while it runs.
 * With `outputPath`, what the app prints (including messages of the speech
 * libraries, which are in no log file) is added to that file.
 */
export function startApp(appExe, port, { spawnImpl = spawn, env = process.env, outputPath = null } = {}) {
  const output = outputPath ? openSync(outputPath, 'a') : null;
  let child;
  try {
    const stdio = output === null ? 'ignore' : ['ignore', output, output];
    child = spawnImpl(appExe, [], { stdio, detached: true, env: debuggingEnv(env, port) });
  } finally {
    // The app holds its own copy of the file; this one is no longer needed.
    if (output !== null) closeSync(output);
  }
  child.unref?.();
  let ended = null;
  child.on('exit', (code, signal) => { ended = { code, signal }; });
  child.on('error', (error) => { ended = { error: error.message }; });
  return { pid: child.pid, stopped: () => ended };
}

/**
 * Waits until the app's web view answers on the debugging port and returns
 * its version answer. Throws when the app stops first or time runs out.
 */
export async function waitForDebugger(app, port, { timeoutMs = 90_000, intervalMs = 1000, probe = debuggerVersion, pause = sleep, now = Date.now } = {}) {
  const deadline = now() + timeoutMs;
  for (;;) {
    const version = await probe(port);
    if (version) return version;
    const ended = app.stopped();
    if (ended) throw new Error(`the app stopped before its page could be reached: ${JSON.stringify(ended)}`);
    if (now() >= deadline) {
      throw new Error(`the app is running, but its web view did not open the test connection within ${timeoutMs / 1000} s`);
    }
    await pause(intervalMs);
  }
}

/** Ends the app and everything it started. */
export function stopApp(app, runner = run) {
  if (app?.pid && !app.stopped()) runner('taskkill', ['/PID', String(app.pid), '/T', '/F']);
}
