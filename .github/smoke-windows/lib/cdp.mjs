// A small client for the Chrome DevTools Protocol, which the app's web view
// (WebView2) speaks when it is started with a remote debugging port. It is
// enough to run scripts in the app's page, take screenshots and open pages.
// No dependencies: it uses the WebSocket and fetch that come with Node 22.

export class CdpError extends Error {
  constructor(message) {
    super(message);
    this.name = 'CdpError';
  }
}

/** The connection is open, but a command got no answer in time. */
export class NoAnswer extends CdpError {
  constructor(method, timeoutMs) {
    super(`${method}: no answer after ${timeoutMs} ms`);
    this.name = 'NoAnswer';
    this.method = method;
    this.timeoutMs = timeoutMs;
  }
}

/**
 * The app's page did not run a script in time. The page normally answers at
 * once, so this means the app has frozen or is ending.
 */
export class PageSilent extends CdpError {
  constructor(timeoutMs) {
    super(`the app's page gave no answer for ${Math.round(timeoutMs / 1000)} s`);
    this.name = 'PageSilent';
    this.timeoutMs = timeoutMs;
  }
}

/** The web view's answer to `/json/version`, or null while it is not up. */
export async function debuggerVersion(port, fetchImpl = globalThis.fetch) {
  try {
    const response = await fetchImpl(`http://127.0.0.1:${port}/json/version`, { signal: AbortSignal.timeout(3000) });
    return response.ok ? await response.json() : null;
  } catch {
    return null;
  }
}

/** The pages (and other targets) the web view offers for debugging. */
export async function listTargets(port, fetchImpl = globalThis.fetch) {
  const response = await fetchImpl(`http://127.0.0.1:${port}/json/list`, { signal: AbortSignal.timeout(5000) });
  if (!response.ok) throw new CdpError(`/json/list answered HTTP ${response.status}`);
  return response.json();
}

/** The app's own page among the targets, or null when there is none yet. */
export function pickPageTarget(targets) {
  const pages = targets.filter((target) => target.type === 'page' && target.webSocketDebuggerUrl);
  return pages.find((target) => /^https?:\/\/tauri\.localhost/.test(target.url ?? '')) ?? pages[0] ?? null;
}

/** One WebSocket connection to a target: commands, answers and events. */
export class CdpConnection {
  static open(url, { WebSocketImpl = globalThis.WebSocket, timeoutMs = 15_000 } = {}) {
    return new Promise((resolve, reject) => {
      const socket = new WebSocketImpl(url);
      const timer = setTimeout(() => {
        reject(new CdpError(`no connection to ${url} after ${timeoutMs} ms`));
        socket.close();
      }, timeoutMs);
      socket.addEventListener('open', () => {
        clearTimeout(timer);
        resolve(new CdpConnection(socket));
      });
      socket.addEventListener('error', (event) => {
        clearTimeout(timer);
        reject(new CdpError(`could not connect to ${url}: ${event?.message ?? 'socket error'}`));
      });
    });
  }

  constructor(socket) {
    this.socket = socket;
    this.nextId = 1;
    this.pending = new Map();
    this.waiters = [];
    socket.addEventListener('message', (event) => this.receive(event.data));
    socket.addEventListener('close', () => this.abandon(new CdpError('the connection to the app closed')));
  }

  receive(data) {
    const message = JSON.parse(typeof data === 'string' ? data : Buffer.from(data).toString('utf8'));
    if (message.id !== undefined) {
      const call = this.pending.get(message.id);
      if (!call) return;
      this.pending.delete(message.id);
      clearTimeout(call.timer);
      if (message.error) call.reject(new CdpError(`${call.method}: ${message.error.message}`));
      else call.resolve(message.result ?? {});
      return;
    }
    this.waiters = this.waiters.filter((waiter) => {
      if (waiter.method !== message.method) return true;
      clearTimeout(waiter.timer);
      waiter.resolve(message.params ?? {});
      return false;
    });
  }

