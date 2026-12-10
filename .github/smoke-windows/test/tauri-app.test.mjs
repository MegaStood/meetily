import assert from 'node:assert/strict';
import { test } from 'node:test';

import { CommandFailed, TauriApp, waitFor } from '../lib/tauri-app.mjs';

/** A clock that only moves when `pause` is called. */
function fakeClock() {
  let time = 0;
  return { now: () => time, pause: async (ms) => { time += ms; } };
}

/**
 * A session stand-in. `commands` maps a command name to the list of states
 * returned by successive polls, for example [{state:'pending'}, {state:'done', value: 1}].
 */
function fakeSession({ commands = {}, pages = [], url = 'http://tauri.localhost/' } = {}) {
  const started = [];
  const running = new Map();
  const navigated = [];
  const recorded = [];
  return {
    started,
    navigated,
    recorded,
    async execute(script, args = []) {
      if (script.includes('document.readyState')) return pages.length > 1 ? pages.shift() : pages[0];
      if (script.includes('__smokeEvents = window.__smokeEvents ||')) {
        recorded.push(args[0]);
        return true;
      }
      if (script.includes('__smokeCalls = window.__smokeCalls')) {
        const [id, command, payload] = args;
        started.push({ command, payload });
        running.set(id, [...(commands[command] ?? [{ state: 'done', value: null }])]);
        return true;
      }
      if (script.includes('const call = store[id]')) {
        const states = running.get(args[0]);
        if (!states) return { state: 'lost' };
        return states.length > 1 ? states.shift() : states[0];
      }
      throw new Error(`unexpected script: ${script.slice(0, 40)}`);
    },
    async currentUrl() { return url; },
    async navigateTo(target) { navigated.push(target); },
  };
}

test('waitFor returns the first truthy value', async () => {
  const clock = fakeClock();
  const values = [null, 0, 'ready'];
  assert.equal(await waitFor(async () => values.shift(), { timeoutMs: 5000, intervalMs: 1000, ...clock }), 'ready');
  assert.equal(clock.now(), 2000);
});

test('waitFor gives up with the described reason', async () => {
  const clock = fakeClock();
  await assert.rejects(
    waitFor(async () => false, { timeoutMs: 3000, intervalMs: 1000, describe: () => 'never ready', ...clock }),
    /never ready/,
  );
});

test('invoke starts the command and polls until it is done', async () => {
  const clock = fakeClock();
  const session = fakeSession({
    commands: { whisper_download_model: [{ state: 'pending' }, { state: 'pending' }, { state: 'done', value: null }] },
  });
  const app = new TauriApp(session, { pollMs: 1000, ...clock });
  assert.equal(await app.invoke('whisper_download_model', { modelName: 'base' }, { timeoutMs: 10_000 }), null);
  assert.deepEqual(session.started, [{ command: 'whisper_download_model', payload: { modelName: 'base' } }]);
  assert.equal(clock.now(), 2000);
});

test('invoke reports a rejected command, a timeout and a reloaded page', async () => {
  const clock = fakeClock();
  const session = fakeSession({
    commands: {
      bad: [{ state: 'failed', error: 'Whisper engine not initialized' }],
      slow: [{ state: 'pending' }],
    },
  });
  const app = new TauriApp(session, { pollMs: 1000, ...clock });
  await assert.rejects(app.invoke('bad'), (error) => {
    assert.ok(error instanceof CommandFailed);
    assert.equal(error.reason, 'Whisper engine not initialized');
    return true;
  });
  await assert.rejects(app.invoke('slow', {}, { timeoutMs: 3000 }), /slow failed: no answer after 3000 ms/);

  const reloading = {
    async execute(script) {
      return script.includes('const call = store[id]') ? { state: 'lost' } : true;
    },
  };
  await assert.rejects(new TauriApp(reloading, clock).invoke('anything'), /the page was reloaded/);
});

test('waitUntilReady waits for the page and the Tauri bridge', async () => {
  const clock = fakeClock();
  const session = fakeSession({
    pages: [
      { ready: 'loading', tauri: false, url: 'about:blank', title: '' },
      { ready: 'complete', tauri: false, url: 'http://tauri.localhost/', title: 'meetily' },
      { ready: 'complete', tauri: true, url: 'http://tauri.localhost/', title: 'meetily' },
    ],
  });
  const page = await new TauriApp(session, { pollMs: 500, ...clock }).waitUntilReady(10_000);
  assert.equal(page.title, 'meetily');
  assert.equal(clock.now(), 1000);
});

test('waitUntilReady explains what it last saw when it gives up', async () => {
  const clock = fakeClock();
  const session = fakeSession({ pages: [{ ready: 'complete', tauri: false, url: 'chrome-error://x', title: '' }] });
  await assert.rejects(
    new TauriApp(session, { pollMs: 1000, ...clock }).waitUntilReady(2000),
    /not ready after 2000 ms: .*chrome-error/,
  );
});

test('navigate resolves the path against the current page', async () => {
  const clock = fakeClock();
  const session = fakeSession({ pages: [{ ready: 'complete', tauri: true, url: 'x', title: 't' }] });
  await new TauriApp(session, clock).navigate('/meeting-details?id=m-1');
  assert.deepEqual(session.navigated, ['http://tauri.localhost/meeting-details?id=m-1']);
});

test('navigate listens again for the events being recorded', async () => {
  const clock = fakeClock();
  const session = fakeSession({ pages: [{ ready: 'complete', tauri: true, url: 'x', title: 't' }] });
  const app = new TauriApp(session, clock);
  await app.navigate('/a');
  assert.deepEqual(session.recorded, [], 'nothing recorded, nothing to renew');
  await app.recordEvents(['import-warning', 'import-error']);
  await app.navigate('/b');
  assert.deepEqual(session.recorded, [
    ['import-warning', 'import-error'],
    ['import-warning', 'import-error'],
  ]);
});
