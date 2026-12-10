import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { open } from '@tauri-apps/plugin-dialog';
import type { AppSettings } from '../types';
import { SectionChip, ToriIcon, type ToriIconName } from './Icons';
import { ToggleSwitch } from './ToggleSwitch';
import { ExternalToolsPanel } from './ExternalToolsPanel';
import type { UpdateStatus } from '../updater';

export type SettingsSectionKey =
  | 'appearance'
  | 'engine'
  | 'integration'
  | 'tools'
  | 'updates';

interface SettingsPageProps {
  settings: AppSettings;
  defaultDirError?: string | null;
  appVersion: string;
  updateStatus: UpdateStatus;
  initialSection?: SettingsSectionKey;
  onUpdateSettings: (newSettings: AppSettings) => void;
  onCheckForUpdates: () => void;
  onUpdateNow: () => void;
  onRestartNow: () => void;
  onOpenAbout: () => void;
  onFlash: (msg: string) => void;
}

interface SectionMeta {
  key: SettingsSectionKey;
  title: string;
  subtitle: string;
  icon: ToriIconName;
  color: string;
}

const SECTIONS: SectionMeta[] = [
  {
    key: 'appearance',
    title: 'Appearance',
    subtitle: 'Layout & performance',
    icon: 'pal',
    color: '#a855f7',
  },
  {
    key: 'engine',
    title: 'Download Engine',
    subtitle: 'Speed, threads & network',
    icon: 'bolt',
    color: '#ff3b5c',
  },
  {
    key: 'integration',
    title: 'Browser Integration',
    subtitle: 'Extension & API key',
    icon: 'lnk',
    color: '#38bdf8',
  },
  {
    key: 'tools',
    title: 'External Tools',
    subtitle: 'yt-dlp, FFmpeg & updates',
    icon: 'tools',
    color: '#f59e0b',
  },
  {
    key: 'updates',
    title: 'Updates',
    subtitle: 'Version & auto-update',
    icon: 'up',
    color: '#22c55e',
  },
];