  abandon(error) {
    for (const call of this.pending.values()) {
      clearTimeout(call.timer);
      call.reject(error);
    }
    this.pending.clear();
    for (const waiter of this.waiters) {
      clearTimeout(waiter.timer);
      waiter.reject(error);
    }
    this.waiters = [];
  }

  /** Sends a command and resolves with its result. */
  send(method, params = {}, { timeoutMs = 60_000 } = {}) {
    return new Promise((resolve, reject) => {
      const id = this.nextId++;
      const timer = setTimeout(() => {
        this.pending.delete(id);
        reject(new NoAnswer(method, timeoutMs));
      }, timeoutMs);
      this.pending.set(id, { method, resolve, reject, timer });
      this.socket.send(JSON.stringify({ id, method, params }));
    });
  }

  /**
   * Waits for the next `method` event. Returns `{ promise, cancel }`; call
   * `cancel` when the event is no longer of interest.
   */
  waitForEvent(method, timeoutMs) {
    const waiter = { method };
    const promise = new Promise((resolve, reject) => {
      waiter.resolve = resolve;
      waiter.reject = reject;
    });
    const forget = () => {
      clearTimeout(waiter.timer);
      this.waiters = this.waiters.filter((other) => other !== waiter);
    };
    waiter.timer = setTimeout(() => {
      forget();
      waiter.reject(new CdpError(`no ${method} event after ${timeoutMs} ms`));
    }, timeoutMs);
    this.waiters.push(waiter);
    return { promise, cancel: forget };
  }

  close() {
    this.socket.close();
  }
}

/** The source of a call that runs `script` as a function body with `args`. */
export function functionCall(script, args = []) {
  return `(function () {\n${script}\n}).apply(null, ${JSON.stringify(args)})`;
}

/**
 * The page of the app, with the few operations the test needs. `TauriApp`
 * works on top of this.
 */
export class CdpSession {
  /** `scriptTimeoutMs`: how long a script in the page may take to answer. */
  constructor(connection, { scriptTimeoutMs = 20_000 } = {}) {
    this.connection = connection;
    this.scriptTimeoutMs = scriptTimeoutMs;
  }

  /** Connects to the debugging address of a page target. */
  static async attach(webSocketUrl, options = {}) {
    const session = new CdpSession(await CdpConnection.open(webSocketUrl, options), options);
    await session.connection.send('Page.enable');
    return session;
  }

  /**
   * Runs `script` as a function body in the page; `arguments` holds `args`.
   * Throws `PageSilent` when the page does not answer in time.
   */
  async execute(script, args = []) {
    const answer = await this.connection
      .send('Runtime.evaluate', { expression: functionCall(script, args), returnByValue: true }, { timeoutMs: this.scriptTimeoutMs })
      .catch((error) => {
        throw error instanceof NoAnswer ? new PageSilent(this.scriptTimeoutMs) : error;
      });
    if (answer.exceptionDetails) {
      const details = answer.exceptionDetails;
      throw new CdpError(`script failed: ${details.exception?.description ?? details.text}`);
    }
    return answer.result?.value ?? null;
  }

  currentUrl() {
    return this.execute('return String(location.href);');
  }

  /** Opens `url` and waits until the new page has loaded. */
  async navigateTo(url, timeoutMs = 60_000) {
    const loaded = this.connection.waitForEvent('Page.loadEventFired', timeoutMs);
    try {
      const answer = await this.connection.send('Page.navigate', { url });
      if (answer.errorText) throw new CdpError(`could not open ${url}: ${answer.errorText}`);
      await loaded.promise;
    } finally {
      loaded.cancel();
    }
  }

  /** The visible page as PNG bytes. */
  async screenshot() {
    const answer = await this.connection.send('Page.captureScreenshot', { format: 'png' }, { timeoutMs: this.scriptTimeoutMs });
    return Buffer.from(answer.data, 'base64');
  }

  close() {
    this.connection.close();
  }
}
