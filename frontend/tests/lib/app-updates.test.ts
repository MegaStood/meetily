import { describe, expect, test } from 'bun:test';
import { APP_UPDATES_ENABLED, updatesConfigured } from '../../src/lib/app-updates';
import tauriConfig from '../../src-tauri/tauri.conf.json';

describe('app updates', () => {
  test('need at least one update address', () => {
    expect(updatesConfigured({})).toBe(false);
    expect(updatesConfigured({ plugins: { updater: {} } })).toBe(false);
    expect(updatesConfigured({ plugins: { updater: { endpoints: [] } } })).toBe(false);
    expect(updatesConfigured({ plugins: { updater: { endpoints: 'https://x' } } })).toBe(false);
    expect(updatesConfigured({ plugins: { updater: { endpoints: ['https://x/latest.json'] } } })).toBe(true);
  });

  test('this build has no update address, so no banner and no official release', () => {
    expect(APP_UPDATES_ENABLED).toBe(false);
    expect(JSON.stringify(tauriConfig)).not.toContain('Zackriya-Solutions/meeting-minutes/releases');
  });
});
