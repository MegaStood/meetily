/**
 * The two speaker-label engines of the import and re-transcribe dialogs.
 *
 * - Fast (polyvoice): the default, runs on any processor.
 * - Accurate (speakrs): fewer mistakes, offered only when the native side
 *   finds a graphics chip: an Nvidia RTX card (CUDA), or any DirectX 12 chip
 *   on Windows (DirectML) (`get_speaker_engines_command`,
 *   `frontend/src-tauri/src/diarization/device.rs`). Without one it is shown
 *   greyed out with the reason.
 *
 * Pure helpers plus a cached lookup; the native side checks again and falls
 * back to Fast with a warning, so a stale choice never fails a job.
 */

export type SpeakerEngine = 'fast' | 'accurate';

export const SPEAKER_ENGINE_STORAGE_KEY = 'speakerEngine';

/** What the native side says about this machine's graphics card. */
export type GpuStatus =
  | { state: 'ready'; name: string; capability: string; memoryMb: number }
  | { state: 'tooOld'; name: string; capability: string }
  | { state: 'noCard' }
  | { state: 'failed'; reason: string };

/** Where Accurate runs. */
export type Accelerator =
  | { kind: 'cuda'; name: string }
  | { kind: 'directml'; adapter: number; name: string };

export interface SpeakerEnginesInfo {
  accurateAvailable: boolean;
  /** One line to show under the Accurate choice. */
  accurateNote: string;
  /** Set when Accurate can run (absent from older native builds). */
  accelerator?: Accelerator | null;
  gpu: GpuStatus;
}

/** Used when the native side cannot be asked: Accurate stays off. */
export const NO_ACCURATE_ENGINE: SpeakerEnginesInfo = {
  accurateAvailable: false,
  accurateNote: 'Needs a graphics chip: an Nvidia RTX card, or any DirectX 12 chip on Windows',
  accelerator: null,
  gpu: { state: 'noCard' },
};

export interface SpeakerEngineChoice {
  value: SpeakerEngine;
  label: string;
  hint: string;
}

export const SPEAKER_ENGINE_CHOICES: readonly SpeakerEngineChoice[] = [
  { value: 'fast', label: 'Fast', hint: 'About a minute per hour of audio, on any computer.' },
  { value: 'accurate', label: 'Accurate', hint: 'Fewer mix-ups between speakers, on a graphics chip.' },
];

function isEngine(value: unknown): value is SpeakerEngine {
  return value === 'fast' || value === 'accurate';
}

/**
 * The engine a dialog should show as chosen: the remembered one, except that
 * Accurate becomes Fast while it is unavailable (or not known yet).
 */
export function effectiveSpeakerEngine(
  remembered: SpeakerEngine,
  info: SpeakerEnginesInfo | null,
): SpeakerEngine {
  return remembered === 'accurate' && info?.accurateAvailable ? 'accurate' : 'fast';
}

/** The engine remembered from the last job; Fast when none or unreadable. */
export function readSpeakerEngine(storage: Pick<Storage, 'getItem'> | null = safeStorage()): SpeakerEngine {
  try {
    const value = storage?.getItem(SPEAKER_ENGINE_STORAGE_KEY);
    return isEngine(value) ? value : 'fast';
  } catch {
    return 'fast';
  }
}

export function writeSpeakerEngine(
  engine: SpeakerEngine,
  storage: Pick<Storage, 'setItem'> | null = safeStorage(),
): void {
  try {
    storage?.setItem(SPEAKER_ENGINE_STORAGE_KEY, engine);
  } catch {
    // Remembering is a convenience only.
  }
}

function safeStorage(): Storage | null {
  try {
    return typeof window === 'undefined' ? null : window.localStorage;
  } catch {
    return null;
  }
}

/** Checks a reply from the native side; anything unexpected means no Accurate. */
export function toSpeakerEnginesInfo(reply: unknown): SpeakerEnginesInfo {
  if (!reply || typeof reply !== 'object') return NO_ACCURATE_ENGINE;
  const value = reply as Partial<SpeakerEnginesInfo>;
  if (typeof value.accurateAvailable !== 'boolean' || typeof value.accurateNote !== 'string') {
    return NO_ACCURATE_ENGINE;
  }
  return {
    accurateAvailable: value.accurateAvailable,
    accurateNote: value.accurateNote,
    accelerator: value.accelerator && typeof value.accelerator === 'object' ? value.accelerator : null,
    gpu: value.gpu && typeof value.gpu === 'object' ? value.gpu : { state: 'noCard' },
  };
}

export type InvokeFn = (command: string, args?: Record<string, unknown>) => Promise<unknown>;

let cached: Promise<SpeakerEnginesInfo> | null = null;

/**
 * Asks the native side once per session which engines this machine offers.
 * Never rejects: a failure means Fast only.
 */
export function loadSpeakerEngines(invoke: InvokeFn): Promise<SpeakerEnginesInfo> {
  if (!cached) {
    cached = invoke('get_speaker_engines_command')
      .then(toSpeakerEnginesInfo)
      .catch(() => NO_ACCURATE_ENGINE);
  }
  return cached;
}

/** Forgets the cached answer (tests). */
export function resetSpeakerEnginesCache(): void {
  cached = null;
}
