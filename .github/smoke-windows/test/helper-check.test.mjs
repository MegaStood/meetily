import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

import {
  NON_ENGLISH_AUDIO,
  NON_ENGLISH_FOLDER,
  PROMPT_MARKER,
  PROMPT_WITH_MARKER,
  describeLinks,
  firstAnswer,
  judgeAnswer,
  judgeDiagnostics,
  keywordsOfFirstSentences,
  parseWav,
  transcribeRequestLine,
  wavToHelperAudio,
} from '../lib/helper-check.mjs';

const script = JSON.parse(readFileSync(new URL('../sample-script.json', import.meta.url), 'utf8'));

/** A PCM WAV file with the given 16 bit samples, as Windows text-to-speech writes it. */
function wavFile(samples, { sampleRate = 16000, channels = 1, bits = 16, encoding = 1, extraChunk = false } = {}) {
  const data = Buffer.alloc(samples.length * 2);
  samples.forEach((sample, index) => data.writeInt16LE(sample, index * 2));
  const format = Buffer.alloc(24);
  format.write('fmt ', 0, 'latin1');
  format.writeUInt32LE(16, 4);
  format.writeUInt16LE(encoding, 8);
  format.writeUInt16LE(channels, 10);
  format.writeUInt32LE(sampleRate, 12);
  format.writeUInt32LE((sampleRate * channels * bits) / 8, 16);
  format.writeUInt16LE((channels * bits) / 8, 20);
  format.writeUInt16LE(bits, 22);
  // A chunk of odd length, to check that the padding byte is skipped.
  const extra = extraChunk ? Buffer.concat([Buffer.from('LIST', 'latin1'), Buffer.from([3, 0, 0, 0]), Buffer.from('abc\0', 'latin1')]) : Buffer.alloc(0);
  const dataHead = Buffer.alloc(8);
  dataHead.write('data', 0, 'latin1');
  dataHead.writeUInt32LE(data.length, 4);
  const body = Buffer.concat([Buffer.from('WAVE', 'latin1'), format, extra, dataHead, data]);
  const head = Buffer.alloc(8);
  head.write('RIFF', 0, 'latin1');
  head.writeUInt32LE(body.length, 4);
  return Buffer.concat([head, body]);
}

test('parseWav reads the format and the samples, also past other chunks', () => {
  for (const extraChunk of [false, true]) {
    const wav = parseWav(wavFile([0, 16384, -32768, 32767], { extraChunk }));
    assert.equal(wav.sampleRate, 16000);
    assert.equal(wav.channels, 1);
    assert.equal(wav.bitsPerSample, 16);
    assert.equal(wav.data.length, 8);
  }
});

test('parseWav refuses what is not PCM WAV, with the reason', () => {
  assert.throws(() => parseWav(Buffer.from('not a wav file at all')), /not a WAV file/);
  assert.throws(() => parseWav(wavFile([1], { encoding: 3 })), /not plain PCM/);
  assert.throws(() => parseWav(wavFile([1]).subarray(0, 36)), /no data chunk/);
});

test('wavToHelperAudio converts to little-endian f32 and cuts at the asked length', () => {
  const samples = Array.from({ length: 32000 }, (_, index) => (index % 2 ? 16384 : -16384));
  const whole = wavToHelperAudio(parseWav(wavFile(samples)));
  assert.equal(whole.seconds, 2);
  assert.equal(whole.samples.length, 32000 * 4);
  assert.equal(whole.samples.readFloatLE(0), -0.5);
  assert.equal(whole.samples.readFloatLE(4), 0.5);

  const cut = wavToHelperAudio(parseWav(wavFile(samples)), 0.5);
  assert.equal(cut.seconds, 0.5);
  assert.equal(cut.samples.length, 8000 * 4);
});

test('wavToHelperAudio refuses another sample rate or stereo', () => {
  assert.throws(() => wavToHelperAudio(parseWav(wavFile([1, 2], { sampleRate: 44100 }))), /expected 16 kHz, 16 bit, mono; got 44100 Hz/);
  assert.throws(() => wavToHelperAudio(parseWav(wavFile([1, 2], { channels: 2 }))), /2 channel/);
});

