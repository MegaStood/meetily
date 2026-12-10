import assert from 'node:assert/strict';
import { test } from 'node:test';

import { Report, cell } from '../lib/report.mjs';

test('a report is ok until a required check fails', () => {
  const report = new Report('Install');
  assert.ok(report.pass('installs', 'exit code 0'));
  report.fail('extra look', 'not found', { required: false });
  report.add('skipped', 'skip', 'no msi');
  assert.ok(report.ok);
  assert.equal(report.check('starts', false, 'crashed'), false);
  assert.equal(report.ok, false);
});

test('toMarkdown lists checks, tables and notes', () => {
  const report = new Report('Install');
  report.pass('installs', 'exit | code 0');
  report.fail('page', 'line one\nline two', { required: false });
  report.table('Rows', ['From', 'Text'], [['0.0 s', 'hello | world']]);
  report.note('synthetic speech');
  const markdown = report.toMarkdown();
  assert.match(markdown, /^## ✅ Install\n/);
  assert.ok(markdown.includes('| ✅ | installs | exit \\| code 0 |'));
  assert.ok(markdown.includes('| ❌ | page (extra) | line one line two |'));
  assert.ok(markdown.includes('### Rows'));
  assert.ok(markdown.includes('| 0.0 s | hello \\| world |'));
  assert.ok(markdown.includes('- synthetic speech'));
});

test('toJSON keeps everything needed to rebuild the summary', () => {
  const report = new Report('R');
  report.fail('a', 'b');
  const json = JSON.parse(JSON.stringify(report));
  assert.equal(json.ok, false);
  assert.deepEqual(json.checks, [{ name: 'a', status: 'fail', detail: 'b', required: true }]);
});

test('cell flattens new lines and escapes bars', () => {
  assert.equal(cell('a\r\nb|c'), 'a b\\|c');
  assert.equal(cell(undefined), '');
});
