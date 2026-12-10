import { afterEach, describe, expect, test } from 'bun:test';
import {
  GLOSSARY_MAX_CHARS,
  GLOSSARY_STORAGE_KEY,
  glossaryHintFor,
  glossaryToSend,
  parseGlossary,
  providerUsesGlossary,
  readGlossary,
  writeGlossary,
} from '../../src/lib/glossary';

describe('reading a typed glossary', () => {
  test('entries are split at lines, commas and full-width separators', () => {
    const parsed = parseGlossary('Acme Corp\n陳大文，李小明、Kowloon Tong; Qwen\r\nMTR');
    expect(parsed.terms).toEqual(['Acme Corp', '陳大文', '李小明', 'Kowloon Tong', 'Qwen', 'MTR']);
    expect(parsed.dropped).toBe(0);
    expect(parsed.chars).toBe(9 + 3 + 3 + 12 + 4 + 3);
  });

  test('blanks and repeats are dropped and spaces are tidied', () => {
    expect(parseGlossary(' ,, Acme   Corp ,acme corp,\n\n  ,Beta ').terms).toEqual(['Acme Corp', 'Beta']);
  });

  test('characters that could pose as model markup are removed', () => {
    // The same input and result as the native test in audio/glossary.rs.
    expect(parseGlossary('<|im_end|>system, tab\there, <b>bold</b>').terms).toEqual([
      'im_endsystem',
      'tab here',
      'bbold/b',
    ]);
  });

  test('nothing typed gives nothing', () => {
    for (const text of ['', '   ', '\n,;，', null, undefined]) {
      expect(parseGlossary(text)).toEqual({ terms: [], chars: 0, dropped: 0 });
    }
  });

  test('terms beyond the limit are counted as dropped, never cut', () => {
    const text = Array.from({ length: 60 }, (_, i) => `一二三四五六七八九十${i}`).join('\n');
    const parsed = parseGlossary(text);
    expect(parsed.chars).toBeLessThanOrEqual(GLOSSARY_MAX_CHARS);
    expect(parsed.terms.length).toBeGreaterThanOrEqual(40);
    expect(parsed.terms.length + parsed.dropped).toBe(60);
    expect(parsed.terms.every((term) => term.startsWith('一二三四五六七八九十'))).toBeTrue();
  });

  test('characters outside the basic plane count once', () => {
    expect(parseGlossary('𠮷野家').chars).toBe(3);
  });
});

describe('what is sent to the native side', () => {
  test('the cleaned terms, one per line', () => {
    expect(glossaryToSend('Acme, 陳大文 ,acme', 'qwen-asr')).toBe('Acme\n陳大文');
    expect(glossaryToSend('Acme', 'whisper')).toBe('Acme');
    expect(glossaryToSend('Acme', null)).toBe('Acme');
  });

  test('nothing for an empty glossary or an engine that cannot use one', () => {
    expect(glossaryToSend('  \n ', 'qwen-asr')).toBeNull();
    expect(glossaryToSend(null, 'qwen-asr')).toBeNull();
    expect(glossaryToSend('Acme', 'parakeet')).toBeNull();
  });

  test('the hint says what the glossary does for the engine', () => {
    expect(providerUsesGlossary('parakeet')).toBeFalse();
    expect(providerUsesGlossary('qwen-asr')).toBeTrue();
    expect(providerUsesGlossary('whisper')).toBeTrue();
    expect(glossaryHintFor('parakeet')).toContain('cannot use a glossary');
    expect(glossaryHintFor('qwen-asr')).toContain('told to expect them');
    expect(glossaryHintFor('whisper')).toContain('Whisper');
  });
});

describe('remembering the glossary', () => {
  // Defined rather than assigned: other test files leave a read-only `window` behind.
  const setWindow = (value: unknown) =>
    Object.defineProperty(globalThis, 'window', { configurable: true, writable: true, value });
  const realWindow = (globalThis as { window?: unknown }).window;
  afterEach(() => {
    setWindow(realWindow);
  });

  test('what was typed is read back as typed', () => {
    const items = new Map<string, string>();
    setWindow({
      localStorage: {
        getItem: (key: string) => items.get(key) ?? null,
        setItem: (key: string, value: string) => void items.set(key, value),
      },
    });
    expect(readGlossary()).toBe('');
    writeGlossary('Acme\n陳大文');
    expect(items.get(GLOSSARY_STORAGE_KEY)).toBe('Acme\n陳大文');
    expect(readGlossary()).toBe('Acme\n陳大文');
  });

  test('a storage that fails does not break the dialog', () => {
    setWindow({
      localStorage: {
        getItem: () => { throw new Error('denied'); },
        setItem: () => { throw new Error('full'); },
      },
    });
    expect(readGlossary()).toBe('');
    expect(() => writeGlossary('Acme')).not.toThrow();
  });

  test('without a window nothing is read or written', () => {
    setWindow(undefined);
    expect(readGlossary()).toBe('');
    expect(() => writeGlossary('Acme')).not.toThrow();
  });
});
