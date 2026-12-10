/**
 * Which languages a dialog offers for the chosen speech engine, and what is
 * sent to the native side for the choice.
 *
 * Each engine has its own list: Whisper can translate to English, Qwen3-ASR
 * knows Cantonese, Parakeet takes no language at all.
 */
import { LANGUAGES } from '@/constants/languages';
import { QWEN_ASR_PROVIDER } from '@/lib/qwen-asr';

export interface LanguageOption {
  code: string;
  name: string;
}

export const AUTO_LANGUAGE = 'auto';

/**
 * The languages Qwen3-ASR can be told to write. The codes match
 * `frontend/src-tauri/src/qwen_asr_engine/language.rs`.
 */
export const QWEN_ASR_LANGUAGES: LanguageOption[] = [
  { code: AUTO_LANGUAGE, name: 'Auto Detect' },
  { code: 'zh', name: 'Chinese (Mandarin)' },
  { code: 'yue', name: 'Cantonese' },
  { code: 'en', name: 'English' },
  { code: 'ja', name: 'Japanese' },
  { code: 'ko', name: 'Korean' },
  { code: 'ar', name: 'Arabic' },
  { code: 'cs', name: 'Czech' },
  { code: 'da', name: 'Danish' },
  { code: 'nl', name: 'Dutch' },
  { code: 'fil', name: 'Filipino' },
  { code: 'fi', name: 'Finnish' },
  { code: 'fr', name: 'French' },
  { code: 'de', name: 'German' },
  { code: 'el', name: 'Greek' },
  { code: 'hi', name: 'Hindi' },
  { code: 'hu', name: 'Hungarian' },
  { code: 'id', name: 'Indonesian' },
  { code: 'it', name: 'Italian' },
  { code: 'mk', name: 'Macedonian' },
  { code: 'ms', name: 'Malay' },
  { code: 'fa', name: 'Persian' },
  { code: 'pl', name: 'Polish' },
  { code: 'pt', name: 'Portuguese' },
  { code: 'ro', name: 'Romanian' },
  { code: 'ru', name: 'Russian' },
  { code: 'es', name: 'Spanish' },
  { code: 'sv', name: 'Swedish' },
  { code: 'th', name: 'Thai' },
  { code: 'tr', name: 'Turkish' },
  { code: 'vi', name: 'Vietnamese' },
];

/** Shown under the Qwen3-ASR language list, whatever is selected. */
export const QWEN_ASR_MIXED_MEETING_NOTE =
  'Meeting mixes Chinese (Mandarin or Cantonese) with English? Choose Chinese (Mandarin): ' +
  'every sentence is then written in the language spoken. ' +
  'Auto Detect and Cantonese can translate or drop English sentences.';

export const PARAKEET_LANGUAGE_NOTE =
  "Language selection isn't supported for Parakeet. It always uses automatic detection.";

/** The languages to offer, or `null` for an engine that takes no language. */
export function languageOptionsFor(provider: string | null | undefined): LanguageOption[] | null {
  if (provider === 'parakeet') return null;
  if (provider === QWEN_ASR_PROVIDER) return QWEN_ASR_LANGUAGES;
  return LANGUAGES;
}

/** A note for the person about the language choice of this engine, if there is one. */
export function languageNoteFor(provider: string | null | undefined): string | null {
  if (provider === 'parakeet') return PARAKEET_LANGUAGE_NOTE;
  if (provider === QWEN_ASR_PROVIDER) return QWEN_ASR_MIXED_MEETING_NOTE;
  return null;
}

/**
 * The selection that is valid for the engine: what was selected when the
 * engine offers it, otherwise automatic detection. Switching from Whisper
 * with "Hebrew" to Qwen3-ASR, for instance, goes back to Auto Detect.
 */
export function resolveLanguage(provider: string | null | undefined, selected: string | null | undefined): string {
  const options = languageOptionsFor(provider);
  if (!options || !selected) return AUTO_LANGUAGE;
  return options.some((option) => option.code === selected) ? selected : AUTO_LANGUAGE;
}

/** The `language` argument for the native commands; `null` means detect. */
export function languageToSend(provider: string | null | undefined, selected: string | null | undefined): string | null {
  const language = resolveLanguage(provider, selected);
  return language === AUTO_LANGUAGE ? null : language;
}
