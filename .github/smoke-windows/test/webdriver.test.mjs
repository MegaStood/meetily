import assert from 'node:assert/strict';
import { test } from 'node:test';

import { WebDriverClient, WebDriverError, webview2Capabilities } from '../lib/webdriver.mjs';

/** A fetch stand-in that records requests and answers from a list. */
function fakeFetch(answers) {
  const calls = [];
  const fetchImpl = async (url, init) => {
    calls.push({ url, method: init.method, body: init.body ? JSON.parse(init.body) : undefined });
    const answer = answers.shift();
    if (!answer) throw new Error(`unexpected request ${init.method} ${url}`);
    return {
      ok: (answer.status ?? 200) < 400,
      status: answer.status ?? 200,
      text: async () => (typeof answer.body === 'string' ? answer.body : JSON.stringify(answer.body)),
    };
  };
  return { fetchImpl, calls };
}

test('webview2Capabilities asks the driver to start the app as a WebView2 host', () => {
  assert.deepEqual(webview2Capabilities('C:\\app\\meetily.exe'), {
    capabilities: {
      alwaysMatch: {
        browserName: 'webview2',
        'ms:edgeOptions': { binary: 'C:\\app\\meetily.exe', args: [], webviewOptions: {} },
      },
    },
  });
});

test('a session is created and its commands use the session path', async () => {
  const { fetchImpl, calls } = fakeFetch([
    { body: { value: { sessionId: 'abc', capabilities: { browserVersion: '131.0' } } } },
    { body: { value: null } },
    { body: { value: 42 } },
    { body: { value: Buffer.from('png-bytes').toString('base64') } },
    { body: { value: 'http://tauri.localhost/' } },
    { body: { value: null } },
    { body: { value: null } },
  ]);
  const client = new WebDriverClient('http://127.0.0.1:9515/', { fetchImpl });
  const session = await client.newSession(webview2Capabilities('app.exe'));
  assert.equal(session.id, 'abc');
  assert.equal(session.capabilities.browserVersion, '131.0');

  await session.setTimeouts({ script: 1000 });
  assert.equal(await session.execute('return arguments[0] * 2;', [21]), 42);
  assert.equal((await session.screenshot()).toString(), 'png-bytes');
  assert.equal(await session.currentUrl(), 'http://tauri.localhost/');
  await session.navigateTo('http://tauri.localhost/settings');
  await session.close();

  assert.deepEqual(
    calls.map((call) => `${call.method} ${call.url}`),
    [
      'POST http://127.0.0.1:9515/session',
      'POST http://127.0.0.1:9515/session/abc/timeouts',
      'POST http://127.0.0.1:9515/session/abc/execute/sync',
      'GET http://127.0.0.1:9515/session/abc/screenshot',
      'GET http://127.0.0.1:9515/session/abc/url',
      'POST http://127.0.0.1:9515/session/abc/url',
      'DELETE http://127.0.0.1:9515/session/abc',
    ],
  );
  assert.deepEqual(calls[2].body, { script: 'return arguments[0] * 2;', args: [21] });
  assert.deepEqual(calls[5].body, { url: 'http://tauri.localhost/settings' });
});

test('a driver error becomes a WebDriverError with its code', async () => {
  const { fetchImpl } = fakeFetch([
    { status: 500, body: { value: { error: 'session not created', message: 'no matching version' } } },
  ]);
  const client = new WebDriverClient('http://127.0.0.1:9515', { fetchImpl });
  await assert.rejects(client.newSession({}), (error) => {
    assert.ok(error instanceof WebDriverError);
    assert.equal(error.code, 'session not created');
    assert.equal(error.status, 500);
    assert.match(error.message, /no matching version/);
    return true;
  });
});

test('an answer that is not JSON is reported', async () => {
  const { fetchImpl } = fakeFetch([{ status: 502, body: '<html>bad gateway</html>' }]);
  const client = new WebDriverClient('http://127.0.0.1:9515', { fetchImpl });
  await assert.rejects(client.request('GET', '/status'), /answer is not JSON \(HTTP 502\)/);
});

test('isReady is false until the driver answers ready', async () => {
  const down = new WebDriverClient('http://127.0.0.1:9515', {
    fetchImpl: async () => {
      throw new Error('connection refused');
    },
  });
  assert.equal(await down.isReady(), false);

  const { fetchImpl } = fakeFetch([{ body: { value: { ready: false } } }, { body: { value: { ready: true } } }]);
  const up = new WebDriverClient('http://127.0.0.1:9515', { fetchImpl });
  assert.equal(await up.isReady(), false);
  assert.equal(await up.isReady(), true);
});
