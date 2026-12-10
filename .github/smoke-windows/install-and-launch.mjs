#!/usr/bin/env node
// Installs the app from the installers of a build, without any questions,
// and checks that it starts. Writes a report and prints the app's path.
//
// Usage: node install-and-launch.mjs --bundles <folder> --out <folder> [--product meetily]

import { appendFileSync, mkdirSync, readdirSync, statSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { parseArgs } from 'node:util';

import { checkMsi, findInstallers, installWithSetup, launchCheck } from './lib/installer.mjs';
import { Report } from './lib/report.mjs';

function filesUnder(folder) {
  return readdirSync(folder, { recursive: true })
    .map((name) => join(folder, String(name)))
    .filter((path) => statSync(path).isFile());
}

const megabytes = (path) => `${(statSync(path).size / 1024 / 1024).toFixed(1)} MB`;

async function main() {
  const { values } = parseArgs({
    options: {
      bundles: { type: 'string' },
      out: { type: 'string' },
      product: { type: 'string', default: 'meetily' },
    },
  });
  if (!values.bundles || !values.out) throw new Error('--bundles and --out are required');
  const outDir = resolve(values.out);
  mkdirSync(outDir, { recursive: true });

  const report = new Report('Install and start');
  const installers = findInstallers(filesUnder(resolve(values.bundles)));
  const productName = values.product;
  let appExe = null;

  if (installers.msi) {
    report.note(`.msi: ${installers.msi} (${megabytes(installers.msi)})`);
    checkMsi(installers.msi, report, { productName, logPath: join(outDir, 'msi-install.log') });
  } else {
    report.add('The .msi installs without questions', 'skip', 'the build has no .msi');
  }

  if (installers.nsis) {
    report.note(`setup .exe: ${installers.nsis} (${megabytes(installers.nsis)})`);
    appExe = installWithSetup(installers.nsis, report, { productName });
  } else {
    report.fail('The setup .exe installs without questions', 'the build has no setup .exe');
  }

  if (appExe) {
    report.table(
      'Installed files (top folder)',
      ['File', 'Size'],
      readdirSync(dirname(appExe), { withFileTypes: true })
        .map((entry) => [
          entry.isDirectory() ? `${entry.name}\\` : entry.name,
          entry.isDirectory() ? '' : megabytes(join(dirname(appExe), entry.name)),
        ]),
    );
    await launchCheck(appExe, report);
  }

  writeFileSync(join(outDir, 'install-report.json'), `${JSON.stringify(report, null, 2)}\n`);
  writeFileSync(join(outDir, 'install-report.md'), report.toMarkdown());
  if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, `${report.toMarkdown()}\n`);
  if (process.env.GITHUB_OUTPUT && appExe) appendFileSync(process.env.GITHUB_OUTPUT, `app_exe=${appExe}\n`);
  console.log(report.toMarkdown());
  process.exitCode = report.ok ? 0 : 1;
}

main()
  .catch((error) => {
    console.error(error);
    process.exitCode = 1;
  })
  .finally(() => {
    // Normally the process ends by itself here. Should a leftover handle keep
    // it alive, end it after a moment instead of holding up the job.
    setTimeout(() => process.exit(process.exitCode ?? 0), 5000).unref();
  });
