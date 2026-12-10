#!/usr/bin/env node
// Talks to the installed speech helper (llama-helper.exe) directly, without
// the app: it loads the Qwen3-ASR model the app downloaded from a folder
// whose name has Chinese and accented characters, and transcribes the start
// of the synthetic sample. A Windows user name with such characters puts the
// models in a folder like that, and llama.cpp opens one of the two model
// files in a way that needs care there.
//
// Usage: node helper-check.mjs --app-exe <meetily.exe> --sample <wav>
//          --out <folder> [--script <json>] [--seconds 25] [--models <folder>]

import { spawn } from 'node:child_process';
import {
  appendFileSync, copyFileSync, existsSync, linkSync, mkdirSync, readFileSync, rmSync, writeFileSync,
} from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { parseArgs } from 'node:util';

import {
  NON_ENGLISH_AUDIO, NON_ENGLISH_FOLDER, PROMPT_WITH_MARKER, describeLinks, firstAnswer, judgeAnswer,
  judgeDiagnostics, keywordsOfFirstSentences, parseWav, transcribeRequestLine, wavToHelperAudio,
} from './lib/helper-check.mjs';
import { Report } from './lib/report.mjs';

const here = dirname(fileURLToPath(import.meta.url));
const MODEL = 'Qwen3-ASR-1.7B-Q8_0.gguf';
const MMPROJ = 'mmproj-Qwen3-ASR-1.7B-Q8_0.gguf';

function readOptions() {
  const { values } = parseArgs({
    options: {
      'app-exe': { type: 'string' },
      sample: { type: 'string' },
      out: { type: 'string' },
      script: { type: 'string', default: join(here, 'sample-script.json') },
      seconds: { type: 'string', default: '25' },
      // Sentences of the script that fit into those seconds.
      sentences: { type: 'string', default: '2' },
      models: { type: 'string' },
      'timeout-secs': { type: 'string', default: '900' },
    },
  });
  for (const name of ['app-exe', 'sample', 'out']) {
    if (!values[name]) throw new Error(`--${name} is required`);
  }
  const appData = process.env.APPDATA ?? '';
  return {
    helperExe: join(dirname(resolve(values['app-exe'])), 'llama-helper.exe'),
    samplePath: resolve(values.sample),
    outDir: resolve(values.out),
    scriptPath: resolve(values.script),
    seconds: Number(values.seconds),
    sentences: Number(values.sentences),
    modelsDir: resolve(values.models ?? join(appData, 'com.meetily.ai', 'models', 'qwen-asr', 'qwen3-asr-1.7b-q8')),
    timeoutMs: Number(values['timeout-secs']) * 1000,
  };
}

/** A second name for a file; a copy when the disk cannot do that. */
function linkOrCopy(source, target) {
  try {
    linkSync(source, target);
    return 'linked';
  } catch {
    copyFileSync(source, target);
    return 'copied';
  }
}

/** Sends one request to the helper and collects what it prints. */
function askHelper(helperExe, requestLine, timeoutMs) {
  return new Promise((resolvePromise) => {
    const child = spawn(helperExe, [], { stdio: ['pipe', 'pipe', 'pipe'], windowsHide: true });
    let output = '';
    let log = '';
    let done = false;
    const finish = (result) => {
      if (done) return;
      done = true;
      clearTimeout(timer);
      resolvePromise({ output, log, ...result });
    };
    const timer = setTimeout(() => {
      child.kill();
      finish({ problem: `no answer within ${Math.round(timeoutMs / 1000)} s` });
    }, timeoutMs);
    child.stdout.setEncoding('utf8');
    child.stderr.setEncoding('utf8');
    child.stdout.on('data', (chunk) => {
      output += chunk;
      // One request, one answer: ask the helper to leave once it has answered.
      if (firstAnswer(output)) child.stdin.end('{"type":"shutdown"}\n');
    });
    child.stderr.on('data', (chunk) => { log += chunk; });
    child.on('error', (error) => finish({ problem: `could not start the helper: ${error.message}` }));
    child.on('close', (code) => finish({ exitCode: code }));
    child.stdin.on('error', () => {}); // a helper that ended early is reported by "close"
    child.stdin.write(requestLine, 'utf8');
  });
}

