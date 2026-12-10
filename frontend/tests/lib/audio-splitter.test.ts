import { afterEach, describe, expect, test } from 'bun:test';
import {
  AUDIO_SPLITTER_CHOICE_KEY,
  DEFAULT_SPLITTER_CHOICE,
  clampSpanSecs,
  effectiveSpanSecs,
  normaliseSplitterChoice,
  readSplitterChoice,
  toSplitterConfig,
  writeSplitterChoice,
} from '../../src/lib/audio-splitter';

describe('audio splitter choice', () => {
  test('the default keeps the built-in behaviour and sends no settings', () => {
    expect(DEFAULT_SPLITTER_CHOICE.mode).toBe('original');
    expect(toSplitterConfig(DEFAULT_SPLITTER_CHOICE)).toBeNull();
    expect(toSplitterConfig({ mode: 'original', spanSecs: 120 })).toBeNull();
  });

  test('smart pauses send the span in milliseconds under the native field names', () => {
    expect(toSplitterConfig({ mode: 'hybrid', spanSecs: 60 })).toEqual({
      mode: 'hybrid',
      hybrid: { target_span_ms: 60000 },
    });
  });

  test('the span is kept inside the range the native side accepts', () => {
    expect(clampSpanSecs(5)).toBe(10);
    expect(clampSpanSecs(900)).toBe(300);
    expect(clampSpanSecs(44.6)).toBe(45);
    expect(clampSpanSecs('90')).toBe(90);
    expect(toSplitterConfig({ mode: 'hybrid', spanSecs: 1 })?.hybrid.target_span_ms).toBe(10000);
  });

  test('unusable spans fall back to 60 seconds', () => {
    for (const value of ['', '  ', 'abc', NaN, Infinity, null, undefined, {}]) {
      expect(clampSpanSecs(value)).toBe(60);
    }
  });

  test('anything that is not a valid choice becomes one', () => {
    expect(normaliseSplitterChoice(null)).toEqual(DEFAULT_SPLITTER_CHOICE);
    expect(normaliseSplitterChoice('hybrid')).toEqual(DEFAULT_SPLITTER_CHOICE);
    expect(normaliseSplitterChoice({ mode: 'fastest', spanSecs: 5000 })).toEqual({
      mode: 'original',
      spanSecs: 300,
    });
    expect(normaliseSplitterChoice({ mode: 'hybrid' })).toEqual({ mode: 'hybrid', spanSecs: 60 });
  });

  test('whisper models get at most 30 seconds, parakeet gets the requested span', () => {
    const choice = { mode: 'hybrid' as const, spanSecs: 60 };
    expect(effectiveSpanSecs(choice, 'parakeet')).toBe(60);
    expect(effectiveSpanSecs(choice, 'whisper')).toBe(30);
    expect(effectiveSpanSecs(choice, null)).toBe(30);
    expect(effectiveSpanSecs({ mode: 'hybrid', spanSecs: 20 }, 'whisper')).toBe(20);
  });

  test('qwen3-asr keeps the default span and stops at two minutes', () => {
    expect(effectiveSpanSecs({ mode: 'hybrid', spanSecs: 60 }, 'qwen-asr')).toBe(60);
    expect(effectiveSpanSecs({ mode: 'hybrid', spanSecs: 300 }, 'qwen-asr')).toBe(120);
  });
});

describe('remembering the audio splitter choice', () => {
  // Defined rather than assigned: other test files leave a read-only `window` behind.
  const setWindow = (value: unknown) =>
    Object.defineProperty(globalThis, 'window', { configurable: true, writable: true, value });
  const realWindow = (globalThis as { window?: unknown }).window;
  afterEach(() => {
    setWindow(realWindow);
  });

  function useFakeStorage(initial: Record<string, string> = {}) {
    const items = new Map(Object.entries(initial));
    setWindow({
      localStorage: {
        getItem: (key: string) => items.get(key) ?? null,
        setItem: (key: string, value: string) => void items.set(key, value),
      },
    });
    return items;
  }

  test('a saved choice is read back', () => {
    const items = useFakeStorage();
    writeSplitterChoice({ mode: 'hybrid', spanSecs: 90 });
    expect(JSON.parse(items.get(AUDIO_SPLITTER_CHOICE_KEY)!)).toEqual({ mode: 'hybrid', spanSecs: 90 });
    expect(readSplitterChoice()).toEqual({ mode: 'hybrid', spanSecs: 90 });
  });

  test('nothing saved, or something broken, gives the default', () => {
    useFakeStorage();
    expect(readSplitterChoice()).toEqual(DEFAULT_SPLITTER_CHOICE);
    useFakeStorage({ [AUDIO_SPLITTER_CHOICE_KEY]: '{not json' });
    expect(readSplitterChoice()).toEqual(DEFAULT_SPLITTER_CHOICE);
  });

  test('without a window nothing is read or written', () => {
    setWindow(undefined);
    expect(readSplitterChoice()).toEqual(DEFAULT_SPLITTER_CHOICE);
    expect(() => writeSplitterChoice({ mode: 'hybrid', spanSecs: 60 })).not.toThrow();
  });
});
