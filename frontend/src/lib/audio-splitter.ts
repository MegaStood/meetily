/**
 * How a recording is cut into pieces for the transcription engine when a
 * file is imported or a meeting is re-transcribed.
 *
 * Pure helpers only: the choice shown in the dialogs, its saved copy, and
 * the settings object the Tauri commands accept.
 */

/** `original` keeps the app's built-in behaviour and sends no settings. */
export type SplitterMode = 'original' | 'hybrid';

/** What the person picked in a dialog. */
export interface SplitterChoice {
  mode: SplitterMode;
  /** Longest piece in seconds. Only used by `hybrid`. */
  spanSecs: number;
}

/**
 * The `splitter` argument of `start_import_audio_command` and
 * `start_retranscription_command`. Only the fields the dialogs set are
 * listed; the native side fills in defaults for the rest.
 */
export interface SplitterConfig {
  mode: 'hybrid';
  hybrid: { target_span_ms: number };
}

export const SPLITTER_SPAN_MIN_SECS = 10;
export const SPLITTER_SPAN_MAX_SECS = 300;
export const SPLITTER_SPAN_DEFAULT_SECS = 60;

/** Whisper reads audio 30 s at a time, so the native side limits its pieces to this. */
export const WHISPER_MAX_SPAN_SECS = 30;

/** Qwen3-ASR holds two minutes of audio and its text at once. */
export const QWEN_ASR_MAX_SPAN_SECS = 120;

export const AUDIO_SPLITTER_CHOICE_KEY = 'audioSplitterChoice';

export const DEFAULT_SPLITTER_CHOICE: SplitterChoice = {
  mode: 'original',
  spanSecs: SPLITTER_SPAN_DEFAULT_SECS,
};

/** A whole number of seconds inside the accepted range; the default for anything unusable. */
export function clampSpanSecs(value: unknown): number {
  const seconds = typeof value === 'string' && value.trim() !== '' ? Number(value) : value;
  if (typeof seconds !== 'number' || !Number.isFinite(seconds)) {
    return SPLITTER_SPAN_DEFAULT_SECS;
  }
  return Math.min(SPLITTER_SPAN_MAX_SECS, Math.max(SPLITTER_SPAN_MIN_SECS, Math.round(seconds)));
}

/** Turns anything (a saved value, for instance) into a valid choice. */
export function normaliseSplitterChoice(raw: unknown): SplitterChoice {
  if (typeof raw !== 'object' || raw === null) return { ...DEFAULT_SPLITTER_CHOICE };
  const candidate = raw as Partial<Record<keyof SplitterChoice, unknown>>;
  return {
    mode: candidate.mode === 'hybrid' ? 'hybrid' : 'original',
    spanSecs: clampSpanSecs(candidate.spanSecs),
  };
}

/** The settings to send to the native side, or `null` for the built-in behaviour. */
export function toSplitterConfig(choice: SplitterChoice): SplitterConfig | null {
  if (choice.mode !== 'hybrid') return null;
  return {
    mode: 'hybrid',
    hybrid: { target_span_ms: clampSpanSecs(choice.spanSecs) * 1000 },
  };
}

/** The longest piece the chosen model will really get, in seconds. */
export function effectiveSpanSecs(choice: SplitterChoice, provider: string | null | undefined): number {
  const requested = clampSpanSecs(choice.spanSecs);
  if (provider === 'parakeet') return requested;
  if (provider === 'qwen-asr') return Math.min(requested, QWEN_ASR_MAX_SPAN_SECS);
  return Math.min(requested, WHISPER_MAX_SPAN_SECS);
}

export function readSplitterChoice(): SplitterChoice {
  if (typeof window === 'undefined') return { ...DEFAULT_SPLITTER_CHOICE };
  try {
    const raw = window.localStorage.getItem(AUDIO_SPLITTER_CHOICE_KEY);
    return normaliseSplitterChoice(raw ? JSON.parse(raw) : null);
  } catch {
    return { ...DEFAULT_SPLITTER_CHOICE };
  }
}

export function writeSplitterChoice(choice: SplitterChoice): void {
  if (typeof window === 'undefined') return;
  try {
    window.localStorage.setItem(
      AUDIO_SPLITTER_CHOICE_KEY,
      JSON.stringify(normaliseSplitterChoice(choice))
    );
  } catch {
    // Remembering the choice is a convenience; the dialog still works without it.
  }
}
