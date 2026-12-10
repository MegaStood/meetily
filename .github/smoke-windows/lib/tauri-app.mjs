// Talks to a running Tauri app through a session on its page (see cdp.mjs):
// waits for the page, calls the app's commands and records the events it
// emits.
//
// Commands are started in the page and their result is polled, so a long
// command (a model download, for instance) is not tied to one long request.

const START_COMMAND = `
  const [id, command, payload] = arguments;
  const store = (window.__smokeCalls = window.__smokeCalls || {});
  store[id] = { state: 'pending' };
  try {
    window.__TAURI_INTERNALS__.invoke(command, payload).then(
      (value) => { store[id] = { state: 'done', value: value === undefined ? null : value }; },
      (error) => { store[id] = { state: 'failed', error: String((error && error.message) || error) }; },
    );
  } catch (error) {
    store[id] = { state: 'failed', error: String((error && error.message) || error) };
  }
  return true;
`;

const READ_COMMAND = `
  const [id] = arguments;
  const store = window.__smokeCalls || {};
  const call = store[id];
  if (!call) return { state: 'lost' };
  if (call.state !== 'pending') delete store[id];
  return call;
`;

const PAGE_STATE = `
  return {
    ready: document.readyState,
    tauri: !!(window.__TAURI_INTERNALS__ && window.__TAURI_INTERNALS__.invoke),
    url: String(location.href),
    title: document.title,
  };
`;

const RECORD_EVENTS = `
  const [names] = arguments;
  const internals = window.__TAURI_INTERNALS__;
  window.__smokeEvents = window.__smokeEvents || [];
  for (const name of names) {
    const handler = internals.transformCallback((event) => {
      window.__smokeEvents.push({ name, payload: event && event.payload, at: Date.now() });
    });
    internals.invoke('plugin:event|listen', { event: name, target: { kind: 'Any' }, handler });
  }
  return true;
`;

const TAKE_EVENTS = `
  const events = window.__smokeEvents || [];
  window.__smokeEvents = [];
  return events;
`;

export class CommandFailed extends Error {
  constructor(command, reason) {
    super(`${command} failed: ${reason}`);
    this.name = 'CommandFailed';
    this.command = command;
    this.reason = reason;
  }
}

export const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

/**
 * Calls `probe` until it returns something truthy and returns that value.
 * Throws `Error(describe())` when `timeoutMs` passes first.
 */
export async function waitFor(probe, { timeoutMs, intervalMs = 1000, describe, now = Date.now, pause = sleep }) {
  const deadline = now() + timeoutMs;
  for (;;) {
    const value = await probe();
    if (value) return value;
    if (now() >= deadline) {
      throw new Error(typeof describe === 'function' ? describe() : `timed out after ${timeoutMs} ms`);
    }
    await pause(intervalMs);
  }
}

export class TauriApp {
  constructor(session, { pollMs = 1000, pause = sleep, now = Date.now } = {}) {
    this.session = session;
    this.pollMs = pollMs;
    this.pause = pause;
    this.now = now;
    this.nextCallId = 1;
  }

  pageState() {
    return this.session.execute(PAGE_STATE);
  }

  /** Waits until the page is loaded and the Tauri bridge is there. */
  async waitUntilReady(timeoutMs = 120_000) {
    let last = null;
    return waitFor(
      async () => {
        last = await this.pageState().catch((error) => ({ error: error.message }));
        return last.ready === 'complete' && last.tauri ? last : null;
      },
      {
        timeoutMs,
        intervalMs: this.pollMs,
        now: this.now,
        pause: this.pause,
        describe: () => `the app page was not ready after ${timeoutMs} ms: ${JSON.stringify(last)}`,
      },
    );
  }

  /** Calls a Tauri command and returns its result; throws `CommandFailed`. */
  async invoke(command, payload = {}, { timeoutMs = 60_000 } = {}) {
    const id = `call-${this.nextCallId++}`;
    await this.session.execute(START_COMMAND, [id, command, payload]);
    const deadline = this.now() + timeoutMs;
    for (;;) {
      const call = await this.session.execute(READ_COMMAND, [id]);
      if (call.state === 'done') return call.value;
      if (call.state === 'failed') throw new CommandFailed(command, call.error);
      if (call.state === 'lost') throw new CommandFailed(command, 'the page was reloaded while the command ran');
      if (this.now() >= deadline) throw new CommandFailed(command, `no answer after ${timeoutMs} ms`);
      await this.pause(this.pollMs);
    }
  }

  /** Runs a function body in the page and returns its result. */
  evaluate(script, args = []) {
    return this.session.execute(script, args);
  }

  /** Opens a path of the app (for example "/settings") and waits for the page. */
  async navigate(path, timeoutMs = 60_000) {
    const target = new URL(path, await this.session.currentUrl()).toString();
    await this.session.navigateTo(target);
    const page = await this.waitUntilReady(timeoutMs);
    // The new page has lost the recorder: listen again, or later events
    // (an import's warnings) would silently go unseen.
    if (this.recordedEvents) await this.recordEvents(this.recordedEvents);
    return page;
  }

  /**
   * Starts recording the named app events; read them with `takeEvents`.
   * Recording starts again by itself after `navigate`.
   */
  recordEvents(names) {
    this.recordedEvents = names;
    return this.session.execute(RECORD_EVENTS, [names]);
  }

  /** Events recorded since the last call, oldest first. */
  takeEvents() {
    return this.session.execute(TAKE_EVENTS);
  }
}
