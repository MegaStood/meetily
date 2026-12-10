import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';

import {
  CdpConnection,
  CdpError,
  CdpSession,
  NoAnswer,
  PageSilent,
  debuggerVersion,
  functionCall,
  listTargets,
  pickPageTarget,
} from '../lib/cdp.mjs';
import { TauriApp, waitFor } from '../lib/tauri-app.mjs';

/** An in-memory WebSocket whose other end is the `answer` function. */
function fakeSocketClass(answer) {
  return class FakeSocket {
    static last = null;

    constructor(url) {
      this.url = url;
      this.listeners = {};
      this.sent = [];
      FakeSocket.last = this;
      setImmediate(() => this.emit(url.includes('refused') ? 'error' : 'open', { message: 'connection refused' }));
    }

    addEventListener(name, listener) {
      (this.listeners[name] ??= []).push(listener);
    }

    emit(name, event) {
      for (const listener of this.listeners[name] ?? []) listener(event);
    }

    send(text) {
      const message = JSON.parse(text);
      this.sent.push(message);
      const reply = answer(message, this);
      if (reply) setImmediate(() => this.emit('message', { data: JSON.stringify({ id: message.id, ...reply }) }));
    }

    close() {
      setImmediate(() => this.emit('close', {}));
    }
  };
}

test('pickPageTarget prefers the app page over other targets', () => {
  const targets = [
    { type: 'service_worker', url: 'x', webSocketDebuggerUrl: 'ws://sw' },
    { type: 'page', url: 'about:blank', webSocketDebuggerUrl: 'ws://blank' },
    { type: 'page', url: 'http://tauri.localhost/', webSocketDebuggerUrl: 'ws://app' },
  ];
  assert.equal(pickPageTarget(targets).webSocketDebuggerUrl, 'ws://app');
  assert.equal(pickPageTarget(targets.slice(0, 2)).webSocketDebuggerUrl, 'ws://blank');
  assert.equal(pickPageTarget([{ type: 'page', url: 'x' }]), null, 'a page without an address cannot be used');
  assert.equal(pickPageTarget([]), null);
});

test('functionCall builds a call with JSON arguments', () => {
  const source = functionCall('return arguments[0] + arguments[1].n;', [1, { n: 2 }]);
  // eslint-disable-next-line no-eval
  assert.equal((0, eval)(source), 3);
  // eslint-disable-next-line no-eval
  assert.equal((0, eval)(functionCall('return arguments.length;')), 0);
});

test('debuggerVersion and listTargets read the debugging port', async () => {
  const fetchImpl = async (url) => ({
    ok: true,
    status: 200,
    json: async () => (url.endsWith('/json/version') ? { Browser: 'Edg/131.0' } : [{ type: 'page' }]),
  });
  assert.deepEqual(await debuggerVersion(9333, fetchImpl), { Browser: 'Edg/131.0' });
  assert.deepEqual(await listTargets(9333, fetchImpl), [{ type: 'page' }]);
  assert.equal(await debuggerVersion(9333, async () => { throw new Error('refused'); }), null);
  await assert.rejects(listTargets(9333, async () => ({ ok: false, status: 500 })), CdpError);
});

