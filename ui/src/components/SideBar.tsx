import React from 'react';
import type { DownloadFilterKey, StatusFilterCounts } from '../types';
import { ToriIcon, ToriLogo, type ToriIconName } from './Icons';

interface SideBarProps {
  activeView: 'main' | 'settings';
  currentFilter: DownloadFilterKey;
  counts: StatusFilterCounts;
  hasUpdateNotification: boolean;
  onSelectFilter: (filter: DownloadFilterKey) => void;
  onOpenSettings: () => void;
  onOpenAbout: () => void;
  onExit: () => void;
}

const FILTER_ITEMS: { key: DownloadFilterKey; label: string; icon: ToriIconName }[] = [
  { key: 'all', label: 'All Downloads', icon: 'all' },
  { key: 'run', label: 'Downloading', icon: 'run' },
  { key: 'done', label: 'Completed', icon: 'done' },
  { key: 'pause', label: 'Paused', icon: 'pause' },
  { key: 'fail', label: 'Failed', icon: 'fail' },
];

export const SideBar: React.FC<SideBarProps> = React.memo(
  ({
    activeView,
    currentFilter,
    counts,
    hasUpdateNotification,
    onSelectFilter,
    onOpenSettings,
    onOpenAbout,
    onExit,
  }) => {
    return (
      <aside className="side" aria-label="Primary Navigation">
        <div className="lg">
          <ToriLogo size={136} variant="512" />
        </div>

        <nav className="snav-list" aria-label="Download Filters">
          {FILTER_ITEMS.map(({ key, label, icon }) => {
            const isSelected = activeView === 'main' && currentFilter === key;
            return (
              <button
                key={key}
                type="button"
                className={`nv ${isSelected ? 'on' : ''}`}
                data-filter={key}
                aria-current={isSelected ? 'page' : undefined}
                onClick={() => onSelectFilter(key)}
              >
                <ToriIcon name={icon} />
                <span>{label}</span>
                <em>{counts[key]}</em>
              </button>
            );
          })}
        </nav>

        <div className="sp" role="separator" />

        <button
          type="button"
          className={`nv s ${activeView === 'settings' ? 'on' : ''}`}
          data-nav="settings"
          aria-current={activeView === 'settings' ? 'page' : undefined}
          onClick={onOpenSettings}
        >
          <ToriIcon name="set" />
          <span>Settings</span>
          {hasUpdateNotification && <em className="dot" aria-label="Update available" />}
        </button>

        <button
          type="button"
          className="nv s"
          data-nav="about"
          onClick={onOpenAbout}
        >
          <ToriIcon name="inf" />
          <span>About</span>
          {hasUpdateNotification && <em className="dot" aria-label="Update available" />}
        </button>

        <button
          type="button"
          className="nv s"
          data-nav="exit"
          onClick={onExit}
        >
          <ToriIcon name="ex" />
          <span>Exit</span>
        </button>

        <div className="tag">
          Download Faster
          <br />
          Live Better
          <i aria-hidden="true" />
        </div>
      </aside>
    );
  }
);
SideBar.displayName = 'SideBar';
