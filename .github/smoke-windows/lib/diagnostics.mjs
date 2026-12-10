// What the app is doing, read from Windows instead of from the app's page.
// Used when a check fails: a page that has stopped answering cannot say why.
// The parsers and the wording are pure; anything that runs a program or reads
// a file takes that as a parameter so tests can replace it.

import { existsSync, readFileSync } from 'node:fs';

import { run } from './windows.mjs';

/** Windows processes worth looking at next to the app itself. */
export const COMPANIONS = ['WerFault', 'msedgewebview2'];

const CRASH_SOURCES = ['Application Error', 'Application Hang', 'Windows Error Reporting'];

const quoted = (values) => values.map((value) => `'${String(value).replace(/'/g, "''")}'`).join(',');

/**
 * PowerShell that looks at the named processes twice, `sampleSecs` apart,
 * and prints both looks as one JSON object. Two looks show whether a process
 * is working (processor time grows) or standing still.
 */
export function processSampleScript(names, sampleSecs = 3) {
  const look =
    `@(Get-Process -Name ${quoted(names)} -ErrorAction SilentlyContinue | ForEach-Object { ` +
    '[pscustomobject]@{ pid = $_.Id; name = $_.ProcessName; responding = $_.Responding; title = $_.MainWindowTitle; ' +
    'cpu = $_.TotalProcessorTime.TotalSeconds; memoryMb = [math]::Round($_.WorkingSet64 / 1MB); ' +
    "threads = (@($_.Threads | ForEach-Object { if ($_.ThreadState -eq 'Wait') { [string]$_.WaitReason } else { [string]$_.ThreadState } } | " +
    'Group-Object | ForEach-Object { $_.Name + \'=\' + $_.Count }) -join \' \') } })';
  return (
    `$first = ${look}; Start-Sleep -Seconds ${sampleSecs}; $second = ${look}; ` +
    `ConvertTo-Json -Compress -Depth 4 @{ first = $first; second = $second; seconds = ${sampleSecs} }`
  );
}

/** PowerShell that prints the crash and hang records of the last minutes as JSON. */
export function crashEventsScript(minutes) {
  return (
    `$events = @(Get-WinEvent -FilterHashtable @{ LogName = 'Application'; StartTime = (Get-Date).AddMinutes(-${minutes}) } ` +
    `-ErrorAction SilentlyContinue | Where-Object { $_.ProviderName -in ${quoted(CRASH_SOURCES)} } | Select-Object -First 8 | ` +
    "ForEach-Object { [pscustomobject]@{ time = $_.TimeCreated.ToString('HH:mm:ss'); source = $_.ProviderName; id = $_.Id; message = $_.Message } }); " +
    'ConvertTo-Json -Compress -Depth 3 @{ events = $events }'
  );
}

/** The JSON object in PowerShell output, or null when there is none. */
export function parseJsonOutput(output) {
  const text = String(output ?? '');
  const start = text.indexOf('{');
  const end = text.lastIndexOf('}');
  if (start < 0 || end <= start) return null;
  try {
    return JSON.parse(text.slice(start, end + 1));
  } catch {
    return null;
  }
}

/**
 * A list out of PowerShell's JSON. Windows PowerShell 5 writes one item
 * without the brackets, and a wrapped list as `{ value: [...], Count }`.
 */
export function asList(value) {
  if (value === null || value === undefined) return [];
  if (Array.isArray(value)) return value.filter((item) => item !== null && item !== undefined);
  if (Array.isArray(value.value)) return asList(value.value);
  return [value];
}

/**
 * The processes of both looks joined by process id: what each is doing now
 * and how much processor time it used in between. A process that was only
 * there at the first look is marked as gone.
 */
export function compareSamples(sample) {
  const first = new Map(asList(sample?.first).map((row) => [row.pid, row]));
  const second = asList(sample?.second);
  const seen = new Set(second.map((row) => row.pid));
  const rows = second.map((row) => ({
    ...row,
    gone: false,
    cpuUsed: first.has(row.pid) && Number.isFinite(row.cpu) && Number.isFinite(first.get(row.pid).cpu)
      ? Math.max(0, row.cpu - first.get(row.pid).cpu)
      : null,
  }));
  for (const row of first.values()) {
    if (!seen.has(row.pid)) rows.push({ ...row, gone: true, cpuUsed: null });
  }
  return rows;
}

