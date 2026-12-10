// Helpers for the Windows side of the smoke test: reading the registry,
// finding the installed app and matching Microsoft Edge WebDriver to the
// WebView2 runtime. The parsers are pure; anything that runs a program takes
// the runner as a parameter so it can be replaced in tests.

import { spawnSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import { win32 as winPath } from 'node:path';

/** Runs a program and returns `{ status, stdout, stderr }` (never throws). */
export function run(command, args = [], options = {}) {
  const result = spawnSync(command, args, { encoding: 'utf8', windowsHide: true, ...options });
  return {
    status: result.status ?? -1,
    stdout: result.stdout ?? '',
    stderr: result.stderr ?? (result.error ? String(result.error.message) : ''),
  };
}

/** The value of `name` in the output of `reg query <key> /v <name>`, or null. */
export function parseRegValue(output, name) {
  const wanted = name.toLowerCase();
  for (const line of String(output).split(/\r?\n/)) {
    const match = line.match(/^\s+(\S.*?)\s+REG_(?:EXPAND_)?SZ\s+(.*)$/);
    if (match && match[1].toLowerCase() === wanted) {
      return match[2].trim().replace(/^"(.*)"$/, '$1');
    }
  }
  return null;
}

export function readRegValue(key, name, runner = run) {
  const result = runner('reg', ['query', key, '/v', name]);
  return result.status === 0 ? parseRegValue(result.stdout, name) : null;
}

/** First "a.b.c.d" version number in a text, or null. */
export function parseVersion(text) {
  const match = String(text).match(/\b(\d+\.\d+\.\d+\.\d+)\b/);
  return match ? match[1] : null;
}

export function majorOf(version) {
  return version ? Number.parseInt(version.split('.')[0], 10) : Number.NaN;
}

/** Fields of one line of `tasklist /FO CSV` output. */
export function parseCsvLine(line) {
  const fields = [];
  const pattern = /"((?:[^"]|"")*)"|([^,]+)/g;
  let match;
  while ((match = pattern.exec(line)) !== null) {
    fields.push(match[1] !== undefined ? match[1].replace(/""/g, '"') : match[2]);
  }
  return fields;
}

/**
 * The window title that `tasklist /V /FO CSV /NH` reports for a process, or
 * null when the process is gone or has no visible window ("N/A").
 */
export function parseWindowTitle(tasklistOutput, pid) {
  for (const line of String(tasklistOutput).split(/\r?\n/)) {
    const fields = parseCsvLine(line);
    if (fields.length >= 9 && fields[1] === String(pid)) {
      const title = fields[fields.length - 1];
      return title && title !== 'N/A' ? title : null;
    }
  }
  return null;
}

const UNINSTALL_KEYS = [
  'HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall',
  'HKLM\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall',
];

/**
 * Folders where the installer may have put the app, most likely first:
 * what the uninstall entry says, then the usual per-user and per-machine places.
 */
export function installDirCandidates(productName, env, registryLocations = []) {
  const usual = [
    env.LOCALAPPDATA && winPath.join(env.LOCALAPPDATA, productName),
    env.LOCALAPPDATA && winPath.join(env.LOCALAPPDATA, 'Programs', productName),
    env.ProgramFiles && winPath.join(env.ProgramFiles, productName),
  ];
  return [...new Set([...registryLocations, ...usual].filter(Boolean))];
}

/** Full path of the installed `<productName>.exe`, or null when it is not found. */
export function findInstalledExe(productName, { env = process.env, runner = run, exists = existsSync } = {}) {
  const fromRegistry = UNINSTALL_KEYS.map((key) =>
    readRegValue(`${key}\\${productName}`, 'InstallLocation', runner),
  );
  for (const folder of installDirCandidates(productName, env, fromRegistry)) {
    const exe = winPath.join(folder, `${productName}.exe`);
    if (exists(exe)) return exe;
  }
  return null;
}

const WEBVIEW2_CLIENT = '{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}';
const WEBVIEW2_KEYS = [
  `HKLM\\SOFTWARE\\WOW6432Node\\Microsoft\\EdgeUpdate\\Clients\\${WEBVIEW2_CLIENT}`,
  `HKLM\\SOFTWARE\\Microsoft\\EdgeUpdate\\Clients\\${WEBVIEW2_CLIENT}`,
  `HKCU\\Software\\Microsoft\\EdgeUpdate\\Clients\\${WEBVIEW2_CLIENT}`,
];

/** Version of the installed WebView2 runtime, or null when there is none. */
export function webview2Version(runner = run) {
  for (const key of WEBVIEW2_KEYS) {
    const version = parseVersion(readRegValue(key, 'pv', runner) ?? '');
    if (version && version !== '0.0.0.0') return version;
  }
  return null;
}

/** Where Microsoft publishes the driver for one exact Edge version. */
export function edgeDriverDownloadUrl(version) {
  return `https://msedgedriver.microsoft.com/${version}/edgedriver_win64.zip`;
}

/**
 * Decides which driver to use: the one already on the machine when it is for
 * the same major version as the WebView2 runtime, otherwise a download of
 * the exact version.
 */
export function chooseEdgeDriver({ runtimeVersion, localDriverVersion }) {
  if (!runtimeVersion) {
    return { action: 'fail', reason: 'the WebView2 runtime is not installed' };
  }
  if (localDriverVersion && majorOf(localDriverVersion) === majorOf(runtimeVersion)) {
    return { action: 'use-local', reason: `driver ${localDriverVersion} fits WebView2 ${runtimeVersion}` };
  }
  return {
    action: 'download',
    url: edgeDriverDownloadUrl(runtimeVersion),
    reason: localDriverVersion
      ? `driver ${localDriverVersion} does not fit WebView2 ${runtimeVersion}`
      : 'no driver on this machine',
  };
}
