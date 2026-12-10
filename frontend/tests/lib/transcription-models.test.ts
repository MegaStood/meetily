import { afterEach, describe, expect, test } from 'bun:test';
import {
  LAST_BATCH_MODEL_KEY,
  ModelOption,
  findModel,
  modelHintFor,
  modelKey,
  modelOptionLabel,
  pickDefaultModelKey,
  qwenAsrModelOptions,
  readLastModelKey,
  writeLastModelKey,
} from '../../src/lib/transcription-models';

const whisper: ModelOption = { provider: 'whisper', name: 'large-v3', displayName: '🏠 Whisper: large-v3', size_mb: 3095 };
const parakeet: ModelOption = { provider: 'parakeet', name: 'parakeet-tdt-0.6b-v3-int8', displayName: '⚡ Parakeet', size_mb: 670 };
const qwenReady: ModelOption = { provider: 'qwen-asr', name: 'qwen3-asr-1.7b-q8', displayName: '🌏 Qwen3-ASR 1.7B', size_mb: 2403 };
const qwenMissing: ModelOption = { ...qwenReady, needsDownload: true };

describe('Qwen3-ASR models in the list', () => {
  test('a model is listed before it is downloaded, marked as such', () => {
    const [missing] = qwenAsrModelOptions([
      { name: 'qwen3-asr-1.7b-q8', path: '/m', size_mb: 2403, status: 'Missing', description: '' },
    ]);
    expect(missing).toEqual({
      provider: 'qwen-asr',
      name: 'qwen3-asr-1.7b-q8',
      displayName: '🌏 Qwen3-ASR 1.7B',
      size_mb: 2403,
      needsDownload: true,
    });
    expect(modelOptionLabel(missing)).toBe('🌏 Qwen3-ASR 1.7B (2.3 GB, not downloaded)');
  });

  test('a downloaded model is ready, a downloading one is not', () => {
    const options = qwenAsrModelOptions([
      { name: 'a', path: '/a', size_mb: 1, status: 'Available', description: '' },
      { name: 'b', path: '/b', size_mb: 1, status: { Downloading: { progress: 50 } }, description: '' },
    ]);
    expect(options.map((o) => o.needsDownload)).toEqual([false, true]);
  });

  test('labels of the other engines keep their size in MB or GB', () => {
    expect(modelOptionLabel(parakeet)).toBe('⚡ Parakeet (670 MB)');
    expect(modelOptionLabel(whisper)).toBe('🏠 Whisper: large-v3 (3.0 GB)');
  });

  test('every label is short enough for the model list of a dialog', () => {
    // About 48 characters fit in the list of the narrower dialog.
    for (const model of [whisper, parakeet, qwenReady, qwenMissing]) {
      expect(modelOptionLabel(model).length).toBeLessThanOrEqual(48);
    }
  });

  test('the languages of Qwen3-ASR are said under the list, not in the label', () => {
    expect(modelHintFor(qwenReady)).toContain('Cantonese, Mandarin and English');
    expect(modelHintFor(whisper)).toBeNull();
    expect(modelHintFor(parakeet)).toBeNull();
    expect(modelHintFor(undefined)).toBeNull();
  });
});

describe('the model a dialog starts with', () => {
  const models = [whisper, parakeet, qwenReady];

  test('the model of the last import wins', () => {
    expect(pickDefaultModelKey(models, { provider: 'parakeet', model: parakeet.name }, modelKey(qwenReady))).toBe(
      'qwen-asr:qwen3-asr-1.7b-q8'
    );
  });

  test('a remembered model that is gone falls back to the configured one', () => {
    expect(pickDefaultModelKey(models, { provider: 'parakeet', model: parakeet.name }, 'whisper:tiny')).toBe(
      modelKey(parakeet)
    );
    expect(pickDefaultModelKey(models, { provider: 'localWhisper', model: 'large-v3' }, null)).toBe(
      'whisper:large-v3'
    );
  });

  test('without either, the first model that is ready is taken', () => {
    expect(pickDefaultModelKey([qwenMissing, parakeet], undefined, null)).toBe(modelKey(parakeet));
    expect(pickDefaultModelKey([qwenMissing, parakeet], { provider: 'deepgram', model: 'nova' }, null)).toBe(
      modelKey(parakeet)
    );
  });

  test('a model that still needs its download is taken only when nothing else exists', () => {
    expect(pickDefaultModelKey([qwenMissing], undefined, null)).toBe(modelKey(qwenMissing));
    expect(pickDefaultModelKey([], undefined, null)).toBe('');
  });

  test('a key finds its model, including names with a colon-free provider prefix', () => {
    expect(findModel(models, 'parakeet:parakeet-tdt-0.6b-v3-int8')).toBe(parakeet);
    expect(findModel(models, 'qwen-asr:nope')).toBeUndefined();
    expect(findModel(models, '')).toBeUndefined();
    expect(findModel(models, null)).toBeUndefined();
  });
});

describe('remembering the last model', () => {
  const setWindow = (value: unknown) =>
    Object.defineProperty(globalThis, 'window', { configurable: true, writable: true, value });
  const realWindow = (globalThis as { window?: unknown }).window;
  afterEach(() => {
    setWindow(realWindow);
  });

  test('a written key is read back; an empty one is not written', () => {
    const items = new Map<string, string>();
    setWindow({
      localStorage: {
        getItem: (key: string) => items.get(key) ?? null,
        setItem: (key: string, value: string) => void items.set(key, value),
      },
    });
    expect(readLastModelKey()).toBeNull();
    writeLastModelKey('');
    expect(items.size).toBe(0);
    writeLastModelKey('qwen-asr:qwen3-asr-1.7b-q8');
    expect(items.get(LAST_BATCH_MODEL_KEY)).toBe('qwen-asr:qwen3-asr-1.7b-q8');
    expect(readLastModelKey()).toBe('qwen-asr:qwen3-asr-1.7b-q8');
  });

  test('without a window nothing is read or written', () => {
    setWindow(undefined);
    expect(readLastModelKey()).toBeNull();
    expect(() => writeLastModelKey('whisper:base')).not.toThrow();
  });
});
