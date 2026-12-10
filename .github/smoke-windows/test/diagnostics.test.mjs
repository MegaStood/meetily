import assert from 'node:assert/strict';
import { test } from 'node:test';

import {
  COMPANIONS,
  asList,
  compareSamples,
  crashEventsScript,
  describeAppState,
  describeCrashEvents,
  describeEnd,
  describeProcess,
  describeSample,
  lastLines,
  parseJsonOutput,
  processSampleScript,
} from '../lib/diagnostics.mjs';

const proc = (overrides) => ({ pid: 100, name: 'meetily', responding: true, title: 'meetily', cpu: 4, memoryMb: 210, threads: 'UserRequest=30', ...overrides });

test('the PowerShell scripts name the processes, the pause and the log', () => {
  const sample = processSampleScript(['meetily', "o'dd"], 5);
  assert.match(sample, /Get-Process -Name 'meetily','o''dd' -ErrorAction SilentlyContinue/);
  assert.match(sample, /Start-Sleep -Seconds 5/);
  assert.match(sample, /seconds = 5 \}$/);
  assert.equal(sample.includes('"'), false, 'no double quotes: they do not survive the command line');

  const events = crashEventsScript(30);
  assert.match(events, /LogName = 'Application'/);
  assert.match(events, /AddMinutes\(-30\)/);
  assert.match(events, /'Application Error','Application Hang','Windows Error Reporting'/);
  assert.equal(events.includes('"'), false);
});

test('parseJsonOutput finds the object between other output lines', () => {
  assert.deepEqual(parseJsonOutput('WARNING: slow\r\n{"seconds":3}\r\n'), { seconds: 3 });
  assert.equal(parseJsonOutput(''), null);
  assert.equal(parseJsonOutput('Get-Process : not found {'), null);
  assert.equal(parseJsonOutput(undefined), null);
});

test('asList accepts every shape PowerShell writes a list in', () => {
  assert.deepEqual(asList([1, null, 2]), [1, 2]);
  assert.deepEqual(asList({ pid: 1 }), [{ pid: 1 }], 'one item without brackets');
  assert.deepEqual(asList({ value: [{ pid: 1 }], Count: 1 }), [{ pid: 1 }], 'a wrapped list');
  assert.deepEqual(asList(null), []);
  assert.deepEqual(asList(undefined), []);
});

test('compareSamples works out the processor time used between the two looks', () => {
  const rows = compareSamples({
    first: [proc({ cpu: 4 }), proc({ pid: 7, name: 'WerFault', cpu: 0.1 })],
    second: [proc({ cpu: 6.5 }), proc({ pid: 9, name: 'msedgewebview2', cpu: 1 })],
  });
  assert.equal(rows.find((row) => row.pid === 100).cpuUsed, 2.5);
  assert.equal(rows.find((row) => row.pid === 9).cpuUsed, null, 'new at the second look');
  assert.equal(rows.find((row) => row.pid === 7).gone, true);
  assert.deepEqual(compareSamples(null), []);
});

test('describeProcess tells a frozen process from a working one', () => {
  assert.equal(
    describeProcess({ ...proc({ responding: false, threads: 'Suspended=41' }), cpuUsed: 0, gone: false }, 3),
    'meetily.exe (process 100): its window does not respond, used 0.0 s of processor time in 3 s, 210 MB of memory, threads: Suspended=41, window title "meetily"',
  );
  assert.match(describeProcess({ ...proc({ title: '' }), cpuUsed: 11.96, gone: false }, 3), /: responds, used 12\.0 s of processor time in 3 s, 210 MB of memory, threads: UserRequest=30$/);
  assert.equal(describeProcess({ ...proc(), gone: true, cpuUsed: null }, 3), 'meetily.exe (process 100) ended while it was being looked at');
});

test('describeSample lists the app, the crash reporter and counts the web views', () => {
  const output = JSON.stringify({
    seconds: 3,
    first: [proc({ cpu: 4, responding: false }), proc({ pid: 7, name: 'WerFault', cpu: 0.1, title: '' }), proc({ pid: 9, name: 'msedgewebview2', cpu: 1, title: '' })],
    second: [proc({ cpu: 4, responding: false }), proc({ pid: 7, name: 'WerFault', cpu: 0.2, title: '' }), proc({ pid: 9, name: 'msedgewebview2', cpu: 1.5, title: '' })],
  });
  const lines = describeSample(output, 'meetily');
  assert.equal(lines.length, 3);
  assert.match(lines[0], /^meetily\.exe \(process 100\): its window does not respond, used 0\.0 s/);
  assert.match(lines[1], /^WerFault\.exe \(process 7\): responds, used 0\.1 s/);
  assert.equal(lines[2], '1 web view processes are running; together they used 0.5 s of processor time in 3 s');
});

