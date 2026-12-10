import { afterEach, describe, expect, test } from 'bun:test';
import {
  SPEAKER_LABELS_STORAGE_KEY,
  SPEAKER_NAME_MAX_CHARS,
  SpeakerCommands,
  checkSpeakerName,
  readSpeakerLabels,
  renameOutcome,
  renameSpeaker,
  speakerColourClass,
  speakerPrefix,
  writeSpeakerLabels,
} from '../../src/lib/speakers';

describe('speaker colours', () => {
  test('the first ten numbered speakers all get different colours', () => {
    const colours = Array.from({ length: 10 }, (_, i) => speakerColourClass(`Speaker ${i + 1}`));
    expect(new Set(colours).size).toBe(10);
  });

  test('a name always gets the same colour', () => {
    expect(speakerColourClass('陳大文')).toBe(speakerColourClass('陳大文'));
    expect(speakerColourClass('Speaker 11')).toBe(speakerColourClass('Speaker 1'));
  });
});

describe('speaker names', () => {
  test('names are trimmed and checked like on the native side', () => {
    expect(checkSpeakerName('  陳大文 ')).toEqual({ ok: true, name: '陳大文' });
    expect(checkSpeakerName('   ').ok).toBe(false);
    expect(checkSpeakerName('a\tb').ok).toBe(false);
    expect(checkSpeakerName('字'.repeat(SPEAKER_NAME_MAX_CHARS)).ok).toBe(true);
    expect(checkSpeakerName('x'.repeat(SPEAKER_NAME_MAX_CHARS + 1)).ok).toBe(false);
  });

  test('renaming to a name already used merges the two speakers', () => {
    const speakers = ['Speaker 1', 'Speaker 2'];
    expect(renameOutcome(speakers, 'Speaker 1', 'Speaker 1')).toBe('unchanged');
    expect(renameOutcome(speakers, 'Speaker 1', 'Richard')).toBe('renamed');
    expect(renameOutcome(speakers, 'Speaker 2', 'Speaker 1')).toBe('merged');
  });

  test('a line gets its speaker in front only when it has one', () => {
    expect(speakerPrefix('Speaker 2')).toBe('Speaker 2: ');
    expect(speakerPrefix(null)).toBe('');
    expect(speakerPrefix('  ')).toBe('');
  });
});

describe('renaming through the native commands', () => {
  const calls: Array<[string, string, string]> = [];
  const commands = (fail = false): SpeakerCommands => ({
    list: async () => [],
    rename: async (meetingId, from, to) => {
      if (fail) throw 'database is locked';
      calls.push([meetingId, from, to]);
      return 3;
    },
  });
  afterEach(() => { calls.length = 0; });

  test('a new name is sent trimmed', async () => {
    const result = await renameSpeaker(commands(), 'm1', ['Speaker 1'], 'Speaker 1', ' Richard ');
    expect(result).toEqual({ status: 'renamed', rows: 3 });
    expect(calls).toEqual([['m1', 'Speaker 1', 'Richard']]);
  });

  test('an unchanged or invalid name sends nothing', async () => {
    expect((await renameSpeaker(commands(), 'm1', ['Speaker 1'], 'Speaker 1', 'Speaker 1 ')).status).toBe('unchanged');
    expect((await renameSpeaker(commands(), 'm1', ['Speaker 1'], 'Speaker 1', '')).status).toBe('invalid');
    expect(calls).toEqual([]);
  });

  test('a failure is reported, not thrown', async () => {
    const result = await renameSpeaker(commands(true), 'm1', ['Speaker 1'], 'Speaker 1', 'Ann');
    expect(result).toEqual({ status: 'failed', message: 'database is locked' });
  });
});

describe('remembering the switch', () => {
  const store = new Map<string, string>();
  (globalThis as any).window = {
    localStorage: {
      getItem: (k: string) => store.get(k) ?? null,
      setItem: (k: string, v: string) => { store.set(k, v); },
    },
  };
  afterEach(() => store.clear());

  test('off until switched on', () => {
    expect(readSpeakerLabels()).toBe(false);
    writeSpeakerLabels(true);
    expect(store.get(SPEAKER_LABELS_STORAGE_KEY)).toBe('true');
    expect(readSpeakerLabels()).toBe(true);
    writeSpeakerLabels(false);
    expect(readSpeakerLabels()).toBe(false);
  });
});
