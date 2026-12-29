import { expect, mock, test } from 'bun:test';

let updaterCalls = 0;
mock.module('@tauri-apps/plugin-updater', () => ({
  check: async () => {
    updaterCalls += 1;
    return { available: true, version: '0.5.1' };
  },
}));
mock.module('@tauri-apps/plugin-process', () => ({ relaunch: async () => {} }));
mock.module('@tauri-apps/api/app', () => ({ getVersion: async () => '0.5.0' }));

const { updateService } = await import('../../src/services/updateService');

test('a forced check never asks the updater when this build has no update address', async () => {
  const info = await updateService.checkForUpdates(true);
  expect(info).toEqual({ available: false, currentVersion: '0.5.0' });
  expect(updaterCalls).toBe(0);
});
