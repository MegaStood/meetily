/**
 * Whether this build looks for app updates.
 *
 * The Tauri updater reads its download address from `plugins.updater.endpoints`
 * in `src-tauri/tauri.conf.json`. This fork leaves that list empty: the official
 * Meetily address would offer the official release, and installing it would
 * replace this version and its changes. With no address, the app neither
 * checks at start nor shows an update banner or button.
 *
 * To turn updates on later, publish signed releases of this fork and put their
 * `latest.json` address and your own updater public key in that file.
 */
import tauriConfig from '../../src-tauri/tauri.conf.json';

interface UpdaterConfig {
  plugins?: { updater?: { endpoints?: unknown } };
}

/** True when the config names at least one update address. */
export function updatesConfigured(config: UpdaterConfig): boolean {
  const endpoints = config.plugins?.updater?.endpoints;
  return Array.isArray(endpoints) && endpoints.length > 0;
}

export const APP_UPDATES_ENABLED = updatesConfigured(tauriConfig);
