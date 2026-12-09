/**
 * Saving a meeting's transcript as a word-for-word memo file.
 *
 * The native side lays out the file, asks where to save it and writes it;
 * this module holds the list of formats and the call.
 */
import { invoke } from '@tauri-apps/api/core';

/** Format names as the native `export_meeting_memo_command` expects them. */
export type MemoFormat = 'docx' | 'markdown' | 'text' | 'srt';

export interface MemoFormatOption {
  format: MemoFormat;
  label: string;
  /** Shown next to the label, e.g. the file extension. */
  hint: string;
}

export const MEMO_FORMATS: readonly MemoFormatOption[] = [
  { format: 'docx', label: 'Word document', hint: '.docx' },
  { format: 'markdown', label: 'Markdown', hint: '.md' },
  { format: 'text', label: 'Plain text', hint: '.txt' },
  { format: 'srt', label: 'Subtitles', hint: '.srt' },
];

/** The call into the native side. Replaceable so the logic can be tested without Tauri. */
export type MemoExportInvoker = (
  command: 'export_meeting_memo_command',
  args: { meetingId: string; format: MemoFormat; timestamps: boolean }
) => Promise<string | null>;

export type MemoExportResult =
  | { status: 'saved'; path: string }
  | { status: 'cancelled' }
  | { status: 'failed'; message: string };

/**
 * Asks where to save the memo and writes it. Never throws: a closed dialog
 * and a failure are both ordinary results.
 */
export async function exportMeetingMemo(
  meetingId: string,
  format: MemoFormat,
  options: { timestamps?: boolean } = {},
  invoker: MemoExportInvoker = invoke
): Promise<MemoExportResult> {
  try {
    const path = await invoker('export_meeting_memo_command', {
      meetingId,
      format,
      timestamps: options.timestamps ?? true,
    });
    return path ? { status: 'saved', path } : { status: 'cancelled' };
  } catch (err: unknown) {
    const message =
      typeof err === 'string' ? err : err instanceof Error ? err.message : String(err);
    return { status: 'failed', message: message || 'Could not save the memo' };
  }
}

/** The last part of a path, for a short confirmation message. */
export function fileNameOf(path: string): string {
  return path.split(/[\\/]/).filter(Boolean).pop() ?? path;
}