test('the request line is what the helper reads, with non-English paths intact', () => {
  const line = transcribeRequestLine({
    modelPath: `C:\\models\\${NON_ENGLISH_FOLDER}\\m.gguf`,
    mmprojPath: `C:\\models\\${NON_ENGLISH_FOLDER}\\mm.gguf`,
    audioPath: `C:\\models\\${NON_ENGLISH_FOLDER}\\${NON_ENGLISH_AUDIO}`,
    language: 'English',
  });
  assert.ok(line.endsWith('\n'));
  assert.equal(line.trimEnd().includes('\n'), false);
  assert.deepEqual(JSON.parse(line), {
    type: 'transcribe',
    model_path: 'C:\\models\\測試 模型 é\\m.gguf',
    mmproj_path: 'C:\\models\\測試 模型 é\\mm.gguf',
    audio_path: 'C:\\models\\測試 模型 é\\錄音 première.f32',
    context_size: 4096,
    use_gpu: true,
    language: 'English',
  });
  const plain = JSON.parse(transcribeRequestLine({ modelPath: 'm', mmprojPath: 'mm', audioPath: 'a', useGpu: false }));
  assert.equal('language' in plain, false);
  assert.equal('context' in plain, false);
  assert.equal(plain.use_gpu, false);
});

test('firstAnswer skips other output and takes the first answer', () => {
  assert.deepEqual(firstAnswer('loading...\n{broken\r\n{"type":"transcript","text":"hi"}\n{"type":"goodbye"}\n'), {
    type: 'transcript',
    text: 'hi',
  });
  assert.equal(firstAnswer('nothing here\n'), null);
  assert.equal(firstAnswer(''), null);
});

test('keywordsOfFirstSentences takes the keywords of the sentences in the cut', () => {
  assert.deepEqual(keywordsOfFirstSentences(script, 1), ['morning', 'welcome', 'planning', 'schedule', 'marketing', 'budget']);
  assert.equal(keywordsOfFirstSentences(script, 2).length, 12);
});

test('judgeAnswer passes a transcript with most keywords and reports the speed', () => {
  const expected = keywordsOfFirstSentences(script, 1);
  const verdict = judgeAnswer(
    { type: 'transcript', text: script.sentences[0].text, error: null, audio_secs: 10, total_ms: 25000 },
    expected,
  );
  assert.equal(verdict.ok, true);
  assert.match(verdict.detail, /6 of 6 keywords found/);
  assert.match(verdict.detail, /10\.0 s of audio in 25\.0 s, loading the model not counted, 2\.50 s of work per second of audio/);
});

test('judgeAnswer fails on an error, on silence and on the wrong words', () => {
  const expected = keywordsOfFirstSentences(script, 1);
  const failed = judgeAnswer({ type: 'transcript', text: '', error: 'unable to load the audio encoder', error_stage: 'load' }, expected);
  assert.equal(failed.ok, false);
  assert.match(failed.detail, /at stage "load": unable to load the audio encoder/);

  assert.deepEqual(judgeAnswer(null, expected), { ok: false, detail: 'the helper gave no answer' });
  assert.match(judgeAnswer({ type: 'error', message: 'Invalid request' }, expected).detail, /answered "error": Invalid request/);

  const wrong = judgeAnswer({ type: 'transcript', text: 'Good morning and nothing else.', error: null, audio_secs: 10, total_ms: 5000 }, expected);
  assert.equal(wrong.ok, false);
  assert.match(wrong.detail, /1 of 6 keywords found/);
});

test('judgeDiagnostics passes output without the glossary term and names the first line that repeats it', () => {
  const quiet = judgeDiagnostics('load_hparams: projector: qwen3a\r\nencoding audio slice...\n📊 Transcribed 25.0s of audio in 22.6s\n');
  assert.equal(quiet.ok, true);
  assert.match(quiet.detail, /"Quillfeather", sent as a glossary term, is in none of the 4 lines/);

  const leaking = judgeDiagnostics(`llama_context: n_ctx = 4096\nadd_text: <|im_start|>system\n${PROMPT_WITH_MARKER}<|im_end|>\nencoding audio slice...\n`);
  assert.equal(leaking.ok, false);
  assert.match(leaking.detail, /repeated in 1 of 5 lines, first: Names and terms that may be spoken: Quillfeather\.<\|im_end\|>/);
});

test('the marker is a glossary sentence as the app writes it, and is not a word of the sample', () => {
  const context = readFileSync(new URL('../../../frontend/src-tauri/src/qwen_asr_engine/context.rs', import.meta.url), 'utf8');
  assert.ok(context.includes('Names and terms that may be spoken: '), 'the glossary sentence of the app changed; update PROMPT_WITH_MARKER');
  assert.ok(PROMPT_WITH_MARKER.startsWith('Names and terms that may be spoken: '));
  const spoken = script.sentences.map((sentence) => sentence.text).join(' ').toLowerCase();
  assert.ok(!spoken.includes(PROMPT_MARKER.toLowerCase()));
});

test('describeLinks says in a few words how the model files got into the trial folder', () => {
  assert.equal(describeLinks(['linked', 'linked']), 'both linked');
  assert.equal(describeLinks(['copied', 'copied']), 'both copied');
  assert.equal(describeLinks(['linked', 'copied']), 'linked, copied');
});
