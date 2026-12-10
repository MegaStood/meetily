/**
 * The glossary of a file import or re-transcription: names and terms the
 * person expects in the recording. The speech engine gets it as a hint.
 *
 * Pure helpers: reading what was typed, the saved copy, and the value the
 * Tauri commands accept. The native side cleans the text again in
 * `frontend/src-tauri/src/audio/glossary.rs`; both follow the same rules.
 */
import { QWEN_ASR_PROVIDER } from '@/lib/qwen-asr';

/** Longest glossary, in characters of its terms, that is passed on. */
export const GLOSSARY_MAX_CHARS = 500;

export const GLOSSARY_STORAGE_KEY = 'transcriptionGlossary';

/** Line breaks, commas and semicolons, including the full-width ones. */
const SEPARATORS = /[\n\r,;，；、]/;

/** Characters that never belong in a term handed to a model. */
const UNWANTED = /[<>|\u0000-\u001f\u007f-\u009f]/g;

export interface ParsedGlossary {
  /** The terms that will be used, in the order typed. */
  terms: string[];
  /** Characters of those terms. */
  chars: number;
  /** Terms left out because the glossary was full. */
  dropped: number;
}

/**
 * Reads what a person typed: one entry per line, or entries separated by
 * commas or semicolons. Repeated entries are kept once. Entries beyond
 * `GLOSSARY_MAX_CHARS` in total are left out.
 */
export function parseGlossary(text: string | null | undefined): ParsedGlossary {
  const terms: string[] = [];
  const seen = new Set<string>();
  let chars = 0;
  let dropped = 0;
  let full = false;
  for (const raw of (text ?? '').split(SEPARATORS)) {
    const term = raw.replace(/\s/g, ' ').replace(UNWANTED, '').split(' ').filter(Boolean).join(' ');
    if (!term) continue;
    const key = term.toLowerCase();
    if (seen.has(key)) continue;
    seen.add(key);
    const cost = Array.from(term).length;
    if (full || chars + cost > GLOSSARY_MAX_CHARS) {
      full = true;
      dropped += 1;
      continue;
    }
    chars += cost;
    terms.push(term);
  }
  return { terms, chars, dropped };
}

/** The `glossary` argument for the native commands; `null` when there is nothing to send. */
export function glossaryToSend(text: string | null | undefined, provider: string | null | undefined): string | null {
  if (!providerUsesGlossary(provider)) return null;
  const { terms } = parseGlossary(text);
  return terms.length > 0 ? terms.join('\n') : null;
}

/** Parakeet has no way to take a hint. */
export function providerUsesGlossary(provider: string | null | undefined): boolean {
  return provider !== 'parakeet';
}

/** What the glossary does for the chosen engine, in one sentence. */
export function glossaryHintFor(provider: string | null | undefined): string {
  if (provider === 'parakeet') {
    return 'Parakeet cannot use a glossary. Choose a Qwen3-ASR or Whisper model to use one.';
  }
  if (provider === QWEN_ASR_PROVIDER) {
    return 'Names, companies and special terms, one per line or separated by commas. The model is told to expect them, so they are more likely to be spelled this way.';
  }
  return 'Names, companies and special terms, one per line or separated by commas. Whisper gets them as a hint; keep the list short.';
}

export function readGlossary(): string {
  if (typeof window === 'undefined') return '';
  try {
    return window.localStorage.getItem(GLOSSARY_STORAGE_KEY) ?? '';
  } catch {
    return '';
  }
}

export function writeGlossary(text: string): void {
  if (typeof window === 'undefined') return;
  try {
    window.localStorage.setItem(GLOSSARY_STORAGE_KEY, text);
  } catch {
    // Remembering the glossary is a convenience; the dialog still works without it.
  }
}
