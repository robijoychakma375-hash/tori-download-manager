import React, { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { ToriIcon, ToriLogo } from './Icons';
import {
  fetchThirdPartyLicenses,
  openExternalUrl,
  type UpdateStatus,
} from '../updater';

interface AboutModalProps {
  isOpen: boolean;
  appVersion: string;
  updateStatus: UpdateStatus;
  onClose: () => void;
  onCheckForUpdates: () => void;
  onUpdateNow: () => void;
  onCancelUpdate?: () => void;
  onRestartNow: () => void;
  onOpenDataFolder: () => void;
}

const OFFICIAL_WEBSITE_URL: string | null = null;

export const AboutModal: React.FC<AboutModalProps> = ({
  isOpen,
  appVersion,
  updateStatus,
  onClose,
  onCheckForUpdates,
  onUpdateNow,
  onCancelUpdate,
  onRestartNow,
  onOpenDataFolder,
}) => {
  const [showLicenses, setShowLicenses] = useState(false);
  const [licensesText, setLicensesText] = useState<string | null>(null);
  const [showReleaseNotes, setShowReleaseNotes] = useState(false);

  useEffect(() => {
    if (!isOpen) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        if (showLicenses) {
          setShowLicenses(false);
        } else if (showReleaseNotes) {
          setShowReleaseNotes(false);
        } else {
          onClose();
        }
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [isOpen, onClose, showLicenses, showReleaseNotes]);

  if (!isOpen) return null;

  const handleViewLicenses = async () => {
    if (!licensesText) {
      const content = await fetchThirdPartyLicenses();
      setLicensesText(content);
    }
    setShowLicenses(true);
  };

  const handleOpenData = async () => {
    try {
      await invoke('open_data_folder');
    } catch {
      onOpenDataFolder();
    }
  };

  const pct =
    updateStatus.totalBytes > 0
      ? Math.min(100, Math.round((updateStatus.downloadedBytes / updateStatus.totalBytes) * 100))
      : 0;

  return (
    <>
      <div className="dim on" onClick={onClose} aria-hidden="true" />
      <div
        className="pop aw on"
        role="dialog"
        aria-modal="true"
        aria-labelledby="about-modal-title"
      >
        <div className="tbar">
          <ToriLogo size={22} variant="256" className="sm" alt="" />
          <span className="tt" id="about-modal-title">
            About
          </span>
          <span className="wc">
            <button
              type="button"
              className="wcb wcb-close"
              onClick={onClose}
              title="Close"
              aria-label="Close About dialog"
            >
              <svg viewBox="0 0 10 10" aria-hidden="true">
                <path d="M0 0l10 10M10 0L0 10" />
              </svg>
            </button>
          </span>
        </div>

        <div className="abt">
          <div className="lg2">
            <ToriLogo size={150} variant="512" />
          </div>

          <h2>
            Tori <b>Download Manager</b>
          </h2>
          <div className="mut">Version {appVersion}</div>
          <p>
            A fast, clean download manager for Windows with multi-thread acceleration,
            video grabbing and browser integration.
          </p>

          <div className="abt-links">
            <button
              type="button"
              className="link-btn"
              onClick={() => openExternalUrl('https://github.com/robijoychakma375-hash/tori-download-manager')}
            >
              GitHub
            </button>
            <span className="mut">·</span>
            <button
              type="button"
              className="link-btn"
              onClick={() => openExternalUrl('https://github.com/robijoychakma375-hash/tori-download-manager/releases')}
            >
              Releases
            </button>
            <span className="mut">·</span>
            <button type="button" className="link-btn" onClick={() => setShowReleaseNotes(true)}>
              Release notes
            </button>
            <span className="mut">·</span>
            <button type="button" className="link-btn" onClick={handleViewLicenses}>
              Licenses
            </button>
            {OFFICIAL_WEBSITE_URL && (
              <>
                <span className="mut">·</span>
                <button
                  type="button"
                  className="link-btn"
                  onClick={() => openExternalUrl(OFFICIAL_WEBSITE_URL)}
                >
                  Website
                </button>
              </>
            )}
          </div>

          <div className="auc">
            {(updateStatus.state === 'idle' || updateStatus.state === 'up_to_date') && (
              <div className="aup ok">
                <ToriIcon name="done" />
                <span>You are up to date</span>
              </div>
            )}

            {updateStatus.state === 'checking' && (
              <div className="aup">
                <span className="mut">Checking for updates…</span>
              </div>
            )}

            {updateStatus.state === 'available' && (
              <div className="aup">
                <b>Version {updateStatus.newVersion} is available</b>
                {updateStatus.releaseNotes ? (
                  <div className="aup-notes">{updateStatus.releaseNotes}</div>
                ) : (
                  <ul>
                    <li>Updated download reliability and performance fixes</li>
                    <li>Click Update now to download and verify signature</li>
                  </ul>
                )}
                <button type="button" className="bt def" onClick={onUpdateNow}>
                  Update now
                </button>
              </div>
            )}

            {updateStatus.state === 'downloading' && (
              <div className="aup">
                <b>Downloading update {updateStatus.newVersion || ''}</b>
                <div className="ubar" style={{ marginTop: 8 }}>
                  <i style={{ width: `${pct}%` }} />
                </div>
                <div className="rw2">
                  <span className="mut">Downloading… {pct}%</span>
                  {onCancelUpdate && (
                    <button type="button" className="bt" onClick={onCancelUpdate}>
                      Cancel
                    </button>
                  )}
                </div>
              </div>
            )}

            {updateStatus.state === 'ready' && (
              <div className="aup">
                <b>Update {updateStatus.newVersion || ''} is ready</b>
                <p style={{ margin: '6px 0 10px', textAlign: 'left' }}>
                  Restart Tori to finish installing.
                </p>
                <button type="button" className="bt def" onClick={onRestartNow}>
                  Restart now
                </button>
              </div>
            )}

            {updateStatus.state === 'blocked_active_downloads' && (
              <div className="aup">
                <b style={{ color: 'var(--pink)' }}>Active downloads in progress</b>
                <p style={{ margin: '6px 0 10px', textAlign: 'left' }}>
                  Pause or finish {updateStatus.activeDownloadsCount} active download(s) before
                  restarting to install the update.
                </p>
                <button type="button" className="bt def" onClick={onRestartNow}>
                  Retry Restart
                </button>
              </div>
            )}

            {updateStatus.state === 'error' && (
              <div className="aup">
                <b style={{ color: 'var(--pink)' }}>Update check failed</b>
                <p style={{ margin: '6px 0 10px', textAlign: 'left' }}>
                  {updateStatus.errorMessage}
                </p>
                <button type="button" className="bt" onClick={onCheckForUpdates}>
                  Try again
                </button>
              </div>
            )}
          </div>

          <div className="abb">
            <button
              type="button"
              className="bt"
              onClick={onCheckForUpdates}
              disabled={updateStatus.state === 'checking' || updateStatus.state === 'downloading'}
            >
              {updateStatus.state === 'checking' ? 'Checking…' : 'Check for updates'}
            </button>
            <button type="button" className="bt" onClick={handleOpenData}>
              Open data folder
            </button>
          </div>

          <div className="cpy">© 2026 Tori Download Manager</div>
        </div>
      </div>

      {showLicenses && (
        <>
          <div className="dim on" style={{ zIndex: 45 }} onClick={() => setShowLicenses(false)} />
          <div className="pop sub-pop on" style={{ zIndex: 50 }} role="dialog" aria-modal="true">
            <div className="tbar">
              <ToriLogo size={20} variant="256" className="sm" alt="" />
              <span className="tt">Open-Source &amp; Third-Party Licenses</span>
              <span className="wc">
                <button
                  type="button"
                  className="wcb wcb-close"
                  onClick={() => setShowLicenses(false)}
                  aria-label="Close Licenses"
                >
                  <svg viewBox="0 0 10 10" aria-hidden="true">
                    <path d="M0 0l10 10M10 0L0 10" />
                  </svg>
                </button>
              </span>
            </div>
            <div className="sub-pop-body">
              <pre className="sub-pop-pre">
                {licensesText || 'Loading third-party license notices…'}
              </pre>
              <div className="sub-pop-foot">
                <button type="button" className="bt def" onClick={() => setShowLicenses(false)}>
                  Close
                </button>
              </div>
            </div>
          </div>
        </>
      )}

      {showReleaseNotes && (
        <>
          <div
            className="dim on"
            style={{ zIndex: 45 }}
            onClick={() => setShowReleaseNotes(false)}
          />
          <div className="pop sub-pop on" style={{ zIndex: 50 }} role="dialog" aria-modal="true">
            <div className="tbar">
              <ToriLogo size={20} variant="256" className="sm" alt="" />
              <span className="tt">Release Notes v{appVersion}</span>
              <span className="wc">
                <button
                  type="button"
                  className="wcb wcb-close"
                  onClick={() => setShowReleaseNotes(false)}
                  aria-label="Close Release Notes"
                >
                  <svg viewBox="0 0 10 10" aria-hidden="true">
                    <path d="M0 0l10 10M10 0L0 10" />
                  </svg>
                </button>
              </span>
            </div>
            <div className="sub-pop-body">
              <pre className="sub-pop-pre">
                {`TORI Download System V2 (v${appVersion})
• Additive SQLite evolution preserving download history, chunk checkpoints, and .tdm-part payloads
• Multi-strategy media discovery & immutable TaskPlanner with SSRF-safe thumbnail caching
• Bounded TransferEngine V2 with supervised FFmpeg/FFprobe muxing and multi-stage progress
• Strict WebView2 Content Security Policy and hardened Windows Named Pipe DACL + localhost rate limiting
• Full compatibility with TORI Browser Companion across Chrome, Edge, and Firefox`}
              </pre>
              <div className="sub-pop-foot">
                <button
                  type="button"
                  className="bt def"
                  onClick={() => setShowReleaseNotes(false)}
                >
                  Close
                </button>
              </div>
            </div>
          </div>
        </>
      )}
    </>
  );
};
