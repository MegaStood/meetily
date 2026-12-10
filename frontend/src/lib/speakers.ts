/**
 * Speaker labels: the "Label speakers" choice of the import and
 * re-transcribe dialogs, and the speaker names shown in a transcript.
 *
 * Pure helpers. The native side finds the speakers
 * (`frontend/src-tauri/src/diarization/`) and stores "Speaker 1",
 * "Speaker 2", ... in each transcript row; names are checked again there
 * with the same rules.
 */

export const SPEAKER_LABELS_STORAGE_KEY = 'speakerLabels';

/** Longest speaker name, in characters (same limit as the native side). */
export const SPEAKER_NAME_MAX_CHARS = 60;

/** Colours for speaker names, distinct and readable on white. */
const SPEAKER_COLOURS = [
  'text-blue-700',
  'text-emerald-700',
  'text-amber-700',
  'text-fuchsia-700',
  'text-cyan-700',
  'text-rose-700',
  'text-indigo-700',
  'text-lime-700',
  'text-orange-700',
  'text-teal-700',
];

/**
 * A stable colour for a speaker name. "Speaker N" gets colour N, so the
 * first speakers never share one; other names are hashed.
 */
export function speakerColourClass(name: string): string {
  const numbered = /^Speaker (\d+)$/.exec(name);
  let index: number;
  if (numbered) {
    index = Number(numbered[1]) - 1;
  } else {
    index = 0;
    for (const ch of name) index = (index * 31 + (ch.codePointAt(0) ?? 0)) >>> 0;
  }
  return SPEAKER_COLOURS[index % SPEAKER_COLOURS.length];
}

export type SpeakerNameCheck = { ok: true; name: string } | { ok: false; reason: string };

/** Checks a new name for a speaker and trims it. */
export function checkSpeakerName(raw: string): SpeakerNameCheck {
  const name = raw.trim();
  if (!name) return { ok: false, reason: 'A name cannot be empty.' };
  if (Array.from(name).length > SPEAKER_NAME_MAX_CHARS) {
    return { ok: false, reason: `A name can have at most ${SPEAKER_NAME_MAX_CHARS} characters.` };
  }
  if (/[\u0000-\u001f\u007f-\u009f]/.test(name)) {
    return { ok: false, reason: 'A name cannot contain line breaks or tabs.' };
  }
  return { ok: true, name };
}

/** What happens to the speakers when one is renamed. */
export function renameOutcome(
  speakers: string[],
  from: string,
  to: string
): 'unchanged' | 'renamed' | 'merged' {
  if (from === to) return 'unchanged';
  return speakers.includes(to) ? 'merged' : 'renamed';
}

export function readSpeakerLabels(): boolean {
  if (typeof window === 'undefined') return false;
  try {
    return window.localStorage.getItem(SPEAKER_LABELS_STORAGE_KEY) === 'true';
  } catch {
    return false;
  }
}

export function writeSpeakerLabels(enabled: boolean): void {
  if (typeof window === 'undefined') return;
  try {
    window.localStorage.setItem(SPEAKER_LABELS_STORAGE_KEY, enabled ? 'true' : 'false');
  } catch {
    // Remembering the choice is a convenience; the dialog still works without it.
  }
}

/** One speaker of a meeting, as `get_meeting_speakers_command` returns it. */
export interface MeetingSpeaker {
  name: string;
  /** Transcript rows spoken by them. */
  rows: number;
}

/** The calls into the native side. Replaceable so the logic can be tested without Tauri. */
export interface SpeakerCommands {
  list: (meetingId: string) => Promise<MeetingSpeaker[]>;
  rename: (meetingId: string, from: string, to: string) => Promise<number>;
}

export type RenameResult =
  | { status: 'unchanged' }
  | { status: 'renamed' | 'merged'; rows: number }
  | { status: 'invalid' | 'failed'; message: string };

/**
 * Renames one speaker of a meeting. Never throws. Renaming to a name another
 * speaker already has merges the two, which fixes a person who was split in two.
 */
export async function renameSpeaker(
  commands: SpeakerCommands,
  meetingId: string,
  speakers: string[],
  from: string,
  rawTo: string
): Promise<RenameResult> {
  const checked = checkSpeakerName(rawTo);
  if (!checked.ok) return { status: 'invalid', message: checked.reason };
  const outcome = renameOutcome(speakers, from, checked.name);
  if (outcome === 'unchanged') return { status: 'unchanged' };
  try {
    const rows = await commands.rename(meetingId, from, checked.name);
    return { status: outcome, rows };
  } catch (err) {
    return { status: 'failed', message: typeof err === 'string' ? err : String((err as Error)?.message ?? err) };
  }
}

/** "Speaker 1: " before a line of text, or nothing when the line has no speaker. */
export function speakerPrefix(speaker: string | null | undefined): string {
  const name = speaker?.trim();
  return name ? `${name}: ` : '';
}
