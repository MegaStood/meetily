// Pieces of the direct test of the speech helper (llama-helper.exe): reading
// the sample recording, building the request and judging the answer. Nothing
// here starts a process or touches the file system.

import { hasKeyword, normalizeWords } from './checks.mjs';

/** Sample rate the helper expects. */
export const HELPER_SAMPLE_RATE = 16_000;

/** A folder and a file name with characters outside English, as on a PC with such a user name. */
export const NON_ENGLISH_FOLDER = '測試 模型 é';
export const NON_ENGLISH_AUDIO = '錄音 première.f32';

/**
 * A made-up name sent to the helper as a glossary term. It is not spoken in
 * the sample; it is there to see whether the helper repeats the prompt (and
 * with it a person's glossary) in its diagnostic output.
 */
export const PROMPT_MARKER = 'Quillfeather';
/** The glossary sentence as the app writes it, with the marker as its only term. */
export const PROMPT_WITH_MARKER = `Names and terms that may be spoken: ${PROMPT_MARKER}.`;

/**
 * Reads a PCM WAV file. Returns its format and the bytes of the samples.
 * Throws with a plain reason for anything that is not PCM WAV.
 */
export function parseWav(buffer) {
  if (buffer.length < 12 || buffer.toString('latin1', 0, 4) !== 'RIFF' || buffer.toString('latin1', 8, 12) !== 'WAVE') {
    throw new Error('not a WAV file');
  }
  let format = null;
  let data = null;
  let offset = 12;
  while (offset + 8 <= buffer.length) {
    const id = buffer.toString('latin1', offset, offset + 4);
    const size = buffer.readUInt32LE(offset + 4);
    const start = offset + 8;
    const end = Math.min(start + size, buffer.length);
    if (id === 'fmt ' && size >= 16) {
      format = {
        encoding: buffer.readUInt16LE(start),
        channels: buffer.readUInt16LE(start + 2),
        sampleRate: buffer.readUInt32LE(start + 4),
        bitsPerSample: buffer.readUInt16LE(start + 14),
      };
    } else if (id === 'data') {
      data = buffer.subarray(start, end);
    }
    offset = start + size + (size % 2); // chunks are padded to even sizes
  }
  if (!format) throw new Error('the WAV file has no format chunk');
  if (!data) throw new Error('the WAV file has no data chunk');
  if (format.encoding !== 1) throw new Error(`the WAV file is not plain PCM (format ${format.encoding})`);
  return { ...format, data };
}

/**
 * The first `maxSeconds` of a 16 kHz, 16 bit, mono recording as raw
 * little-endian f32 samples, the format the helper reads.
 */
export function wavToHelperAudio(wav, maxSeconds = Number.POSITIVE_INFINITY) {
  if (wav.sampleRate !== HELPER_SAMPLE_RATE || wav.channels !== 1 || wav.bitsPerSample !== 16) {
    throw new Error(
      `expected 16 kHz, 16 bit, mono; got ${wav.sampleRate} Hz, ${wav.bitsPerSample} bit, ${wav.channels} channel(s)`,
    );
  }
  const available = Math.floor(wav.data.length / 2);
  const count = Math.min(available, Math.floor(maxSeconds * HELPER_SAMPLE_RATE));
  const samples = Buffer.alloc(count * 4);
  for (let index = 0; index < count; index += 1) {
    samples.writeFloatLE(wav.data.readInt16LE(index * 2) / 32768, index * 4);
  }
  return { samples, seconds: count / HELPER_SAMPLE_RATE };
}

/** The request line for the helper, as `llama-helper/src/main.rs` reads it. */
export function transcribeRequestLine({ modelPath, mmprojPath, audioPath, language = null, context = '', useGpu = true }) {
  const request = {
    type: 'transcribe',
    model_path: modelPath,
    mmproj_path: mmprojPath,
    audio_path: audioPath,
    context_size: 4096,
    use_gpu: useGpu,
  };
  if (language) request.language = language;
  if (context) request.context = context;
  return `${JSON.stringify(request)}\n`;
}

/** The first line of the helper's output that is an answer, parsed; `null` when there is none. */
export function firstAnswer(output) {
  for (const line of String(output).split(/\r?\n/)) {
    const trimmed = line.trim();
    if (!trimmed.startsWith('{')) continue;
    try {
      return JSON.parse(trimmed);
    } catch {
      // not an answer; keep looking
    }
  }
  return null;
}

/** The keywords of the sentences that lie inside the first `seconds` of the script's recording. */
export function keywordsOfFirstSentences(script, count) {
  return script.sentences.slice(0, count).flatMap((sentence) => sentence.keywords ?? []);
}

/**
 * Judges the helper's answer. Returns `{ ok, detail }` for the report.
 * `expected` are keywords that were spoken in the audio.
 */
export function judgeAnswer(answer, expected, { minShare = 0.6 } = {}) {
  if (!answer) return { ok: false, detail: 'the helper gave no answer' };
  if (answer.type !== 'transcript') {
    return { ok: false, detail: `the helper answered "${answer.type}": ${answer.message ?? ''}`.trim() };
  }
  if (answer.error) {
    return { ok: false, detail: `the helper reported at stage "${answer.error_stage ?? 'unknown'}": ${answer.error}` };
  }
  const words = normalizeWords(answer.text);
  const found = expected.filter((keyword) => hasKeyword(words, keyword));
  const share = expected.length ? found.length / expected.length : 0;
  const seconds = Number(answer.total_ms) / 1000;
  const audio = Number(answer.audio_secs);
  const speed = audio > 0 && seconds > 0 ? `, ${(seconds / audio).toFixed(2)} s of work per second of audio` : '';
  return {
    ok: share >= minShare,
    detail:
      `${found.length} of ${expected.length} keywords found in ${words.length} words; ` +
      `${audio.toFixed(1)} s of audio in ${seconds.toFixed(1)} s, loading the model not counted${speed}`,
  };
}

/**
 * Whether the helper kept the prompt to itself: `log` is its diagnostic
 * output, `marker` a word that only the prompt contained.
 */
export function judgeDiagnostics(log, marker = PROMPT_MARKER) {
  const lines = String(log).split(/\r?\n/);
  const leaks = lines.filter((line) => line.includes(marker));
  if (leaks.length === 0) {
    return { ok: true, detail: `"${marker}", sent as a glossary term, is in none of the ${lines.length} lines` };
  }
  return {
    ok: false,
    detail: `"${marker}", sent as a glossary term, is repeated in ${leaks.length} of ${lines.length} lines, first: ${leaks[0].trim().slice(0, 120)}`,
  };
}

/** How the model files got into the trial folder, in words. */
export function describeLinks(how) {
  const kinds = [...new Set(how)];
  return kinds.length === 1 ? `both ${kinds[0]}` : how.join(', ');
}
