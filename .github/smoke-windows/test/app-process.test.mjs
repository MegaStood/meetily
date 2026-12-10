import assert from 'node:assert/strict';
import { EventEmitter } from 'node:events';
import { test } from 'node:test';

import {
  POLICY_KEY,
  allowDebugging,
  debuggingEnv,
  disallowDebugging,
  startApp,
  stopApp,
  waitForDebugger,
} from '../lib/app-process.mjs';

function fakeClock() {
  let time = 0;
  return { now: () => time, pause: async (ms) => { time += ms; } };
}

function fakeSpawn() {
  const child = new EventEmitter();
  child.pid = 4242;
  const calls = [];
  return { child, calls, spawnImpl: (exe, args, options) => { calls.push({ exe, args, options }); return child; } };
}

test('debuggingEnv adds the debugging port and keeps existing arguments', () => {
  assert.deepEqual(debuggingEnv({ PATH: 'p' }, 9333), {
    PATH: 'p',
    WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: '--remote-debugging-port=9333 --remote-allow-origins=*',
  });
  assert.equal(
    debuggingEnv({ WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: '--lang=en' }, 1).WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS,
    '--lang=en --remote-debugging-port=1 --remote-allow-origins=*',
  );
});

test('startApp starts the app with the debugging environment and tracks its end', () => {
  const { child, calls, spawnImpl } = fakeSpawn();
  const app = startApp('C:\\app\\meetily.exe', 9333, { spawnImpl, env: { PATH: 'p' } });
  assert.equal(app.pid, 4242);
  assert.equal(app.stopped(), null);
  assert.equal(calls[0].exe, 'C:\\app\\meetily.exe');
  assert.match(calls[0].options.env.WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS, /--remote-debugging-port=9333/);
  child.emit('exit', 1, null);
  assert.deepEqual(app.stopped(), { code: 1, signal: null });
});

test('waitForDebugger returns the version once the web view answers', async () => {
  const answers = [null, null, { Browser: 'Edg/131.0' }];
  const version = await waitForDebugger({ stopped: () => null }, 9333, { probe: async () => answers.shift(), ...fakeClock() });
  assert.deepEqual(version, { Browser: 'Edg/131.0' });
});

test('waitForDebugger says when the app stopped or never opened the connection', async () => {
  await assert.rejects(
    waitForDebugger({ stopped: () => ({ code: 3, signal: null }) }, 9333, { probe: async () => null, ...fakeClock() }),
    /the app stopped before its page could be reached: \{"code":3/,
  );
  await assert.rejects(
    waitForDebugger({ stopped: () => null }, 9333, { probe: async () => null, timeoutMs: 5000, ...fakeClock() }),
    /did not open the test connection within 5 s/,
  );
});

test('stopApp ends a running app and leaves a stopped one alone', () => {
  const calls = [];
  const runner = (command, args) => { calls.push([command, ...args]); return { status: 0 }; };
  stopApp({ pid: 4242, stopped: () => null }, runner);
  stopApp({ pid: 4243, stopped: () => ({ code: 0 }) }, runner);
  stopApp(null, runner);
  assert.deepEqual(calls, [['taskkill', '/PID', '4242', '/T', '/F']]);
});

test('allowDebugging writes the machine-wide setting for the app and reports refusal', () => {
  const calls = [];
  const runner = (command, args) => { calls.push([command, ...args]); return { status: calls.length === 1 ? 0 : 1 }; };
  assert.equal(allowDebugging('meetily.exe', 9333, runner), true);
  assert.equal(allowDebugging('meetily.exe', 9333, runner), false, 'no administrator rights');
  assert.deepEqual(calls[0], [
    'reg', 'add', 'HKLM\\Software\\Policies\\Microsoft\\Edge\\WebView2\\AdditionalBrowserArguments',
    '/v', 'meetily.exe', '/t', 'REG_SZ', '/d', '--remote-debugging-port=9333 --remote-allow-origins=*', '/f',
  ]);
});

test('disallowDebugging removes the setting again', () => {
  const calls = [];
  disallowDebugging('meetily.exe', (command, args) => { calls.push([command, ...args]); return { status: 0 }; });
  assert.deepEqual(calls, [['reg', 'delete', POLICY_KEY, '/v', 'meetily.exe', '/f']]);
});
