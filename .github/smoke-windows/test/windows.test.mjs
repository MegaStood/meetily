import assert from 'node:assert/strict';
import { test } from 'node:test';

import {
  chooseEdgeDriver,
  edgeDriverDownloadUrl,
  findInstalledExe,
  installDirCandidates,
  majorOf,
  parseCsvLine,
  parseRegValue,
  parseVersion,
  parseWindowTitle,
  webview2Version,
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
  assert.equal(parseRegValue('    pv    REG_SZ    131.0.2903.86\r\n', 'pv'), '131.0.2903.86');
});

test('parseVersion and majorOf', () => {
  assert.equal(parseVersion('Microsoft Edge WebDriver 131.0.2903.70 (abcdef)'), '131.0.2903.70');
  assert.equal(parseVersion('no version here'), null);
  assert.equal(majorOf('131.0.2903.70'), 131);
  assert.ok(Number.isNaN(majorOf(null)));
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

test('webview2Version reads the first key that has a real version', () => {
  const answers = [
    { status: 0, stdout: '    pv    REG_SZ    0.0.0.0\r\n' },
    { status: 1, stdout: '' },
    { status: 0, stdout: '    pv    REG_SZ    131.0.2903.86\r\n' },
  ];
  assert.equal(webview2Version(() => answers.shift()), '131.0.2903.86');
  assert.equal(webview2Version(() => ({ status: 1, stdout: '' })), null);
});

test('chooseEdgeDriver uses a fitting local driver and downloads otherwise', () => {
  assert.equal(chooseEdgeDriver({ runtimeVersion: null, localDriverVersion: '131.0.1.1' }).action, 'fail');
  assert.equal(
    chooseEdgeDriver({ runtimeVersion: '131.0.2903.86', localDriverVersion: '131.0.2903.70' }).action,
    'use-local',
  );
  const older = chooseEdgeDriver({ runtimeVersion: '132.0.2957.115', localDriverVersion: '131.0.2903.70' });
  assert.equal(older.action, 'download');
  assert.equal(older.url, edgeDriverDownloadUrl('132.0.2957.115'));
  assert.match(older.url, /^https:\/\/msedgedriver\.microsoft\.com\/132\.0\.2957\.115\/edgedriver_win64\.zip$/);
  assert.equal(chooseEdgeDriver({ runtimeVersion: '132.0.2957.115', localDriverVersion: null }).action, 'download');
});
