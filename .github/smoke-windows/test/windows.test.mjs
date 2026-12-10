import assert from 'node:assert/strict';
import { test } from 'node:test';

import {
  endAppProcesses,
  findInstalledExe,
  installDirCandidates,
  parseCsvLine,
  parseRegValue,
  parseWebviewCommandLines,
  parseWindowTitle,
  webviewCommandLines,
} from '../lib/windows.mjs';

const REG_OUTPUT = [
  '',
  'HKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\meetily',
  '    DisplayName    REG_SZ    meetily',
  '    InstallLocation    REG_SZ    "C:\\Users\\runneradmin\\AppData\\Local\\meetily"',
  '',
].join('\r\n');

test('parseRegValue reads a value and strips quotes', () => {
  assert.equal(parseRegValue(REG_OUTPUT, 'InstallLocation'), 'C:\\Users\\runneradmin\\AppData\\Local\\meetily');
  assert.equal(parseRegValue(REG_OUTPUT, 'displayname'), 'meetily');
  assert.equal(parseRegValue(REG_OUTPUT, 'Missing'), null);
});

test('parseCsvLine handles quotes and commas inside fields', () => {
  assert.deepEqual(parseCsvLine('"meetily.exe","4242","Console","1","123,456 K"'), [
    'meetily.exe',
    '4242',
    'Console',
    '1',
    '123,456 K',
  ]);
  assert.deepEqual(parseCsvLine('"say ""hi""",plain'), ['say "hi"', 'plain']);
});

test('parseWindowTitle finds the title of the given process', () => {
  const listing = [
    '"other.exe","1","Services","0","1 K","Unknown","N/A","0:00:00","N/A"',
    '"meetily.exe","4242","Console","1","123,456 K","Running","box\\runner","0:00:02","meetily"',
  ].join('\r\n');
  assert.equal(parseWindowTitle(listing, 4242), 'meetily');
  assert.equal(parseWindowTitle(listing, 1), null, 'N/A means no window');
  assert.equal(parseWindowTitle('INFO: No tasks are running which match the specified criteria.', 4242), null);
});

test('installDirCandidates puts the registry answer first and drops repeats', () => {
  const env = { LOCALAPPDATA: 'C:\\Users\\me\\AppData\\Local', ProgramFiles: 'C:\\Program Files' };
  assert.deepEqual(installDirCandidates('meetily', env, [null, 'D:\\Apps\\meetily', 'C:\\Program Files\\meetily']), [
    'D:\\Apps\\meetily',
    'C:\\Program Files\\meetily',
    'C:\\Users\\me\\AppData\\Local\\meetily',
    'C:\\Users\\me\\AppData\\Local\\Programs\\meetily',
  ]);
});

test('findInstalledExe uses the uninstall entry, then the usual folders', () => {
  const env = { LOCALAPPDATA: 'C:\\Users\\me\\AppData\\Local', ProgramFiles: 'C:\\Program Files' };
  const registry = (args) => (args[1].startsWith('HKCU') ? { status: 0, stdout: REG_OUTPUT } : { status: 1, stdout: '' });
  const runner = (_command, args) => registry(args);
  const wanted = 'C:\\Users\\runneradmin\\AppData\\Local\\meetily\\meetily.exe';
  assert.equal(findInstalledExe('meetily', { env, runner, exists: (path) => path === wanted }), wanted);

  const noRegistry = () => ({ status: 1, stdout: '' });
  const perMachine = 'C:\\Program Files\\meetily\\meetily.exe';
  assert.equal(findInstalledExe('meetily', { env, runner: noRegistry, exists: (path) => path === perMachine }), perMachine);
  assert.equal(findInstalledExe('meetily', { env, runner: noRegistry, exists: () => false }), null);
});

test('parseWebviewCommandLines keeps the browser process and drops its helpers', () => {
  const output = [
    '"C:\\Program Files (x86)\\Microsoft\\EdgeWebView\\Application\\131.0\\msedgewebview2.exe" --embedded-browser-webview=1 --remote-debugging-port=9333',
    '"C:\\...\\msedgewebview2.exe" --type=renderer --lang=en-US',
    '"C:\\...\\msedgewebview2.exe" --type=gpu-process',
    '',
  ].join('\r\n');
  const lines = parseWebviewCommandLines(output);
  assert.equal(lines.length, 1);
  assert.match(lines[0], /--remote-debugging-port=9333/);
  assert.deepEqual(parseWebviewCommandLines(''), []);
});

test('webviewCommandLines asks Windows for the web view processes', () => {
  const calls = [];
  const runner = (command, args) => {
    calls.push([command, ...args]);
    return { status: 0, stdout: 'x\\msedgewebview2.exe --embedded-browser-webview=1\r\n' };
  };
  assert.deepEqual(webviewCommandLines(runner), ['x\\msedgewebview2.exe --embedded-browser-webview=1']);
  assert.equal(calls[0][0], 'powershell');
  assert.match(calls[0].at(-1), /Win32_Process/);
});

test('endAppProcesses ends the app and the web view processes it started', () => {
  const calls = [];
  endAppProcesses('meetily.exe', (command, args) => { calls.push([command, ...args]); return { status: 0, stdout: '' }; });
  assert.deepEqual(calls[0], ['taskkill', '/IM', 'meetily.exe', '/T', '/F']);
  assert.equal(calls[1][0], 'powershell');
  assert.match(calls[1].at(-1), /msedgewebview2\.exe.*--webview-exe-name=meetily\.exe.*Stop-Process/);
});