test('a session runs scripts, reports script errors and takes screenshots', async () => {
  const Socket = fakeSocketClass((message) => {
    switch (message.method) {
      case 'Page.enable':
        return { result: {} };
      case 'Runtime.evaluate':
        if (message.params.expression.includes('boom')) {
          return { result: { exceptionDetails: { text: 'Uncaught', exception: { description: 'Error: boom' } } } };
        }
        if (message.params.expression.includes('nothing')) return { result: { result: { type: 'undefined' } } };
        return { result: { result: { type: 'number', value: 42 } } };
      case 'Page.captureScreenshot':
        return { result: { data: Buffer.from('png-bytes').toString('base64') } };
      default:
        return { error: { code: -32601, message: `'${message.method}' wasn't found` } };
    }
  });
  const session = await CdpSession.attach('ws://127.0.0.1:9333/devtools/page/1', { WebSocketImpl: Socket });

  assert.equal(await session.execute('return arguments[0] * 2;', [21]), 42);
  assert.equal(await session.execute('nothing'), null);
  await assert.rejects(session.execute('throw new Error("boom")'), /script failed: Error: boom/);
  assert.equal((await session.screenshot()).toString(), 'png-bytes');
  await assert.rejects(session.connection.send('No.such'), /No\.such: 'No\.such' wasn't found/);

  const evaluate = Socket.last.sent.find((message) => message.method === 'Runtime.evaluate');
  assert.equal(evaluate.params.returnByValue, true);
  assert.match(evaluate.params.expression, /\.apply\(null, \[21\]\)$/);
});

test('navigateTo waits for the load event and reports a failed navigation', async () => {
  const Socket = fakeSocketClass((message, socket) => {
    if (message.method === 'Page.navigate') {
      if (message.params.url.includes('bad')) return { result: { errorText: 'net::ERR_NAME_NOT_RESOLVED' } };
      setImmediate(() => socket.emit('message', { data: JSON.stringify({ method: 'Page.loadEventFired', params: { timestamp: 1 } }) }));
      return { result: { frameId: 'f' } };
    }
    return { result: {} };
  });
  const session = await CdpSession.attach('ws://app', { WebSocketImpl: Socket });
  await session.navigateTo('http://tauri.localhost/settings');
  await assert.rejects(session.navigateTo('http://bad.invalid/'), /ERR_NAME_NOT_RESOLVED/);
});

test('a connection reports refusal, time limits and a closed socket', async () => {
  const Silent = fakeSocketClass(() => null);
  await assert.rejects(CdpConnection.open('ws://refused', { WebSocketImpl: Silent }), /could not connect/);

  const connection = await CdpConnection.open('ws://app', { WebSocketImpl: Silent });
  await assert.rejects(connection.send('Runtime.evaluate', {}, { timeoutMs: 20 }), /no answer after 20 ms/);
  await assert.rejects(connection.waitForEvent('Page.loadEventFired', 20).promise, /no Page\.loadEventFired event after 20 ms/);
  const unwanted = connection.waitForEvent('Page.loadEventFired', 60_000);
  unwanted.cancel();
  assert.equal(connection.waiters.length, 0, 'a cancelled wait leaves nothing behind');

  const waiting = connection.send('Runtime.evaluate', {}, { timeoutMs: 5000 });
  connection.close();
  await assert.rejects(waiting, /the connection to the app closed/);
});

test('a page that does not answer a script in time is reported as silent', async () => {
  const Socket = fakeSocketClass((message) => (message.method === 'Page.enable' ? { result: {} } : null));
  const session = await CdpSession.attach('ws://app', { WebSocketImpl: Socket, scriptTimeoutMs: 30 });
  const silent = await session.execute('return 1;').catch((error) => error);
  assert.ok(silent instanceof PageSilent && silent instanceof CdpError);
  assert.equal(silent.message, "the app's page gave no answer for 0 s");
  assert.equal(new PageSilent(20_000).message, "the app's page gave no answer for 20 s");
  await assert.rejects(session.screenshot(), NoAnswer, 'the screenshot does not wait longer than a script');
  assert.equal(new CdpSession({}).scriptTimeoutMs, 20_000);
});

// The same client against a real browser. It needs a Chromium-based browser,
// named by SMOKE_BROWSER_BIN, and is skipped without one.
test('works against a real browser', { skip: !process.env.SMOKE_BROWSER_BIN }, async (t) => {
  const port = 9300 + Math.floor(Math.random() * 500);
  const profile = mkdtempSync(join(tmpdir(), 'smoke-cdp-'));
  const browser = spawn(
    process.env.SMOKE_BROWSER_BIN,
    ['--headless=new', '--no-sandbox', '--disable-gpu', `--remote-debugging-port=${port}`, '--remote-allow-origins=*', `--user-data-dir=${profile}`, 'about:blank'],
    { stdio: 'ignore' },
  );
  t.after(async () => {
    const gone = once(browser, 'exit');
    browser.kill();
    await gone;
    try {
      rmSync(profile, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
    } catch {
      // A browser helper may still hold a file; the folder is in the temp folder anyway.
    }
  });

  const version = await waitFor(() => debuggerVersion(port), { timeoutMs: 20_000, intervalMs: 200 });
  assert.match(version.Browser, /Chrome|Edg/);
  const target = await waitFor(async () => pickPageTarget(await listTargets(port)), { timeoutMs: 10_000, intervalMs: 200 });
  const session = await CdpSession.attach(target.webSocketDebuggerUrl);
  t.after(() => session.close());

  assert.equal(await session.execute('return arguments[0] + arguments[1];', [40, 2]), 42);
  assert.deepEqual(await session.execute('return { list: [1, "two"], nothing: null };'), { list: [1, 'two'], nothing: null });
  assert.equal(await session.execute('window.x = 1;'), null);
  await assert.rejects(session.execute('throw new Error("boom");'), /script failed: Error: boom/);

  const page = 'data:text/html,<title>smoke</title><button title="Save">Export</button>';
  await session.navigateTo(page);
  assert.equal(await session.currentUrl(), page);
  assert.equal(await session.execute('return document.title;'), 'smoke');
  assert.equal(await session.execute('return document.querySelector(arguments[0]).innerText;', ['button[title="Save"]']), 'Export');
  assert.deepEqual([...(await session.screenshot()).subarray(1, 4)], [0x50, 0x4e, 0x47], 'a PNG file');

  // The app helper on top of the session, with a stand-in for the Tauri bridge.
  await session.execute(`
    window.__TAURI_INTERNALS__ = {
      invoke: (command, payload) =>
        command === 'fail' ? Promise.reject('nope') : new Promise((done) => setTimeout(() => done({ command, payload }), 300)),
    };`);
  const app = new TauriApp(session, { pollMs: 100 });
  assert.equal((await app.waitUntilReady(5000)).title, 'smoke');
  assert.deepEqual(await app.invoke('check_first_launch', { a: 1 }), { command: 'check_first_launch', payload: { a: 1 } });
  await assert.rejects(app.invoke('fail'), /fail failed: nope/);
});