test('describeSample says when the app is gone or Windows gave nothing', () => {
  const gone = describeSample(JSON.stringify({ seconds: 3, first: [], second: { value: [], Count: 0 } }), 'meetily');
  assert.deepEqual(gone, ['No meetily.exe process is running any more.']);
  assert.deepEqual(describeSample('Access is denied.', 'meetily'), ["Windows gave no list of the app's processes."]);
});

test('describeCrashEvents keeps the records that name the app, on one line', () => {
  const output = JSON.stringify({
    events: [
      { time: '09:43:01', source: 'Application Error', id: 1000, message: 'Faulting application name: meetily.exe, version: 0.5.0.0\r\nException code: 0xc0000409' },
      { time: '09:40:00', source: 'Application Error', id: 1000, message: 'Faulting application name: other.exe' },
      { time: '09:39:00', source: 'Windows Error Reporting', id: 1001, message: null },
    ],
  });
  assert.deepEqual(describeCrashEvents(output, 'meetily'), [
    'Windows recorded at 09:43:01 (Application Error, event 1000): Faulting application name: meetily.exe, version: 0.5.0.0 Exception code: 0xc0000409',
  ]);
  assert.match(describeCrashEvents(output, 'meetily', 20)[0], /: Faulting application…$/);
  assert.deepEqual(describeCrashEvents('', 'meetily'), []);
  assert.deepEqual(describeCrashEvents(JSON.stringify({ events: { time: 't', source: 's', id: 1, message: 'MEETILY.EXE hung' } }), 'meetily').length, 1);
});

test('lastLines keeps the end of the text and cuts long lines', () => {
  assert.deepEqual(lastLines('a\r\n\r\nb\nc\n', 2), ['b', 'c']);
  assert.deepEqual(lastLines('x'.repeat(10), 5, 4), ['xxxx…']);
  assert.deepEqual(lastLines(''), []);
});

test('describeEnd puts the way the app ended into words', () => {
  assert.match(describeEnd(null), /still running/);
  assert.equal(describeEnd({ code: 3221226505, signal: null }), 'The app process started by the test has ended with exit code 3221226505 (0xc0000409).');
  assert.equal(describeEnd({ code: null, signal: 'SIGKILL' }), 'The app process started by the test has ended on signal SIGKILL.');
  assert.match(describeEnd({ error: 'ENOENT' }), /could not be started: ENOENT/);
});

test('describeAppState gathers the process state, the crash records and the app output', () => {
  const scripts = [];
  const runner = (command, args) => {
    assert.equal(command, 'powershell');
    const script = args.at(-1);
    scripts.push(script);
    if (script.includes('Get-Process')) {
      return { status: 0, stdout: JSON.stringify({ seconds: 3, first: [proc({ cpu: 1 })], second: [proc({ cpu: 1 })] }), stderr: '' };
    }
    return { status: 0, stdout: JSON.stringify({ events: [{ time: '09:43:01', source: 'Application Hang', id: 1002, message: 'The program meetily.exe stopped interacting with Windows' }] }), stderr: '' };
  };
  const notes = describeAppState({ stopped: () => null }, 'meetily', {
    outputPath: 'C:\\out\\app-output.log',
    runner,
    exists: () => true,
    read: () => 'whisper_init: use gpu = 1\nggml_vulkan: Error: No `devices` found.\n',
  });
  assert.equal(scripts.length, 2);
  for (const name of ['meetily', ...COMPANIONS]) assert.ok(scripts[0].includes(`'${name}'`));
  assert.match(notes[0], /still running/);
  assert.match(notes[1], /^meetily\.exe \(process 100\): responds, used 0\.0 s/);
  assert.match(notes[2], /Application Hang, event 1002/);
  assert.equal(notes[3], "The last lines the app printed: `whisper_init: use gpu = 1` / `ggml_vulkan: Error: No 'devices' found.`");

  const quiet = describeAppState({ stopped: () => ({ code: 1, signal: null }) }, 'meetily', {
    outputPath: 'x',
    runner: () => ({ status: 1, stdout: '', stderr: 'no powershell' }),
    exists: () => true,
    read: () => '',
  });
  assert.deepEqual(quiet, [
    'The app process started by the test has ended with exit code 1 (0x1).',
    "Windows gave no list of the app's processes.",
    'The app printed nothing to its console output.',
  ]);
});
