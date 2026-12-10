// Helpers for the Windows side of the smoke test: reading the registry,
// finding the installed app and reading the task list. The parsers are pure;
// anything that runs a program takes the runner as a parameter so it can be
// replaced in tests.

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

/**
 * Command lines of the running WebView2 browser processes (not their helper
 * processes). They show which arguments the web view was really started with.
 */
export function parseWebviewCommandLines(output) {
  return String(output)
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter((line) => /msedgewebview2\.exe/i.test(line) && !/--type=/.test(line));
}

export function webviewCommandLines(runner = run) {
  const query = "Get-CimInstance Win32_Process -Filter \"name='msedgewebview2.exe'\" | ForEach-Object { $_.CommandLine }";
  return parseWebviewCommandLines(runner('powershell', ['-NoProfile', '-Command', query]).stdout);
}

/**
 * Ends every process of the app, and the web view processes it started, so
 * that the next start does not meet a leftover of the previous one.
 */
export function endAppProcesses(exeName, runner = run) {
  runner('taskkill', ['/IM', exeName, '/T', '/F']);
  const leftovers =
    "Get-CimInstance Win32_Process -Filter \"name='msedgewebview2.exe'\" | " +
    `Where-Object { $_.CommandLine -like '*--webview-exe-name=${exeName}*' } | ` +
    'ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }';
  runner('powershell', ['-NoProfile', '-Command', leftovers]);
}
