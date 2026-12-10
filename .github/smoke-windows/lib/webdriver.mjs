// A small W3C WebDriver client (https://www.w3.org/TR/webdriver2/), enough to
// start a WebView2 app through Microsoft Edge WebDriver, run scripts in its
// page and take screenshots. It has no dependencies; `fetchImpl` can be
// replaced in tests.

export class WebDriverError extends Error {
  constructor(message, { code = 'unknown error', status = 0 } = {}) {
    super(message);
    this.name = 'WebDriverError';
    this.code = code;
    this.status = status;
  }
}

/**
 * Capabilities that make Microsoft Edge WebDriver start a WebView2 app and
 * attach to its web view, as documented by Microsoft for WebView2 testing.
 */
export function webview2Capabilities(appExe, args = []) {
  return {
    capabilities: {
      alwaysMatch: {
        browserName: 'webview2',
        'ms:edgeOptions': { binary: appExe, args, webviewOptions: {} },
      },
    },
  };
}

export class WebDriverClient {
  constructor(baseUrl, { fetchImpl = globalThis.fetch, requestTimeoutMs = 120_000 } = {}) {
    this.baseUrl = baseUrl.replace(/\/+$/, '');
    this.fetchImpl = fetchImpl;
    this.requestTimeoutMs = requestTimeoutMs;
  }

  /** Sends one command and returns the `value` of the answer. */
  async request(method, path, body) {
    const init = { method, signal: AbortSignal.timeout(this.requestTimeoutMs) };
    if (body !== undefined) {
      init.headers = { 'content-type': 'application/json; charset=utf-8' };
      init.body = JSON.stringify(body);
    }
    const response = await this.fetchImpl(`${this.baseUrl}${path}`, init);
    const text = await response.text();
    let payload;
    try {
      payload = JSON.parse(text);
    } catch {
      throw new WebDriverError(`${method} ${path}: answer is not JSON (HTTP ${response.status})`, {
        status: response.status,
      });
    }
    const value = payload?.value;
    if (!response.ok || (value && typeof value === 'object' && typeof value.error === 'string')) {
      throw new WebDriverError(`${method} ${path}: ${value?.message ?? `HTTP ${response.status}`}`, {
        code: value?.error,
        status: response.status,
      });
    }
    return value;
  }

  /** True once the driver accepts new sessions. */
  async isReady() {
    try {
      const status = await this.request('GET', '/status');
      return status?.ready === true;
    } catch {
      return false;
    }
  }

  async newSession(capabilities) {
    const value = await this.request('POST', '/session', capabilities);
    if (!value?.sessionId) {
      throw new WebDriverError('POST /session: the driver returned no session id');
    }
    return new WebDriverSession(this, value.sessionId, value.capabilities ?? {});
  }
}

export class WebDriverSession {
  constructor(client, id, capabilities) {
    this.client = client;
    this.id = id;
    this.capabilities = capabilities;
  }

  command(method, path, body) {
    return this.client.request(method, `/session/${this.id}${path}`, body);
  }

  /** Limits in milliseconds, for example `{ script: 30000, pageLoad: 120000 }`. */
  setTimeouts(timeouts) {
    return this.command('POST', '/timeouts', timeouts);
  }

  /** Runs `script` as a function body in the page; `arguments` holds `args`. */
  execute(script, args = []) {
    return this.command('POST', '/execute/sync', { script, args });
  }

  navigateTo(url) {
    return this.command('POST', '/url', { url });
  }

  currentUrl() {
    return this.command('GET', '/url');
  }

  title() {
    return this.command('GET', '/title');
  }

  /** The visible page as PNG bytes. */
  async screenshot() {
    return Buffer.from(await this.command('GET', '/screenshot'), 'base64');
  }

  close() {
    return this.command('DELETE', '');
  }
}
