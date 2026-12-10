// Runs the snippets that the test injects into the app's page against a
// stand-in for that page, the same way the session runs them: as a function
// body whose `arguments` are the values passed along.

import assert from 'node:assert/strict';
import { afterEach, beforeEach, test } from 'node:test';

import { CommandFailed, TauriApp } from '../lib/tauri-app.mjs';

/** A session whose "page" is this process, with a fake Tauri bridge. */
function pageSession(commands) {
  const listeners = new Map();
  const callbacks = [];
  globalThis.window = {
    __TAURI_INTERNALS__: {
      transformCallback(callback) {
        callbacks.push(callback);
        return callbacks.length - 1;
      },
      invoke(command, payload) {
        if (command === 'plugin:event|listen') {
          listeners.set(payload.event, callbacks[payload.handler]);
          return Promise.resolve(1);
        }
        return commands[command](payload);
      },
    },
  };
  globalThis.document = { readyState: 'complete', title: 'meetily' };
  globalThis.location = { href: 'http://tauri.localhost/' };
  return {
    emit: (name, payload) => listeners.get(name)?.({ event: name, payload }),
    // eslint-disable-next-line no-new-func
    execute: async (script, args = []) => JSON.parse(JSON.stringify(new Function(script)(...args) ?? null)),
  };
}

const quick = { pollMs: 1, pause: () => new Promise((resolve) => setImmediate(resolve)) };

beforeEach(() => {
  delete globalThis.window;
});

afterEach(() => {
  delete globalThis.window;
  delete globalThis.document;
  delete globalThis.location;
});

test('the page state snippet reports the page and the bridge', async () => {
  const app = new TauriApp(pageSession({}), quick);
  assert.deepEqual(await app.waitUntilReady(1000), {
    ready: 'complete',
    tauri: true,
    url: 'http://tauri.localhost/',
    title: 'meetily',
  });
});

test('invoke returns what the command resolves with', async () => {
  const seen = [];
  const app = new TauriApp(
    pageSession({
      api_get_meetings: async (payload) => {
        seen.push(payload);
        return [{ id: 'm-1', title: 'Smoke test meeting' }];
      },
      cancel_import_command: async () => undefined,
    }),
    quick,
  );
  assert.deepEqual(await app.invoke('api_get_meetings', { authToken: null }), [{ id: 'm-1', title: 'Smoke test meeting' }]);
  assert.deepEqual(seen, [{ authToken: null }]);
  assert.equal(await app.invoke('cancel_import_command'), null, 'undefined comes back as null');
  assert.deepEqual(globalThis.window.__smokeCalls, {}, 'finished calls are cleaned up');
});

test('invoke turns a rejected command into CommandFailed', async () => {
  const app = new TauriApp(
    pageSession({
      whisper_download_model: () => Promise.reject('Whisper engine not initialized'),
      broken: () => {
        throw new Error('bridge is gone');
      },
    }),
    quick,
  );
  await assert.rejects(app.invoke('whisper_download_model', { modelName: 'base' }), (error) => {
    assert.ok(error instanceof CommandFailed);
    assert.equal(error.reason, 'Whisper engine not initialized');
    return true;
  });
  await assert.rejects(app.invoke('broken'), /bridge is gone/);
});

test('events are recorded and handed out once', async () => {
  const session = pageSession({});
  const app = new TauriApp(session, quick);
  await app.recordEvents(['import-progress', 'import-error']);
  session.emit('import-progress', { stage: 'vad', progress_percentage: 25 });
  session.emit('import-error', { error: 'Failed to load model' });
  session.emit('import-complete', { meeting_id: 'ignored, not recorded' });

  const events = await app.takeEvents();
  assert.deepEqual(
    events.map((event) => [event.name, event.payload]),
    [
      ['import-progress', { stage: 'vad', progress_percentage: 25 }],
      ['import-error', { error: 'Failed to load model' }],
    ],
  );
  assert.deepEqual(await app.takeEvents(), []);
});
