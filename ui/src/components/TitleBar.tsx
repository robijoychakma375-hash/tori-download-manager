import React, { useEffect, useState } from 'react';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { invoke } from '@tauri-apps/api/core';
import { ToriLogo } from './Icons';

interface TitleBarProps {
  title?: string;
  brandTitle?: boolean;
  onClose?: () => void;
  onMinimize?: () => void;
  onMaximize?: () => void;
  isModal?: boolean;
  hideMinimize?: boolean;
  updatePillText?: string | null;
  onUpdatePillClick?: () => void;
}

export const TitleBar: React.FC<TitleBarProps> = ({
  title = 'Download Manager',
  brandTitle = false,
  onClose,
  onMinimize,
  onMaximize,
  isModal = false,
  hideMinimize = false,
  updatePillText,
  onUpdatePillClick,
}) => {
  const [isMaximized, setIsMaximized] = useState(false);

  useEffect(() => {
    if (isModal) return;
    let unlisten: (() => void) | undefined;
    let active = true;

    const syncMaximized = async () => {
      try {
        const win = getCurrentWindow();
        const max = await win.isMaximized();
        if (active) setIsMaximized(max);
      } catch {
        // Non-Tauri browser preview environment
      }
    };

    syncMaximized();

    try {
      const win = getCurrentWindow();
      win
        .onResized(() => {
          syncMaximized();
        })
        .then((fn) => {
          if (active) unlisten = fn;
          else fn();
        })
        .catch(() => {});
    } catch {
      // Ignore if running outside Tauri
    }

    return () => {
      active = false;
      if (unlisten) {
        try {
          unlisten();
        } catch {
          // ignore
        }
      }
    };
  }, [isModal]);

  const toggleMaximizeWindow = async () => {
    if (onMaximize) {
      onMaximize();
      return;
    }
    try {
      await invoke('window_maximize');
    } catch {
      try {
        const win = getCurrentWindow();
        await win.toggleMaximize();
      } catch {
        // ignore
      }
    }
    try {
      const win = getCurrentWindow();
      setIsMaximized(await win.isMaximized());
    } catch {
      // ignore
    }
  };

  const handleMouseDown = async (e: React.MouseEvent) => {
    if (e.button !== 0 || isModal) return;

    const target = e.target as HTMLElement;
    if (target.closest('.wc') || target.closest('button')) {
      return;
    }

    if (e.detail === 2) {
      await toggleMaximizeWindow();
      return;
    }

    try {
      const win = getCurrentWindow();
      await win.startDragging();
    } catch {
      // Ignore if not in Tauri
    }
  };

  const handleClose = async (e: React.MouseEvent) => {
    e.stopPropagation();
    if (onClose) {
      onClose();
      return;
    }
    try {
      await invoke('window_close');
    } catch (err) {
      console.error('Failed to close window:', err);
    }
  };

  const handleMinimize = async (e: React.MouseEvent) => {
    e.stopPropagation();
    if (onMinimize) {
      onMinimize();
      return;
    }
    try {
      await invoke('window_minimize');
    } catch (err) {
      console.error('Failed to minimize window:', err);
    }
  };

  const handleMaximize = async (e: React.MouseEvent) => {
    e.stopPropagation();
    await toggleMaximizeWindow();
  };

  return (
    <div
      className="tbar"
      data-tauri-drag-region={!isModal ? true : undefined}
      onMouseDown={handleMouseDown}
    >
      <ToriLogo size={26} variant="256" className="sm" alt="" />

      {brandTitle ? (
        <span className="tt">
          Tori <b>{title}</b>
        </span>
      ) : (
        <span className="tt">{title}</span>
      )}

      {updatePillText && onUpdatePillClick && (
        <button
          type="button"
          className="upill on"
          onClick={(e) => {
            e.stopPropagation();
            onUpdatePillClick();
          }}
        >
          {updatePillText}
        </button>
      )}

      <span className="wc">
        {!isModal && !hideMinimize && (
          <button
            type="button"
            className="wcb"
            onClick={handleMinimize}
            title="Minimize"
            aria-label="Minimize"
          >
            <svg viewBox="0 0 10 10" aria-hidden="true">
              <path d="M0 5h10" />
            </svg>
          </button>
        )}

        {!isModal && (
          <button
            type="button"
            className="wcb"
            onClick={handleMaximize}
            title={isMaximized ? 'Restore' : 'Maximize'}
            aria-label={isMaximized ? 'Restore' : 'Maximize'}
          >
            {isMaximized ? (
              <svg viewBox="0 0 10 10" aria-hidden="true">
                <path d="M2.5 2.5V0.8h6.7v6.7H7.5" />
                <rect x="0.8" y="2.5" width="6.7" height="6.7" rx="0.8" />
              </svg>
            ) : (
              <svg viewBox="0 0 10 10" aria-hidden="true">
                <rect x="0.5" y="0.5" width="9" height="9" rx="1" />
              </svg>
            )}
          </button>
        )}

        <button
          type="button"
          className="wcb wcb-close"
          onClick={handleClose}
          title="Close"
          aria-label="Close"
        >
          <svg viewBox="0 0 10 10" aria-hidden="true">
            <path d="M0 0l10 10M10 0L0 10" />
          </svg>
        </button>
      </span>
    </div>
  );
};

export default TitleBar;