export const SettingsPage: React.FC<SettingsPageProps> = ({
  settings,
  defaultDirError = null,
  appVersion,
  updateStatus,
  initialSection = 'engine',
  onUpdateSettings,
  onCheckForUpdates,
  onUpdateNow,
  onRestartNow,
  onOpenAbout,
  onFlash,
}) => {
  const [activeSection, setActiveSection] = useState<SettingsSectionKey>(initialSection);
  const [prevInitialSection, setPrevInitialSection] = useState(initialSection);
  if (initialSection !== prevInitialSection) {
    setPrevInitialSection(initialSection);
    setActiveSection(initialSection);
  }
  const [searchQuery, setSearchQuery] = useState('');
  const [showApiKey, setShowApiKey] = useState(false);
  const [hostStatus, setHostStatus] = useState<string | null>(null);

  const settingsRef = useRef(settings);
  const onUpdateRef = useRef(onUpdateSettings);

  useEffect(() => {
    settingsRef.current = settings;
    onUpdateRef.current = onUpdateSettings;
  }, [settings, onUpdateSettings]);

  const update = <K extends keyof AppSettings>(key: K, value: AppSettings[K]) => {
    const next = { ...settingsRef.current, [key]: value };
    settingsRef.current = next;
    onUpdateRef.current(next);
  };

  useEffect(() => {
    if (activeSection !== 'integration' && !searchQuery.trim()) return;
    let active = true;
    invoke<{ port: number; active_port: number; token: string }>('get_browser_integration_info')
      .then((info) => {
        if (!active || !info) return;
        const cur = settingsRef.current;
        const nextKey = info.token || cur.key;
        const nextPort = info.active_port || cur.port;
        if (nextKey !== cur.key || nextPort !== cur.port) {
          onUpdateRef.current({
            ...cur,
            key: nextKey,
            port: nextPort,
          });
        }
      })
      .catch(() => {});
    return () => {
      active = false;
    };
  }, [activeSection, searchQuery]);

  const handleRegisterHost = async () => {
    try {
      await invoke('register_native_host');
      setHostStatus('Native host registered for Chrome, Edge & Firefox.');
      onFlash('Native host registered');
      setTimeout(() => setHostStatus(null), 3000);
    } catch (err) {
      setHostStatus(`Registration failed: ${String(err)}`);
    }
  };

  const handleCopyKey = () => {
    try {
      navigator.clipboard.writeText(settings.key || '');
      onFlash('API key copied');
    } catch {
      onFlash('Could not copy API key');
    }
  };

  const handleRegenKey = async () => {
    try {
      const newKey = await invoke<string>('regenerate_pairing_token');
      update('key', newKey);
      onFlash('New API key generated');
    } catch {
      onFlash('Failed to generate API key');
    }
  };

  const handleCycleProxy = () => {
    const list = ['none', 'system', 'manual'];
    const curIdx = list.indexOf(settings.proxy || 'none');
    const next = list[(curIdx + 1) % list.length];
    update('proxy', next);
  };

  const handleCycleDns = () => {
    const list = ['System DNS', 'Cloudflare (1.1.1.1)', 'Google (8.8.8.8)'];
    const curIdx = list.indexOf(settings.dns || 'System DNS');
    const next = list[(curIdx + 1) % list.length];
    update('dns', next);
  };

  const proxySubtitle =
    settings.proxy === 'system'
      ? 'System proxy will be used'
      : settings.proxy === 'manual'
        ? 'Manual proxy configured'
        : 'No Proxy will be used';

  const normalizedQuery = searchQuery.trim().toLowerCase();
  const isSearching = normalizedQuery.length > 0;

  const matchesSearch = useCallback(
    (...terms: string[]) => {
      if (!normalizedQuery) return true;
      return terms.some((t) => t.toLowerCase().includes(normalizedQuery));
    },
    [normalizedQuery]
  );

  const hasUpdateDot =
    updateStatus.state === 'available' ||
    updateStatus.state === 'downloading' ||
    updateStatus.state === 'ready';

  const visibleSections = useMemo(() => {
    if (!isSearching) {
      return SECTIONS.filter((s) => s.key === activeSection);
    }
    return SECTIONS.filter((sec) => {
      switch (sec.key) {
        case 'appearance':
          return matchesSearch(
            'appearance',
            'show speed graph',
            'live speed wave footer',
            'compact list rows',
            'low resource mode glow effects cpu ram'
          );
        case 'engine':
          return matchesSearch(
            'download engine',
            'default download folder',
            'use category by default',
            'show download popup',
            'progress window always on top',
            'close to system tray',
            'global speed limiter limit',
            'thread count',
            'maximum concurrent downloads',
            'maximum download retries',
            'dynamic part creation',
            'minimum part size',
            'per host settings',
            'use proxy',
            'dns',
            'default user-agent',
            'ignore ssl certificates',
            'last-modified time',
            'track deleted files on disk'
          );
        case 'integration':
          return matchesSearch(
            'browser integration',
            'enable browser integration',
            'server port',
            'api key',
            'native messaging host',
            'chromium extension id',
            'firefox add-on id'
          );
        case 'tools':
          return matchesSearch('external tools', 'yt-dlp', 'ffmpeg', 'ffprobe');
        case 'updates':
          return matchesSearch(
            'updates',
            'current version',
            'status',
            'check for updates automatically',
            'release notes'
          );
      }
    });
  }, [activeSection, isSearching, matchesSearch]);

  const updatePct =
    updateStatus.totalBytes > 0
      ? Math.min(100, Math.round((updateStatus.downloadedBytes / updateStatus.totalBytes) * 100))
      : 0;

  const renderSectionContent = (key: SettingsSectionKey) => {
    switch (key) {
      case 'appearance': {
        const rows = [
          matchesSearch('show speed graph', 'live speed wave footer') && (
            <div className="sr" key="graph">
              <div>
                <b>Show speed graph</b>
                <small>The live speed wave in the footer</small>
              </div>
              <div className="c">
                <ToggleSwitch
                  checked={settings.showSpeedGraph !== false}
                  onChange={(checked) => update('showSpeedGraph', checked)}
                  ariaLabel="Show speed graph"
                />
              </div>
            </div>
          ),
          matchesSearch('compact list rows', 'show more downloads on screen') && (
            <div className="sr" key="compact">
              <div>
                <b>Compact list rows</b>
                <small>Show more downloads on screen</small>
              </div>
              <div className="c">
                <ToggleSwitch
                  checked={Boolean(settings.compactRows)}
                  onChange={(checked) => update('compactRows', checked)}
                  ariaLabel="Compact list rows"
                />
              </div>
            </div>
          ),
          matchesSearch('low resource mode', 'glow effects cpu ram') && (
            <div className="sr" key="lite">
              <div>
                <b>Low resource mode</b>
                <small>Turns off the glow effects for the lowest CPU and RAM use</small>
              </div>
              <div className="c">
                <ToggleSwitch
                  checked={Boolean(settings.lowResourceMode)}
                  onChange={(checked) => update('lowResourceMode', checked)}
                  ariaLabel="Low resource mode"
                />
              </div>
            </div>
          ),
        ].filter(Boolean);

        if (rows.length === 0) return null;
        return <div className="sc">{rows}</div>;
      }

      case 'engine': {
        const card1 = [
          matchesSearch('default download folder', 'dir', settings.dir) && (
            <div className="sr" key="dir">
              <div>
                <b>Default Download Folder</b>
                {settings.dir?.trim() ? (
                  <small>"{settings.dir}" will be used</small>
                ) : (
                  <small style={defaultDirError ? { color: 'var(--bad)' } : undefined}>
                    {defaultDirError || 'No default folder set — choose a download folder'}
                  </small>
                )}
              </div>
              <div className="c">
                <input
                  className="in2"
                  value={settings.dir}
                  onChange={(e) => update('dir', e.target.value)}
                  style={{ width: 220 }}
                  aria-label="Default Download Folder"
                />
                <button
                  type="button"
                  className="bt"
                  onClick={async () => {
                    try {
                      const selected = await open({
                        directory: true,
                        multiple: false,
                        defaultPath: settings.dir?.trim() ? settings.dir : undefined,
                      });
                      if (selected && typeof selected === 'string') {
                        update('dir', selected);
                      }
                    } catch {
                      onFlash('Could not open folder picker');
                    }
                  }}
                >
                  Choose…
                </button>
              </div>
            </div>
          ),
          matchesSearch('use category by default', 'sort') && (
            <div className="sr" key="sort">
              <div>
                <b>Use Category By Default</b>
                <small>{settings.sort ? 'Enabled' : 'Disabled'}</small>
              </div>
              <div className="c">
                <ToggleSwitch
                  checked={settings.sort}
                  onChange={(checked) => update('sort', checked)}
                  ariaLabel="Use Category By Default"
                />
              </div>
            </div>
          ),
          matchesSearch('show download popup', 'progress window') && (
            <div className="sr" key="popup-mode">
              <div>
                <b>Show Download Popup</b>
                <small>
                  {settings.showDownloadPopup === 'never'
                    ? 'Never show progress window automatically'
                    : settings.showDownloadPopup === 'on_start'
                      ? 'Show progress window on start only'
                      : 'Always show download progress window'}
                </small>
              </div>
              <div className="c">
                <select
                  className="in2"
                  value={settings.showDownloadPopup || 'always'}
                  onChange={(e) =>
                    update('showDownloadPopup', e.target.value as 'always' | 'on_start' | 'never')
                  }
                  style={{ width: 132 }}
                  aria-label="Show Download Popup"
                >
                  <option value="always">Always</option>
                  <option value="on_start">On start only</option>
                  <option value="never">Never</option>
                </select>
              </div>
            </div>
          ),
          matchesSearch('progress window always on top', 'topmost') && (
            <div className="sr" key="aot">
              <div>
                <b>Progress Window Always on Top</b>
                <small>
                  {settings.alwaysOnTop !== false
                    ? 'Keep download popup windows above other windows'
                    : 'Allow download popup windows behind other windows'}
                </small>
              </div>
              <div className="c">
                <ToggleSwitch
                  checked={settings.alwaysOnTop !== false}
                  onChange={(checked) => update('alwaysOnTop', checked)}
                  ariaLabel="Progress Window Always on Top"
                />
              </div>
            </div>
          ),
          matchesSearch('close to system tray', 'tray') && (
            <div className="sr" key="tray">
              <div>
                <b>Close to System Tray</b>
                <small>
                  {settings.closeToTray !== false
                    ? 'Keep TORI running in the background when window is closed'
                    : 'Exit application when window is closed'}
                </small>
              </div>
              <div className="c">
                <ToggleSwitch
                  checked={settings.closeToTray !== false}
                  onChange={(checked) => update('closeToTray', checked)}
                  ariaLabel="Close to System Tray"
                />
              </div>
            </div>
          ),
        ].filter(Boolean);

        const card2 = [
          matchesSearch('global speed limiter', 'unlimited') && (
            <div className="sr" key="lm">
              <div>
                <b>Global Speed Limiter</b>
                <small>{settings.limMode === 'on' ? 'Limited' : 'Unlimited'}</small>
              </div>
              <div className="c">
                <select
                  className="in2"
                  value={settings.limMode}
                  onChange={(e) => update('limMode', e.target.value as 'off' | 'on')}
                  style={{ width: 112 }}
                  aria-label="Global Speed Limiter"
                >
                  <option value="off">Disabled</option>
                  <option value="on">Enabled</option>
                </select>
              </div>
            </div>
          ),
          matchesSearch('global speed limit', 'kib/s', 'mib/s') && (
            <div className={`sr ${settings.limMode !== 'on' ? 'dis' : ''}`} key="lv">
              <div>
                <b>Global Speed Limit</b>
                <small>
                  {settings.limV.toFixed(2)} {settings.limU}
                </small>
              </div>
              <div className="c">
                <input
                  className="in2"
                  type="number"
                  min={1}
                  value={settings.limV}
                  onChange={(e) => update('limV', parseFloat(e.target.value) || 1)}
                  disabled={settings.limMode !== 'on'}
                  style={{ width: 90 }}
                  aria-label="Global Speed Limit Value"
                />
                <select
                  className="in2"
                  value={settings.limU}
                  onChange={(e) => update('limU', e.target.value as 'KiB/s' | 'MiB/s')}
                  disabled={settings.limMode !== 'on'}
                  style={{ width: 88 }}
                  aria-label="Global Speed Limit Unit"
                >
                  <option value="KiB/s">KiB/s</option>
                  <option value="MiB/s">MiB/s</option>
                </select>
              </div>
            </div>
          ),
          matchesSearch('thread count', 'threads') && (
            <div className="sr" key="con">
              <div>
                <b>Thread Count</b>
                <small>A download can have up to {settings.con} threads</small>
              </div>
              <div className="c">
                <input
                  className="in2"
                  type="number"
                  min={1}
                  max={32}
                  value={settings.con}
                  onChange={(e) => update('con', parseInt(e.target.value, 10) || 16)}
                  style={{ width: 72 }}
                  aria-label="Thread Count"
                />
              </div>
            </div>
          ),
          matchesSearch('maximum concurrent downloads') && (
            <div className="sr" key="maxa">
              <div>
                <b>Maximum Concurrent Downloads</b>
                <small>{settings.maxa} active jobs maximum</small>
              </div>
              <div className="c">
                <input
                  className="in2"
                  type="number"
                  min={1}
                  max={20}
                  value={settings.maxa}
                  onChange={(e) => update('maxa', parseInt(e.target.value, 10) || 4)}
                  style={{ width: 72 }}
                  aria-label="Maximum Concurrent Downloads"
                />
              </div>
            </div>
          ),
          matchesSearch('maximum download retries', 'retry') && (
            <div className="sr" key="retries">
              <div>
                <b>Maximum Download Retries</b>
                <small>Failed downloads will be retried {settings.retries} time(s)</small>
              </div>
              <div className="c">
                <input
                  className="in2"
                  type="number"
                  min={0}
                  max={20}
                  value={settings.retries}
                  onChange={(e) => update('retries', parseInt(e.target.value, 10) || 0)}
                  style={{ width: 72 }}
                  aria-label="Maximum Download Retries"
                />
              </div>
            </div>
          ),
          matchesSearch('dynamic part creation') && (
            <div className="sr" key="dyn">
              <div>
                <b>Dynamic Part Creation</b>
                <small>{settings.dyn ? 'Enabled' : 'Disabled'}</small>
              </div>
              <div className="c">
                <ToggleSwitch
                  checked={settings.dyn}
                  onChange={(checked) => update('dyn', checked)}
                  ariaLabel="Dynamic Part Creation"
                />
              </div>
            </div>
          ),
          matchesSearch('minimum part size') && (
            <div className="sr" key="mps">
              <div>
                <b>Minimum Part Size</b>
                <small>
                  {(settings.mps || 512).toFixed(2)} {settings.mpsU || 'KiB'}
                </small>
              </div>
              <div className="c">
                <input
                  className="in2"
                  type="number"
                  min={1}
                  value={settings.mps || 512}
                  onChange={(e) => update('mps', parseFloat(e.target.value) || 512)}
                  style={{ width: 90 }}
                  aria-label="Minimum Part Size"
                />
                <select
                  className="in2"
                  value={settings.mpsU || 'KiB'}
                  onChange={(e) => update('mpsU', e.target.value as 'KiB' | 'MiB')}
                  style={{ width: 84 }}
                  aria-label="Minimum Part Size Unit"
                >
                  <option value="KiB">KiB</option>
                  <option value="MiB">MiB</option>
                </select>
              </div>
            </div>
          ),
        ].filter(Boolean);

        const card3 = [
          matchesSearch('per host settings', 'domain') && (
            <div className="sr" key="host">
              <div>
                <b>Per Host Settings</b>
                <small>Default engine thread &amp; speed rules active per domain</small>
              </div>
              <div className="c">
                <button
                  type="button"
                  className="bt"
                  onClick={() => onFlash('Using global per-host thread policy')}
                >
                  Change
                </button>
              </div>
            </div>
          ),
        ].filter(Boolean);

        const card4 = [
          matchesSearch('use proxy', proxySubtitle) && (
            <div className="sr" key="proxy">
              <div>
                <b>Use Proxy</b>
                <small>{proxySubtitle}</small>
              </div>
              <div className="c">
                <button type="button" className="bt" onClick={handleCycleProxy}>
                  Change Proxy
                </button>
              </div>
            </div>
          ),
          matchesSearch('dns', settings.dns || 'system dns') && (
            <div className="sr" key="dns">
              <div>
                <b>DNS</b>
                <small>{settings.dns || 'System DNS'}</small>
              </div>
              <div className="c">
                <button type="button" className="bt" onClick={handleCycleDns}>
                  Change
                </button>
              </div>
            </div>
          ),
          matchesSearch('default user-agent', 'user agent') && (
            <div className="sr" key="ua">
              <div>
                <b>Default User-Agent</b>
                <small>{settings.ua ? 'Custom' : 'Disabled'}</small>
              </div>
              <div className="c">
                <input
                  className="in2"
                  value={settings.ua}
                  onChange={(e) => update('ua', e.target.value)}
                  placeholder="Default"
                  style={{ width: 250 }}
                  aria-label="Default User-Agent"
                />
              </div>
            </div>
          ),
          matchesSearch('ignore ssl certificates') && (
            <div className="sr" key="ssl">
              <div>
                <b>Ignore SSL Certificates</b>
                <small>{settings.ssl ? 'Enabled' : 'Disabled'}</small>
              </div>
              <div className="c">
                <ToggleSwitch
                  checked={settings.ssl}
                  onChange={(checked) => update('ssl', checked)}
                  ariaLabel="Ignore SSL Certificates"
                />
              </div>
            </div>
          ),
          matchesSearch("use server's last-modified time") && (
            <div className="sr" key="lm">
              <div>
                <b>Use Server&apos;s Last-Modified Time</b>
                <small>{settings.lm ? 'Enabled' : 'Disabled'}</small>
              </div>
              <div className="c">
                <ToggleSwitch
                  checked={settings.lm}
                  onChange={(checked) => update('lm', checked)}
                  ariaLabel="Use Server's Last-Modified Time"
                />
              </div>
            </div>
          ),
        ].filter(Boolean);

        const card5 = [
          matchesSearch('track deleted files on disk') && (
            <div className="sr" key="track">
              <div>
                <b>Track Deleted Files On Disk</b>
                <small>{settings.track ? 'Enabled' : 'Disabled'}</small>
              </div>
              <div className="c">
                <ToggleSwitch
                  checked={settings.track}
                  onChange={(checked) => update('track', checked)}
                  ariaLabel="Track Deleted Files On Disk"
                />
              </div>
            </div>
          ),
        ].filter(Boolean);

        return (
          <>
            {card1.length > 0 && <div className="sc">{card1}</div>}
            {card2.length > 0 && <div className="sc">{card2}</div>}
            {card3.length > 0 && <div className="sc">{card3}</div>}
            {card4.length > 0 && <div className="sc">{card4}</div>}
            {card5.length > 0 && <div className="sc">{card5}</div>}
          </>
        );
      }

      case 'integration': {
        const disabled = settings.cap === false;
        const card1 = [
          matchesSearch('enable browser integration', 'extension') && (
            <div className="sr" key="cap">
              <div>
                <b>Enable Browser Integration</b>
                <small>{settings.cap !== false ? 'Enabled' : 'Disabled'}</small>
              </div>
              <div className="c">
                <ToggleSwitch
                  checked={settings.cap !== false}
                  onChange={(checked) => update('cap', checked)}
                  ariaLabel="Enable Browser Integration"
                />
              </div>
            </div>
          ),
          matchesSearch('server port', '127.0.0.1') && (
            <div className={`sr ${disabled ? 'dis' : ''}`} key="port">
              <div>
                <b>Server Port</b>
                <small>Listening on 127.0.0.1:{settings.port || 6800}</small>
              </div>
              <div className="c">
                <input
                  className="in2"
                  type="number"
                  min={1024}
                  max={65535}
                  value={settings.port || 6800}
                  onChange={(e) => update('port', parseInt(e.target.value, 10) || 6800)}
                  disabled={disabled}
                  style={{ width: 100 }}
                  aria-label="Server Port"
                />
              </div>
            </div>
          ),
          matchesSearch('api key', 'token') && (
            <div className={`sr sr-col ${disabled ? 'dis' : ''}`} key="key" id="r-key">
              <div>
                <b>API Key</b>
                <small>Paste this key into the browser extension to connect it</small>
              </div>
              <div className="c">
                <input
                  className="in2"
                  type={showApiKey ? 'text' : 'password'}
                  readOnly
                  value={settings.key || ''}
                  disabled={disabled}
                  style={{
                    fontFamily: 'ui-monospace, Consolas, monospace',
                    fontSize: 12,
                  }}
                  aria-label="Browser Integration API Key"
                />
                <button type="button" className="bt" onClick={() => setShowApiKey((v) => !v)}>
                  {showApiKey ? 'Hide' : 'Show'}
                </button>
                <button type="button" className="bt" onClick={handleCopyKey}>
                  Copy
                </button>
                <button type="button" className="bt" onClick={handleRegenKey}>
                  Regenerate
                </button>
              </div>
            </div>
          ),
        ].filter(Boolean);

        const card2 = [
          matchesSearch('native messaging host', 'chrome edge firefox') && (
            <div className="sr" key="host-reg">
              <div>
                <b>Native Messaging Host</b>
                <small>Registered for Chrome, Edge &amp; Firefox HKCU Registry</small>
              </div>
              <div className="c">
                <button type="button" className="bt" onClick={handleRegisterHost}>
                  Re-register Host
                </button>
              </div>
            </div>
          ),
          matchesSearch('chromium extension id') && (
            <div className="sr" key="chrome-id">
              <div>
                <b>Chromium Extension ID</b>
                <small style={{ fontFamily: 'ui-monospace, Consolas, monospace' }}>
                  jfnfgmcbgapcpieaonbaolgebjaejcdm
                </small>
              </div>
              <div className="c">
                <span className="ok" style={{ fontWeight: 600 }}>
                  Pinned
                </span>
              </div>
            </div>
          ),
          matchesSearch('firefox add-on id') && (
            <div className="sr" key="ff-id">
              <div>
                <b>Firefox Add-on ID</b>
                <small style={{ fontFamily: 'ui-monospace, Consolas, monospace' }}>
                  tori-download-manager@toridm.org
                </small>
              </div>
              <div className="c">
                <span className="ok" style={{ fontWeight: 600 }}>
                  Pinned
                </span>
              </div>
            </div>
          ),
        ].filter(Boolean);

        return (
          <>
            {card1.length > 0 && <div className="sc">{card1}</div>}
            {card2.length > 0 && <div className="sc">{card2}</div>}
            {hostStatus && <div className="mut" style={{ fontSize: 12 }}>{hostStatus}</div>}
          </>
        );
      }

      case 'tools':
        return <ExternalToolsPanel onFlash={onFlash} />;

      case 'updates': {
        const statusDesc =
          updateStatus.state === 'checking'
            ? 'Checking for updates…'
            : updateStatus.state === 'available'
              ? `Version ${updateStatus.newVersion} is available`
              : updateStatus.state === 'downloading'
                ? `Downloading version ${updateStatus.newVersion || ''} (${updatePct}%)`
                : updateStatus.state === 'ready'
                  ? 'Ready to install. Restart Tori.'
                  : updateStatus.state === 'blocked_active_downloads'
                    ? `Waiting on ${updateStatus.activeDownloadsCount} active download(s)`
                    : updateStatus.state === 'error'
                      ? updateStatus.errorMessage || 'Unable to check for updates'
                      : 'You are up to date';

        const card1 = [
          matchesSearch('current version', appVersion) && (
            <div className="sr" key="ver">
              <div>
                <b>Current version</b>
                <small>Tori Download Manager</small>
              </div>
              <div className="c">
                <b>v{appVersion}</b>
              </div>
            </div>
          ),
          matchesSearch('status', 'check now', 'update') && (
            <div className="sr" key="ust">
              <div>
                <b>Status</b>
                <small>{statusDesc}</small>
              </div>
              <div className="c">
                {(updateStatus.state === 'idle' ||
                  updateStatus.state === 'up_to_date' ||
                  updateStatus.state === 'error') && (
                  <button type="button" className="bt" onClick={onCheckForUpdates}>
                    Check now
                  </button>
                )}
                {updateStatus.state === 'checking' && (
                  <button type="button" className="bt" disabled>
                    Checking…
                  </button>
                )}
                {updateStatus.state === 'available' && (
                  <button type="button" className="bt def" onClick={onUpdateNow}>
                    Update now
                  </button>
                )}
                {updateStatus.state === 'downloading' && (
                  <span className="mut" style={{ fontVariantNumeric: 'tabular-nums' }}>
                    {updatePct}%
                  </span>
                )}
                {(updateStatus.state === 'ready' ||
                  updateStatus.state === 'blocked_active_downloads') && (
                  <button type="button" className="bt def" onClick={onRestartNow}>
                    Restart now
                  </button>
                )}
              </div>
            </div>
          ),
        ].filter(Boolean);

        const card2 = [
          matchesSearch('check for updates automatically') && (
            <div className="sr" key="autochk">
              <div>
                <b>Check for updates automatically</b>
                <small>Looks for a new version daily when Tori runs</small>
              </div>
              <div className="c">
                <ToggleSwitch
                  checked={settings.autoCheckUpdates !== false}
                  onChange={(checked) => update('autoCheckUpdates', checked)}
                  ariaLabel="Check for updates automatically"
                />
              </div>
            </div>
          ),
          matchesSearch('release notes', 'about') && (
            <div className="sr" key="relnotes">
              <div>
                <b>Release notes &amp; third-party notices</b>
                <small>Inspect changelog and open-source licenses</small>
              </div>
              <div className="c">
                <button type="button" className="bt" onClick={onOpenAbout}>
                  Open About
                </button>
              </div>
            </div>
          ),
        ].filter(Boolean);

        return (
          <>
            {card1.length > 0 && <div className="sc">{card1}</div>}
            {card2.length > 0 && <div className="sc">{card2}</div>}
          </>
        );
      }
    }
  };

  return (
    <section className="sw on" aria-label="Settings">
      <div className="shd">
        <div>
          <h1>Settings</h1>
          <span className="mut">Customize Tori to work the way you like</span>
        </div>

        <div className="sq">
          <ToriIcon name="search" />
          <input
            type="search"
            value={searchQuery}
            onChange={(e) => setSearchQuery(e.target.value)}
            placeholder="Search settings"
            aria-label="Search settings"
          />
        </div>
      </div>

      <div className="sbox">
        <div className="snav" role="tablist" aria-label="Settings Categories">
          {SECTIONS.map((sec) => {
            const isSelected = sec.key === activeSection && !isSearching;
            return (
              <button
                key={sec.key}
                type="button"
                role="tab"
                aria-selected={isSelected}
                data-st={sec.key}
                className={`sn ${isSelected ? 'on' : ''}`}
                onClick={() => {
                  setActiveSection(sec.key);
                  setSearchQuery('');
                }}
              >
                <SectionChip icon={sec.icon} color={sec.color} />
                <div>
                  <b>{sec.title}</b>
                  <small>{sec.subtitle}</small>
                </div>
                {sec.key === 'updates' && hasUpdateDot && <u aria-label="Update available" />}
              </button>
            );
          })}
        </div>

        <div className="scon">
          {visibleSections.length === 0 ? (
            <div className="emp">No settings matching "{searchQuery}"</div>
          ) : (
            visibleSections.map((sec) => (
              <div className="sec" key={sec.key}>
                <div className="sh2">
                  <SectionChip icon={sec.icon} color={sec.color} large />
                  <div>
                    <h2>{sec.title}</h2>
                    {!isSearching && <small>{sec.subtitle}</small>}
                  </div>
                </div>
                {renderSectionContent(sec.key)}
              </div>
            ))
          )}
        </div>
      </div>
    </section>
  );
};
