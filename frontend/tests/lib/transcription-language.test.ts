import { describe, expect, test } from 'bun:test';
import { LANGUAGES } from '../../src/constants/languages';
import {
  PARAKEET_LANGUAGE_NOTE,
  QWEN_ASR_LANGUAGES,
  QWEN_ASR_MIXED_MEETING_NOTE,
  languageNoteFor,
  languageOptionsFor,
  languageToSend,
  resolveLanguage,
} from '../../src/lib/transcription-language';

describe('language list per engine', () => {
  test('Whisper keeps its list, with Chinese named as Mandarin', () => {
    expect(languageOptionsFor('whisper')).toBe(LANGUAGES);
    expect(languageOptionsFor(null)).toBe(LANGUAGES);
    expect(LANGUAGES.find((l) => l.code === 'zh')?.name).toBe('Chinese (Mandarin)');
    expect(LANGUAGES.some((l) => l.code === 'auto-translate')).toBeTrue();
    // Older Whisper models have no Cantonese token, so it is not offered there.
    expect(LANGUAGES.some((l) => l.code === 'yue')).toBeFalse();
  });

  test('Qwen3-ASR offers detection, Mandarin, Cantonese and English first, and no translation', () => {
    const options = languageOptionsFor('qwen-asr')!;
    expect(options).toBe(QWEN_ASR_LANGUAGES);
    expect(options.slice(0, 4)).toEqual([
      { code: 'auto', name: 'Auto Detect' },
      { code: 'zh', name: 'Chinese (Mandarin)' },
      { code: 'yue', name: 'Cantonese' },
      { code: 'en', name: 'English' },
    ]);
    expect(options.some((l) => l.code === 'auto-translate')).toBeFalse();
    expect(options.some((l) => /mixed/i.test(l.name))).toBeFalse();
  });

  test('the Qwen3-ASR list is detection plus the 30 languages of the native side', () => {
    // The codes of LANGUAGES in frontend/src-tauri/src/qwen_asr_engine/language.rs.
    const native = [
      'zh', 'yue', 'en', 'ar', 'de', 'fr', 'es', 'pt', 'id', 'it', 'ko', 'ru', 'th', 'vi', 'ja',
      'tr', 'hi', 'ms', 'nl', 'sv', 'da', 'fi', 'pl', 'cs', 'fil', 'fa', 'el', 'hu', 'mk', 'ro',
    ];
    const offered = QWEN_ASR_LANGUAGES.map((l) => l.code).filter((code) => code !== 'auto');
    expect([...offered].sort()).toEqual([...native].sort());
    expect(new Set(offered).size).toBe(30);
  });

  test('Parakeet offers no language', () => {
    expect(languageOptionsFor('parakeet')).toBeNull();
  });
});

describe('notes', () => {
  test('Qwen3-ASR reminds to choose Chinese for mixed meetings', () => {
    const note = languageNoteFor('qwen-asr');
    expect(note).toBe(QWEN_ASR_MIXED_MEETING_NOTE);
    expect(note).toContain('Choose Chinese (Mandarin)');
    expect(note).toContain('Cantonese');
    expect(note).toContain('English');
  });

  test('Parakeet explains that it always detects; Whisper has no note', () => {
    expect(languageNoteFor('parakeet')).toBe(PARAKEET_LANGUAGE_NOTE);
    expect(languageNoteFor('whisper')).toBeNull();
    expect(languageNoteFor(undefined)).toBeNull();
  });
});

describe('the language that is sent', () => {
  test('a language the engine offers is sent as its code', () => {
    expect(languageToSend('qwen-asr', 'yue')).toBe('yue');
    expect(languageToSend('qwen-asr', 'zh')).toBe('zh');
    expect(languageToSend('whisper', 'he')).toBe('he');
    expect(languageToSend('whisper', 'auto-translate')).toBe('auto-translate');
  });

  test('automatic detection is sent as nothing', () => {
    expect(languageToSend('qwen-asr', 'auto')).toBeNull();
    expect(languageToSend('whisper', 'auto')).toBeNull();
    expect(languageToSend('whisper', null)).toBeNull();
  });

  test('a choice the engine does not offer falls back to detection', () => {
    // Left over from Whisper when the model is switched to Qwen3-ASR, and the other way round.
    expect(resolveLanguage('qwen-asr', 'he')).toBe('auto');
    expect(resolveLanguage('qwen-asr', 'auto-translate')).toBe('auto');
    expect(languageToSend('qwen-asr', 'auto-translate')).toBeNull();
    expect(languageToSend('whisper', 'yue')).toBeNull();
    expect(languageToSend('whisper', 'fil')).toBeNull();
  });

  test('Parakeet never gets a language', () => {
    expect(resolveLanguage('parakeet', 'en')).toBe('auto');
    expect(languageToSend('parakeet', 'en')).toBeNull();
  });
});
