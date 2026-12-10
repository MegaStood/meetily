// Collects the results of the smoke test and turns them into Markdown for the
// GitHub job summary and into JSON for the uploaded files.

const ICONS = { pass: '✅', fail: '❌', skip: '⏭️', info: 'ℹ️' };

export class Report {
  constructor(title) {
    this.title = title;
    this.checks = [];
    this.notes = [];
    this.tables = [];
  }

  /** Records one check; `status` is pass, fail, skip or info. */
  add(name, status, detail = '', { required = true } = {}) {
    this.checks.push({ name, status, detail: String(detail), required });
    return status === 'pass';
  }

  pass(name, detail, options) {
    return this.add(name, 'pass', detail, options);
  }

  fail(name, detail, options) {
    return this.add(name, 'fail', detail, options);
  }

  /** Records `ok` as pass or fail. */
  check(name, ok, detail, options) {
    return this.add(name, ok ? 'pass' : 'fail', detail, options);
  }

  note(text) {
    this.notes.push(String(text));
  }

  table(title, header, rows) {
    this.tables.push({ title, header, rows });
  }

  /** True when no required check failed. */
  get ok() {
    return !this.checks.some((check) => check.required && check.status === 'fail');
  }

  toJSON() {
    return { title: this.title, ok: this.ok, checks: this.checks, notes: this.notes, tables: this.tables };
  }

  toMarkdown() {
    const lines = [`## ${this.ok ? ICONS.pass : ICONS.fail} ${this.title}`, ''];
    lines.push('| Result | Check | Detail |', '| --- | --- | --- |');
    for (const check of this.checks) {
      const name = check.required ? check.name : `${check.name} (extra)`;
      lines.push(`| ${ICONS[check.status] ?? check.status} | ${cell(name)} | ${cell(check.detail)} |`);
    }
    for (const table of this.tables) {
      lines.push('', `### ${table.title}`, '');
      lines.push(`| ${table.header.map(cell).join(' | ')} |`, `| ${table.header.map(() => '---').join(' | ')} |`);
      for (const row of table.rows) lines.push(`| ${row.map(cell).join(' | ')} |`);
    }
    if (this.notes.length) {
      lines.push('', ...this.notes.map((note) => `- ${note}`));
    }
    return `${lines.join('\n')}\n`;
  }
}

/** Text made safe for one Markdown table cell. */
export function cell(value) {
  return String(value ?? '')
    .replace(/\r?\n/g, ' ')
    .replace(/\|/g, '\\|');
}