/** One line of plain words for a process row of `compareSamples`. */
export function describeProcess(row, seconds) {
  const name = `${row.name}.exe (process ${row.pid})`;
  if (row.gone) return `${name} ended while it was being looked at`;
  const parts = [row.responding === false ? 'its window does not respond' : 'responds'];
  if (row.cpuUsed !== null) parts.push(`used ${row.cpuUsed.toFixed(1)} s of processor time in ${seconds} s`);
  if (Number.isFinite(row.memoryMb)) parts.push(`${row.memoryMb} MB of memory`);
  if (row.threads) parts.push(`threads: ${row.threads}`);
  if (row.title) parts.push(`window title "${row.title}"`);
  return `${name}: ${parts.join(', ')}`;
}

/**
 * Lines about the app's processes from the output of `processSampleScript`.
 * Web view processes are counted, not listed, unless one does not respond.
 */
export function describeSample(output, appName) {
  const sample = parseJsonOutput(output);
  if (!sample) return ['Windows gave no list of the app\'s processes.'];
  const rows = compareSamples(sample);
  const seconds = sample.seconds ?? 3;
  const isApp = (row) => String(row.name).toLowerCase() === appName.toLowerCase();
  const isWebview = (row) => String(row.name).toLowerCase() === 'msedgewebview2';
  const lines = rows.filter((row) => !isWebview(row) || row.responding === false).map((row) => describeProcess(row, seconds));
  if (!rows.some(isApp)) lines.unshift(`No ${appName}.exe process is running any more.`);
  const webviews = rows.filter((row) => isWebview(row) && !row.gone);
  if (webviews.length) {
    const used = webviews.reduce((sum, row) => sum + (row.cpuUsed ?? 0), 0);
    lines.push(`${webviews.length} web view processes are running; together they used ${used.toFixed(1)} s of processor time in ${seconds} s`);
  }
  return lines;
}

const oneLine = (text, limit) => {
  const flat = String(text ?? '').replace(/\s+/g, ' ').trim();
  return flat.length > limit ? `${flat.slice(0, limit)}…` : flat;
};

/** Lines for the crash and hang records that name the app. */
export function describeCrashEvents(output, appName, limit = 600) {
  const events = asList(parseJsonOutput(output)?.events);
  const wanted = `${appName}.exe`.toLowerCase();
  return events
    .filter((event) => String(event.message ?? '').toLowerCase().includes(wanted))
    .map((event) => `Windows recorded at ${event.time} (${event.source}, event ${event.id}): ${oneLine(event.message, limit)}`);
}

/** The last non-empty lines of a text, each cut to `width` characters. */
export function lastLines(text, count = 15, width = 300) {
  return String(text ?? '')
    .split(/\r?\n/)
    .map((line) => line.trimEnd())
    .filter(Boolean)
    .slice(-count)
    .map((line) => (line.length > width ? `${line.slice(0, width)}…` : line));
}

/** How the app process started by the test ended, in words. */
export function describeEnd(ended) {
  if (!ended) return 'The app process started by the test is still running.';
  if (ended.error) return `The app process could not be started: ${ended.error}`;
  const code = Number.isInteger(ended.code) ? ` with exit code ${ended.code} (0x${(ended.code >>> 0).toString(16)})` : '';
  return `The app process started by the test has ended${code}${ended.signal ? ` on signal ${ended.signal}` : ''}.`;
}

/**
 * Everything Windows can tell about the app right now, as report notes.
 * `app` is what `startApp` returned; `outputPath` is where the app's own
 * console output was written.
 */
export function describeAppState(app, appName, { outputPath = null, minutes = 30, runner = run, exists = existsSync, read = readFileSync } = {}) {
  const powershell = (script) => runner('powershell', ['-NoProfile', '-NonInteractive', '-Command', script]).stdout;
  const notes = [describeEnd(app?.stopped?.())];
  notes.push(...describeSample(powershell(processSampleScript([appName, ...COMPANIONS])), appName));
  notes.push(...describeCrashEvents(powershell(crashEventsScript(minutes)), appName));
  if (outputPath && exists(outputPath)) {
    const lines = lastLines(read(outputPath, 'utf8'));
    notes.push(
      lines.length
        ? `The last lines the app printed: ${lines.map((line) => `\`${line.replace(/`/g, "'")}\``).join(' / ')}`
        : 'The app printed nothing to its console output.',
    );
  }
  return notes;
}