/** Sets up the trial folder, asks the helper and records the result. */
async function runTrial(report, options, script) {
  const trialDir = join(dirname(options.modelsDir), NON_ENGLISH_FOLDER);
  const present = [options.helperExe, join(options.modelsDir, MODEL), join(options.modelsDir, MMPROJ)].filter(existsSync);
  const complete = report.check(
    'The helper and the downloaded model are there',
    present.length === 3,
    present.length === 3
      ? `${options.helperExe}; ${options.modelsDir}`
      : `found only ${present.length} of 3: the helper next to the app and the two model files the app downloads`,
  );
  if (!complete) return;

  try {
    rmSync(trialDir, { recursive: true, force: true });
    mkdirSync(trialDir, { recursive: true });
    const how = [MODEL, MMPROJ].map((name) => linkOrCopy(join(options.modelsDir, name), join(trialDir, name)));
    const audio = wavToHelperAudio(parseWav(readFileSync(options.samplePath)), options.seconds);
    const audioPath = join(trialDir, NON_ENGLISH_AUDIO);
    writeFileSync(audioPath, audio.samples);
    report.note(
      `Trial folder: ${trialDir} (model files ${describeLinks(how)}); ` +
        `${audio.seconds.toFixed(1)} s of the sample as ${NON_ENGLISH_AUDIO}.`,
    );

    const started = Date.now();
    const result = await askHelper(
      options.helperExe,
      transcribeRequestLine({
        modelPath: join(trialDir, MODEL),
        mmprojPath: join(trialDir, MMPROJ),
        audioPath,
        language: 'English',
        context: PROMPT_WITH_MARKER,
      }),
      options.timeoutMs,
    );
    writeFileSync(join(options.outDir, 'helper-output.log'), `${result.log}\n--- answers\n${result.output}`);

    const answer = firstAnswer(result.output);
    const verdict = result.problem
      ? { ok: false, detail: result.problem }
      : judgeAnswer(answer, keywordsOfFirstSentences(script, options.sentences));
    report.check('The helper loads the model from that folder and transcribes', verdict.ok, verdict.detail);
    if (answer?.text) report.table('What the helper heard', ['Text'], [[answer.text]]);
    if (verdict.ok) {
      // Only a helper that worked through the prompt can show that it keeps it to itself.
      const quiet = judgeDiagnostics(result.log);
      report.check('The helper keeps the glossary out of its diagnostic output', quiet.ok, quiet.detail);
    }
    report.note(
      `The helper ran for ${((Date.now() - started) / 1000).toFixed(0)} s and ended with exit code ${result.exitCode ?? 'unknown'}.`,
    );
    if (!verdict.ok) {
      const tail = result.log.split(/\r?\n/).filter(Boolean).slice(-25).join('\n');
      report.note(`Last lines the helper printed:\n\n\`\`\`\n${tail}\n\`\`\``);
    }
  } finally {
    rmSync(trialDir, { recursive: true, force: true });
  }
}

async function main() {
  const options = readOptions();
  mkdirSync(options.outDir, { recursive: true });
  const report = new Report('Speech helper with Qwen3-ASR, models in a folder with non-English characters');
  const script = JSON.parse(readFileSync(options.scriptPath, 'utf8'));

  try {
    await runTrial(report, options, script);
  } catch (error) {
    report.fail('The test runs to the end', error.message);
  }

  writeFileSync(join(options.outDir, 'helper-report.json'), `${JSON.stringify(report, null, 2)}\n`);
  writeFileSync(join(options.outDir, 'helper-report.md'), report.toMarkdown());
  if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, `${report.toMarkdown()}\n`);
  console.log(report.toMarkdown());
  process.exitCode = report.ok ? 0 : 1;
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
