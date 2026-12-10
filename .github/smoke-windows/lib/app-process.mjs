// Starts the installed app so that its web view accepts a debugging
// connection from this machine, and stops it again.

import { spawn } from 'node:child_process';

import { debuggerVersion } from './cdp.mjs';
import { sleep } from './tauri-app.mjs';
import { run } from './windows.mjs';

const BROWSER_ARGUMENTS = 'WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS';

/**
 * The environment that makes WebView2 open a debugging port on this machine.
 * WebView2 adds these arguments to the ones the app passes itself.
 */
export function debuggingEnv(env, port) {
  const wanted = [`--remote-debugging-port=${port}`, '--remote-allow-origins=*'];
  return { ...env, [BROWSER_ARGUMENTS]: [env[BROWSER_ARGUMENTS], ...wanted].filter(Boolean).join(' ') };
}

/** Starts the app; `stopped()` tells how it ended, or null while it runs. */
export function startApp(appExe, port, { spawnImpl = spawn, env = process.env } = {}) {
  const child = spawnImpl(appExe, [], { stdio: 'ignore', detached: true, env: debuggingEnv(env, port) });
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
