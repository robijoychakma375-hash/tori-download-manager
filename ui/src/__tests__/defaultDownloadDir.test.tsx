/**
 * Regression Suite: Clean-Install Default Download Directory & Settings Persistence
 *
 * Covers:
 * - Fresh install (no persisted engine settings) resolves native dir BEFORE persisting
 * - Windows usernames other than `User` (no hardcoded username placeholder leaked)
 * - Existing valid v1.0.9 / user-configured paths preserved untouched
 * - Legacy persisted placeholder cleanup without breaking a genuine `User` account
 * - Isolated QA `TORI_DOWNLOADS_DIR` resolution
 * - Restart persistence across simulated reload
 * - Explicit error handling on directory resolution failure without persisting invalid placeholders
 * - Full App Quick Download submission uses resolved Windows Downloads directory (no Access Denied fallback)
 */

import { beforeEach, describe, expect, it, vi } from 'vitest';
import '@testing-library/jest-dom/vitest';
import { cleanup, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import {
  isLegacyPlaceholderDownloadDir,
  loadStoredSettingsSafe,
  resolveStartupSettings,
} from '../utils';
import type { AppSettings } from '../types';

const tauriMocks = vi.hoisted(() => ({
  invoke: vi.fn(),
  listen: vi.fn(async () => () => {}),
}));

vi.mock('@tauri-apps/api/core', () => ({
  invoke: tauriMocks.invoke,
}));

vi.mock('@tauri-apps/api/event', () => ({
  listen: tauriMocks.listen,
}));

vi.mock('@tauri-apps/plugin-dialog', () => ({
  open: vi.fn(async () => null),
}));

vi.mock('@tauri-apps/plugin-updater', () => ({
  check: vi.fn(async () => null),
}));

import { App } from '../App';

const BASE_DEFAULTS: AppSettings = {
  dir: '',
  sort: true,
  con: 16,
  maxa: 4,
  limMode: 'off',
  limV: 256,
  limU: 'KiB/s',
  retries: 3,
  dyn: true,
  mps: 512,
  mpsU: 'KiB',
  ua: '',
  ssl: false,
  lm: false,
  track: true,
  dns: 'System DNS',
  proxy: 'none',
  port: 7070,
  key: 'tori_live_api_key_v2',
  cap: true,
  showSpeedGraph: true,
  compactRows: false,
  lowResourceMode: false,
  ultraFast: true,
  showDownloadPopup: 'always',
  alwaysOnTop: true,
  closeToTray: true,
};

const LEGACY_PLACEHOLDER = ['C:', 'Users', 'User', 'Downloads'].join('\\');

function createMemoryStorage(initial: Record<string, string> = {}) {
  const store = new Map<string, string>(Object.entries(initial));
  return {
    get: (k: string) => store.get(k) ?? null,
    set: (k: string, v: string) => {
      store.set(k, v);
    },
    dump: () => Object.fromEntries(store.entries()),
  };
}

describe('Clean-Install Default Download Directory Resolution', () => {
  beforeEach(() => {
    cleanup();
    localStorage.clear();
    tauriMocks.invoke.mockReset();
    tauriMocks.listen.mockClear();
    window.history.replaceState({}, '', '/');
  });

  it('01: Fresh install resolves actual non-User Windows Downloads directory before persisting settings', async () => {
    const callOrder: string[] = [];
    const aliceDownloads = 'C:\\Users\\Alice\\Downloads';
    const persisted: { value?: AppSettings } = {};
    const storage = createMemoryStorage();

    const result = await resolveStartupSettings(
      BASE_DEFAULTS,
      loadStoredSettingsSafe(storage.get, BASE_DEFAULTS),
      {
        getEngineSettings: async () => {
          callOrder.push('get_engine_settings');
          return null;
        },
        getDefaultDownloadDir: async () => {
          callOrder.push('get_default_download_dir');
          return aliceDownloads;
        },
        updateEngineSettings: async (next) => {
          callOrder.push('update_engine_settings');
          persisted.value = next;
        },
        storageGet: storage.get,
        storageSet: storage.set,
      }
    );

    expect(callOrder).toEqual([
      'get_engine_settings',
      'get_default_download_dir',
      'update_engine_settings',
    ]);
    expect(result.persistedToBackend).toBe(true);
    expect(result.dirResolutionError).toBeNull();
    expect(result.settings.dir).toBe(aliceDownloads);
    expect(persisted.value?.dir).toBe(aliceDownloads);
    expect(isLegacyPlaceholderDownloadDir(result.settings.dir)).toBe(false);
    expect(JSON.parse(storage.get('tori_settings_v2') || '{}').dir).toBe(aliceDownloads);
  });

  it('02: Preserves existing valid user-configured v1.0.9 download directory untouched across migrations', async () => {
    const customDir = 'D:\\MyToriArchive\\Files';
    const persisted: { value?: AppSettings } = {};
    let resolverCalls = 0;
    const storage = createMemoryStorage();

    const result = await resolveStartupSettings(
      BASE_DEFAULTS,
      { ...BASE_DEFAULTS },
      {
        getEngineSettings: async () => ({
          dir: customDir,
          con: 12,
          theme: 'light',
          accent: 'ocean',
          motion: true,
        }),
        getDefaultDownloadDir: async () => {
          resolverCalls += 1;
          return 'C:\\Users\\Alice\\Downloads';
        },
        updateEngineSettings: async (next) => {
          persisted.value = next;
        },
        storageGet: storage.get,
        storageSet: storage.set,
      }
    );

    expect(resolverCalls).toBe(0);
    expect(result.settings.dir).toBe(customDir);
    expect(result.settings.con).toBe(12);
    expect(result.settings.lowResourceMode).toBe(true);
    expect(persisted.value?.dir).toBe(customDir);
  });

  it('03: Replaces leaked legacy placeholder on non-User account while preserving real User account path', async () => {
    const storageNonUser = createMemoryStorage({
      tori_settings_v2: JSON.stringify({ dir: LEGACY_PLACEHOLDER }),
      tori_settings_v104_tray_migrated: 'true',
      tori_single_theme_migrated_v2: 'true',
    });

    // Synchronous localStorage load strips stale placeholder immediately
    const initialLoad = loadStoredSettingsSafe(storageNonUser.get, BASE_DEFAULTS);
    expect(initialLoad.dir).toBe('');

    const migratedNonUser = await resolveStartupSettings(BASE_DEFAULTS, initialLoad, {
      getEngineSettings: async () => ({
        dir: LEGACY_PLACEHOLDER,
        con: 16,
        closeToTray: true,
      }),
      getDefaultDownloadDir: async () => 'C:\\Users\\Bob\\Downloads',
      updateEngineSettings: async () => {},
      storageGet: storageNonUser.get,
      storageSet: storageNonUser.set,
    });
    expect(migratedNonUser.settings.dir).toBe('C:\\Users\\Bob\\Downloads');
    expect(migratedNonUser.persistedToBackend).toBe(true);

    // If the actual OS user genuinely resolves to C:\Users\User\Downloads, do not falsely clobber
    const storageActualUser = createMemoryStorage({
      tori_settings_v104_tray_migrated: 'true',
      tori_single_theme_migrated_v2: 'true',
    });
    const actualUserRes = await resolveStartupSettings(BASE_DEFAULTS, BASE_DEFAULTS, {
      getEngineSettings: async () => ({
        dir: LEGACY_PLACEHOLDER,
        con: 16,
        closeToTray: true,
      }),
      getDefaultDownloadDir: async () => LEGACY_PLACEHOLDER,
      updateEngineSettings: async () => {},
      storageGet: storageActualUser.get,
      storageSet: storageActualUser.set,
    });
    expect(actualUserRes.settings.dir).toBe(LEGACY_PLACEHOLDER);
    expect(actualUserRes.persistedToBackend).toBe(false);
  });

  it('04: Respects isolated QA TORI_DOWNLOADS_DIR default and preserves user changes on restart', async () => {
    const qaDownloadsDir = 'C:\\TORI-V2-QA-Build\\qa-profile-1\\downloads';
    let backendRecord: Record<string, unknown> | null = null;
    const storage = createMemoryStorage();

    // First launch (isolated QA profile)
    const firstBoot = await resolveStartupSettings(BASE_DEFAULTS, BASE_DEFAULTS, {
      getEngineSettings: async () => backendRecord,
      getDefaultDownloadDir: async () => qaDownloadsDir,
      updateEngineSettings: async (next) => {
        backendRecord = { ...next };
      },
      storageGet: storage.get,
      storageSet: storage.set,
    });
    expect(firstBoot.settings.dir).toBe(qaDownloadsDir);

    // Simulate user picking a subfolder in QA & restarting
    const customQaDir = `${qaDownloadsDir}\\CustomBatch`;
    backendRecord = { ...firstBoot.settings, dir: customQaDir };

    const secondBoot = await resolveStartupSettings(
      BASE_DEFAULTS,
      loadStoredSettingsSafe(storage.get, BASE_DEFAULTS),
      {
        getEngineSettings: async () => backendRecord,
        getDefaultDownloadDir: async () => qaDownloadsDir,
        updateEngineSettings: async (next) => {
          backendRecord = { ...next };
        },
        storageGet: storage.get,
        storageSet: storage.set,
      }
    );
    expect(secondBoot.settings.dir).toBe(customQaDir);
  });

  it('05: Handles directory resolution errors explicitly without persisting invalid placeholders', async () => {
    const updateSpy = vi.fn(async () => {});
    const storage = createMemoryStorage();

    const failedFresh = await resolveStartupSettings(BASE_DEFAULTS, BASE_DEFAULTS, {
      getEngineSettings: async () => null,
      getDefaultDownloadDir: async () => {
        throw new Error('USERPROFILE unset');
      },
      updateEngineSettings: updateSpy,
      storageGet: storage.get,
      storageSet: storage.set,
    });

    expect(updateSpy).not.toHaveBeenCalled();
    expect(failedFresh.persistedToBackend).toBe(false);
    expect(failedFresh.settings.dir).toBe('');
    expect(failedFresh.dirResolutionError).toContain('USERPROFILE unset');
    expect(storage.get('tori_settings_v2')).toBeNull();
  });

  it('06: Full App fresh launch resolves real user Downloads folder and submits download without Access Denied fallback', async () => {
    const user = userEvent.setup();
    const resolvedDir = 'C:\\Users\\Alice\\Downloads';
    let savedSettings: Record<string, unknown> | null = null;
    let submittedDest: string | undefined;

    tauriMocks.invoke.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      switch (cmd) {
        case 'get_app_version':
          return '2.0.0';
        case 'get_engine_settings':
          return savedSettings;
        case 'get_default_download_dir':
          return resolvedDir;
        case 'update_engine_settings':
          savedSettings = args?.settings as Record<string, unknown>;
          return null;
        case 'list_downloads':
          return [];
        case 'get_tasks_snapshot_v2':
          return [];
        case 'frontend_ready':
          return null;
        case 'take_pending_playlist_requests':
          return [];
        case 'classify_download_input_v2':
          return {
            raw_input: 'http://127.0.0.1:9999/test.bin',
            canonical_url: 'http://127.0.0.1:9999/test.bin',
            preliminary_kind: 'direct_http',
            recommended_action: 'download_directly',
            platform: null,
            warning: null,
            is_playlist_url: false,
            playlist_id: null,
          };
        case 'submit_direct_download_v2': {
          const req = args?.request as { destination?: string };
          submittedDest = req?.destination;
          return {
            id: 'job-1',
            filename: 'test.bin',
            url: 'http://127.0.0.1:9999/test.bin',
            resolved_url: 'http://127.0.0.1:9999/test.bin',
            target_path: `${req?.destination}\\Other\\test.bin`,
            temp_path: `${req?.destination}\\Other\\test.bin.tdm-part`,
            total_bytes: 1024,
            downloaded_bytes: 0,
            state: 'downloading',
            job_type: 'http_file',
            etag: null,
            last_modified: null,
            is_resumable: true,
            chunk_count: 1,
            priority: 'normal',
            error_message: null,
            created_at: new Date().toISOString(),
            updated_at: new Date().toISOString(),
            speed_bps: 0,
            eta_seconds: null,
          };
        }
        case 'open_progress_window':
          return null;
        default:
          return null;
      }
    });

    render(<App />);

    await waitFor(() => {
      expect(savedSettings?.dir).toBe(resolvedDir);
    });

    const urlInput = screen.getByLabelText('Paste your download link here');
    await user.type(urlInput, 'http://127.0.0.1:9999/test.bin');
    await user.click(screen.getByRole('button', { name: /Start Download/i }));

    await waitFor(() => {
      expect(submittedDest).toBe(resolvedDir);
    });
    expect(screen.queryByText('Add New Download')).toBeNull();
  });
});
