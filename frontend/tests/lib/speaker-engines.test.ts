import { beforeEach, expect, test } from 'bun:test';
import {
  NO_ACCURATE_ENGINE,
  SPEAKER_ENGINE_STORAGE_KEY,
  effectiveSpeakerEngine,
  loadSpeakerEngines,
  readSpeakerEngine,
  resetSpeakerEnginesCache,
  toSpeakerEnginesInfo,
  writeSpeakerEngine,
  type SpeakerEnginesInfo,
} from '../../src/lib/speaker-engines';

const ready: SpeakerEnginesInfo = {
  accurateAvailable: true,
  accurateNote: 'Uses your NVIDIA GeForce RTX 5080',
  accelerator: { kind: 'cuda', name: 'NVIDIA GeForce RTX 5080' },
  gpu: { state: 'ready', name: 'NVIDIA GeForce RTX 5080', capability: '12.0', memoryMb: 16384 },
};

function memoryStorage(initial: Record<string, string> = {}) {
  const data = new Map(Object.entries(initial));
  return {
    data,
    getItem: (key: string) => data.get(key) ?? null,
    setItem: (key: string, value: string) => void data.set(key, value),
  };
}

beforeEach(() => resetSpeakerEnginesCache());

test('Accurate is chosen only while a card is ready', () => {
  expect(effectiveSpeakerEngine('accurate', ready)).toBe('accurate');
  expect(effectiveSpeakerEngine('accurate', NO_ACCURATE_ENGINE)).toBe('fast');
  expect(effectiveSpeakerEngine('accurate', null)).toBe('fast');
  expect(effectiveSpeakerEngine('fast', ready)).toBe('fast');
});

test('the remembered engine is read and written, Fast when unknown', () => {
  const storage = memoryStorage();
  expect(readSpeakerEngine(storage)).toBe('fast');
  writeSpeakerEngine('accurate', storage);
  expect(storage.data.get(SPEAKER_ENGINE_STORAGE_KEY)).toBe('accurate');
  expect(readSpeakerEngine(storage)).toBe('accurate');
  expect(readSpeakerEngine(memoryStorage({ [SPEAKER_ENGINE_STORAGE_KEY]: 'turbo' }))).toBe('fast');
  const broken = { getItem: () => { throw new Error('denied'); } };
  expect(readSpeakerEngine(broken)).toBe('fast');
  expect(readSpeakerEngine(null)).toBe('fast');
});

test('replies from the native side are checked', () => {
  expect(toSpeakerEnginesInfo(ready)).toEqual(ready);
  expect(toSpeakerEnginesInfo(null)).toEqual(NO_ACCURATE_ENGINE);
  expect(toSpeakerEnginesInfo({ accurateAvailable: 'yes' })).toEqual(NO_ACCURATE_ENGINE);
  expect(toSpeakerEnginesInfo({ accurateAvailable: false, accurateNote: 'x' }).gpu).toEqual({ state: 'noCard' });
  expect(toSpeakerEnginesInfo({ accurateAvailable: false, accurateNote: 'x' }).accelerator).toBeNull();
});

test('a DirectML chip without an Nvidia card offers Accurate', () => {
  const intel = toSpeakerEnginesInfo({
    accurateAvailable: true,
    accurateNote: 'Uses your Intel(R) Graphics (DirectML)',
    accelerator: { kind: 'directml', adapter: 0, name: 'Intel(R) Graphics' },
    gpu: { state: 'noCard' },
  });
  expect(intel.accelerator).toEqual({ kind: 'directml', adapter: 0, name: 'Intel(R) Graphics' });
  expect(effectiveSpeakerEngine('accurate', intel)).toBe('accurate');
});

test('the machine is asked once, and a failure means Fast only', async () => {
  const calls: string[] = [];
  const invoke = async (command: string) => {
    calls.push(command);
    return ready;
  };
  expect(await loadSpeakerEngines(invoke)).toEqual(ready);
  expect(await loadSpeakerEngines(invoke)).toEqual(ready);
  expect(calls).toEqual(['get_speaker_engines_command']);

  resetSpeakerEnginesCache();
  const failing = async () => {
    throw new Error('unknown command');
  };
  expect(await loadSpeakerEngines(failing)).toEqual(NO_ACCURATE_ENGINE);
});
