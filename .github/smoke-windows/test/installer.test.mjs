import assert from 'node:assert/strict';
import { EventEmitter } from 'node:events';
import { test } from 'node:test';

import { checkMsi, findInstallers, installWithSetup, launchCheck } from '../lib/installer.mjs';
import { Report } from '../lib/report.mjs';

const env = { LOCALAPPDATA: 'C:\\Users\\me\\AppData\\Local', ProgramFiles: 'C:\\Program Files' };
const perUser = 'C:\\Users\\me\\AppData\\Local\\meetily';
const perMachineExe = 'C:\\Program Files\\meetily\\meetily.exe';

/** A runner that records commands; `handlers` maps a program to its answer. */
function fakeRunner(handlers = {}) {
  const calls = [];
  const runner = (command, args = []) => {
    calls.push([command, ...args]);
    const answer = handlers[command]?.(args) ?? { status: 1, stdout: '', stderr: '' };
    return { stdout: '', stderr: '', ...answer };
  };
  return { runner, calls };
}

const statuses = (report) => Object.fromEntries(report.checks.map((check) => [check.name, check.status]));

test('findInstallers picks the setup .exe and the .msi', () => {
  const files = ['D:\\b\\msi\\meetily_0.5.0_x64_en-US.msi', 'D:\\b\\nsis\\meetily_0.5.0_x64-setup.exe', 'D:\\b\\readme.txt'];
  assert.deepEqual(findInstallers(files), { nsis: files[1], msi: files[0] });
  assert.deepEqual(findInstallers([]), { nsis: null, msi: null });
});

test('checkMsi installs, finds the app and removes it again', () => {
  const disk = new Set();
  const { runner, calls } = fakeRunner({
    msiexec: (args) => {
      if (args[0] === '/i') disk.add(perMachineExe);
      if (args[0] === '/x') disk.delete(perMachineExe);
      return { status: 0 };
    },
  });
  const report = new Report('t');
  checkMsi('D:\\b\\app.msi', report, { productName: 'meetily', logPath: 'D:\\out\\msi.log', runner, env, exists: (path) => disk.has(path) });
  assert.deepEqual(statuses(report), {
    'The .msi installs without questions': 'pass',
    'The .msi uninstalls again': 'pass',
  });
  assert.deepEqual(calls[0], ['msiexec', '/i', 'D:\\b\\app.msi', '/qn', '/norestart', '/l*v', 'D:\\out\\msi.log']);
});

test('checkMsi fails when msiexec reports an error', () => {
  const { runner } = fakeRunner({ msiexec: () => ({ status: 1603 }) });
  const report = new Report('t');
  checkMsi('app.msi', report, { productName: 'meetily', logPath: 'l', runner, env, exists: () => false });
  assert.deepEqual(statuses(report), { 'The .msi installs without questions': 'fail' });
  assert.match(report.checks[0].detail, /exit code 1603/);
});

test('installWithSetup runs the setup silently and checks the helper programs', () => {
  const disk = new Set();
  const { runner, calls } = fakeRunner({
    'D:\\b\\setup.exe': () => {
      for (const name of ['meetily.exe', 'llama-helper.exe', 'ffmpeg.exe']) disk.add(`${perUser}\\${name}`);
      return { status: 0 };
    },
  });
  const report = new Report('t');
  const exe = installWithSetup('D:\\b\\setup.exe', report, { productName: 'meetily', runner, env, exists: (path) => disk.has(path) });
  assert.equal(exe, `${perUser}\\meetily.exe`);
  assert.ok(report.ok);
  assert.deepEqual(calls[0], ['D:\\b\\setup.exe', '/S']);
});

test('installWithSetup names a missing helper program', () => {
  const disk = new Set([`${perUser}\\meetily.exe`, `${perUser}\\ffmpeg.exe`]);
  const { runner } = fakeRunner({ 'setup.exe': () => ({ status: 0 }) });
  const report = new Report('t');
  installWithSetup('setup.exe', report, { productName: 'meetily', runner, env, exists: (path) => disk.has(path) });
  assert.equal(report.ok, false);
  assert.match(report.checks[1].detail, /missing: llama-helper\.exe/);
});

test('installWithSetup returns null when the app is nowhere to be found', () => {
  const { runner } = fakeRunner({ 'setup.exe': () => ({ status: 2 }) });
  const report = new Report('t');
  assert.equal(installWithSetup('setup.exe', report, { productName: 'meetily', runner, env, exists: () => false }), null);
  assert.equal(report.checks.length, 1);
  assert.equal(report.ok, false);
});

function fakeChild(pid = 4242) {
  const child = new EventEmitter();
  child.pid = pid;
  return child;
}

test('launchCheck passes when the app keeps running and closes it afterwards', async () => {
  const child = fakeChild();
  const { runner, calls } = fakeRunner({
    tasklist: () => ({ status: 0, stdout: '"meetily.exe","4242","Console","1","9 K","Running","u","0:00:01","meetily"\r\n' }),
    taskkill: () => ({ status: 0 }),
  });
  const report = new Report('t');
  await launchCheck('C:\\app\\meetily.exe', report, { settleMs: 6000, runner, spawnImpl: () => child, pause: async () => {} });
  assert.deepEqual(statuses(report), { 'The app starts and keeps running': 'pass', 'The app opens a window': 'pass' });
  assert.deepEqual(calls.filter((call) => call[0] === 'taskkill'), [
    ['taskkill', '/PID', '4242', '/T', '/F'],
    ['taskkill', '/IM', 'meetily.exe', '/T', '/F'],
  ]);
  assert.equal(calls.filter((call) => call[0] === 'tasklist').length, 1, 'the title is looked up until it is found');
  assert.match(calls.at(-1).at(-1), /--webview-exe-name=meetily\.exe/, 'leftover web view processes are ended too');
});

test('launchCheck fails when the app exits right away', async () => {
  const child = fakeChild();
  const { runner } = fakeRunner();
  const report = new Report('t');
  const pause = async () => { child.emit('exit', 3221225781, null); };
  await launchCheck('C:\\app\\meetily.exe', report, { settleMs: 6000, runner, spawnImpl: () => child, pause });
  assert.equal(report.ok, false);
  assert.match(report.checks[0].detail, /3221225781/);
  assert.equal(report.checks[1].status, 'info');
});
