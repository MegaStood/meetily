import { beforeEach, describe, expect, mock, test } from 'bun:test';
import { MEMO_FORMATS, exportMeetingMemo, fileNameOf } from '../../src/lib/memo-export';

// A stand-in for the native call, handed to the function under test.
const invoker = mock(async (_command: string, _args: unknown): Promise<string | null> => null);

describe('memo export', () => {
  beforeEach(() => { invoker.mockReset(); });

  test('offers the four formats under the names the native side expects', () => {
    expect(MEMO_FORMATS.map((option) => option.format)).toEqual(['docx', 'markdown', 'text', 'srt']);
    expect(MEMO_FORMATS.map((option) => option.hint)).toEqual(['.docx', '.md', '.txt', '.srt']);
  });

  test('asks the native side to save and reports the saved path', async () => {
    invoker.mockResolvedValueOnce('C:\\Users\\me\\Documents\\Weekly sync.docx');
    const result = await exportMeetingMemo('meeting-1', 'docx', {}, invoker);

    expect(invoker).toHaveBeenCalledWith('export_meeting_memo_command', {
      meetingId: 'meeting-1',
      format: 'docx',
      timestamps: true,
    });
    expect(result).toEqual({ status: 'saved', path: 'C:\\Users\\me\\Documents\\Weekly sync.docx' });
  });

  test('passes on the choice to leave times out', async () => {
    invoker.mockResolvedValueOnce('/tmp/memo.txt');
    await exportMeetingMemo('meeting-1', 'text', { timestamps: false }, invoker);
    expect(invoker.mock.calls[0][1]).toEqual({ meetingId: 'meeting-1', format: 'text', timestamps: false });
  });

  test('a closed save dialog is a cancellation, not an error', async () => {
    invoker.mockResolvedValueOnce(null);
    expect(await exportMeetingMemo('meeting-1', 'srt', {}, invoker)).toEqual({ status: 'cancelled' });
  });

  test('failures come back as a message instead of an exception', async () => {
    invoker.mockRejectedValueOnce('This meeting has no transcript to export');
    expect(await exportMeetingMemo('meeting-1', 'docx', {}, invoker)).toEqual({
      status: 'failed',
      message: 'This meeting has no transcript to export',
    });

    invoker.mockRejectedValueOnce(new Error('disk full'));
    expect(await exportMeetingMemo('meeting-1', 'docx', {}, invoker)).toEqual({
      status: 'failed',
      message: 'disk full',
    });
  });

  test('file names are taken from Windows and POSIX paths alike', () => {
    expect(fileNameOf('C:\\Users\\me\\Documents\\Weekly sync.docx')).toBe('Weekly sync.docx');
    expect(fileNameOf('/home/me/会议.md')).toBe('会议.md');
    expect(fileNameOf('memo.txt')).toBe('memo.txt');
  });
});
