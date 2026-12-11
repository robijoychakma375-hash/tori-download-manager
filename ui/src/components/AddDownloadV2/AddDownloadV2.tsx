import React, { useEffect, useRef } from 'react';
import type { DownloadJob } from '../../types';
import type { DownloadV2IpcClient } from '../../ipc/tauriClient';
import {
  computeScheduledIso,
  extractPlannedSelection,
  useAddDownloadV2Controller,
  type AudioProfileChoice,
  type MediaModeTab,
} from '../../state/downloadDiscovery';
import {
  AudioIcon,
  CloseIcon,
  InfoCircleIcon,
  VideoIcon,
} from './AddDownloadV2Icons';
import { ToriLogo } from '../Icons';
import { DownloadUrlInput } from './DownloadUrlInput';
import { DiscoveryStatus } from './DiscoveryStatus';
import { DiscoveryError } from './DiscoveryError';
import { MediaPreview } from './MediaPreview';
import { ResourceTypeBanner } from './ResourceTypeBanner';
import { VideoQualityPicker } from './VideoQualityPicker';
import { AudioQualityPicker } from './AudioQualityPicker';
import { FormatDetails } from './FormatDetails';
import { OutputSettings } from './OutputSettings';
import { AdvancedDownloadOptions } from './AdvancedDownloadOptions';
import { DownloadActionFooter } from './DownloadActionFooter';
import './AddDownloadV2.css';

export interface AddDownloadV2Props {
  initialUrl?: string;
  defaultDir: string;
  defaultConnections: number;
  client?: DownloadV2IpcClient;
  initialTab?: MediaModeTab;
  initialAudioProfile?: AudioProfileChoice;
  defaultAdvancedOpen?: boolean;
  onClose: () => void;
  onSubmitted?: (job: DownloadJob, started: boolean) => void;
  onOpenPlaylist?: (url: string) => void;
}

const FOCUSABLE_SELECTOR =
  'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), summary, [tabindex]:not([tabindex="-1"])';

export const AddDownloadV2: React.FC<AddDownloadV2Props> = ({
  initialUrl,
  defaultDir,
  defaultConnections,
  client,
  initialTab,
  initialAudioProfile,
  defaultAdvancedOpen = false,
  onClose,
  onSubmitted,
  onOpenPlaylist,
}) => {
  const dialogRef = useRef<HTMLDialogElement | null>(null);
  const urlInputRef = useRef<HTMLInputElement | null>(null);
  const videoTabRef = useRef<HTMLButtonElement | null>(null);
  const audioTabRef = useRef<HTMLButtonElement | null>(null);
  const returnFocusRef = useRef<HTMLElement | null>(null);

  const ctrl = useAddDownloadV2Controller({
    initialUrl,
    defaultDir,
    defaultConnections,
    client,
    initialTab,
    initialAudioProfile,
    onSubmitted: (job, started) => {
      onSubmitted?.(job, started);
      onClose();
    },
    onOpenPlaylist,
  });

  const { state } = ctrl;
  const planned = extractPlannedSelection(state.planResult);
  const unavailable =
    state.planResult?.outcome === 'selection_unavailable' ? state.planResult : null;

  const isDiscovering = state.phase === 'VALIDATING' || state.phase === 'DISCOVERING';
  const isDirectFile = state.catalog?.resource_kind === 'direct_file';
  const isMediaWithCatalog =
    state.catalog !== null &&
    state.catalog.resource_kind !== 'direct_file' &&
    state.catalog.resource_kind !== 'playlist' &&
    state.catalog.resource_kind !== 'unsupported';

  // Open native <dialog> modally (with safe fallback in environments without showModal) & restore focus on unmount.
  useEffect(() => {
    returnFocusRef.current =
      document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const dialog = dialogRef.current;
    if (dialog && !dialog.open) {
      if (typeof dialog.showModal === 'function') {
        try {
          dialog.showModal();
        } catch {
          dialog.setAttribute('open', '');
        }
      } else {
        dialog.setAttribute('open', '');
      }
    }
    urlInputRef.current?.focus();

    return () => {
      if (dialog && dialog.open && typeof dialog.close === 'function') {
        try {
          dialog.close();
        } catch {
          // ignore
        }
      }
      const prev = returnFocusRef.current;
      if (prev && document.contains(prev)) {
        prev.focus();
      }
    };
  }, []);

  const handleRequestClose = () => {
    if (state.phase === 'SUBMITTING') return;
    if (isDiscovering) {
      void ctrl.cancelDiscovery();
      return;
    }
    onClose();
  };

  // Intercept native <dialog> cancel (Esc) so active discovery cancels first, else closes safely.
  useEffect(() => {
    const dialog = dialogRef.current;
    if (!dialog) return;
    const onCancel = (e: Event) => {
      e.preventDefault();
      handleRequestClose();
    };
    dialog.addEventListener('cancel', onCancel);
    return () => dialog.removeEventListener('cancel', onCancel);
  });

  // Modal keyboard focus trap & shortcuts (Tab/Shift+Tab cycle, Esc fallback for jsdom, Alt+1/Alt+2 tabs).
  const handleDialogKeyDown = (e: React.KeyboardEvent<HTMLDialogElement>) => {
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      handleRequestClose();
      return;
    }

    if (e.altKey && e.key === '1' && isMediaWithCatalog) {
      e.preventDefault();
      ctrl.setActiveTab('video');
      videoTabRef.current?.focus();
      return;
    }
    if (e.altKey && e.key === '2' && isMediaWithCatalog) {
      e.preventDefault();
      ctrl.setActiveTab('audio');
      audioTabRef.current?.focus();
      return;
    }

    if (e.key === 'Tab') {
      const dialog = dialogRef.current;
      if (!dialog) return;
      const focusables = Array.from(dialog.querySelectorAll<HTMLElement>(FOCUSABLE_SELECTOR)).filter(
        (el) => el.offsetParent !== null || el === document.activeElement
      );
      if (focusables.length === 0) return;
      const first = focusables[0];
      const last = focusables[focusables.length - 1];
      if (!first || !last) return;

      if (e.shiftKey && document.activeElement === first) {
        e.preventDefault();
        last.focus();
      } else if (!e.shiftKey && document.activeElement === last) {
        e.preventDefault();
        first.focus();
      }
    }
  };

  const handleTabKeyDown = (e: React.KeyboardEvent<HTMLButtonElement>, current: MediaModeTab) => {
    if (e.key === 'ArrowRight' || e.key === 'ArrowLeft' || e.key === 'Home' || e.key === 'End') {
      e.preventDefault();
      const next: MediaModeTab =
        e.key === 'Home'
          ? 'video'
          : e.key === 'End'
            ? 'audio'
            : current === 'video'
              ? 'audio'
              : 'video';
      ctrl.setActiveTab(next);
      (next === 'video' ? videoTabRef.current : audioTabRef.current)?.focus();
    }
  };

  const schedInfo = computeScheduledIso(
    state.isScheduled,
    state.scheduledDate,
    state.scheduledTime
  );
  const hasFormErrors = Boolean(state.filenameError || state.destinationError);

  return (
    <dialog
      ref={dialogRef}
      id="addw-v2"
      className="addv2-dialog"
      aria-labelledby="addv2-dialog-title"
      data-ui-phase={state.phase}
      onKeyDown={handleDialogKeyDown}
    >
      <header className="addv2-header">
        <div className="addv2-title-wrap">
          <span className="addv2-brand-dot" aria-hidden="true">
            <ToriLogo size={20} variant="256" alt="" />
          </span>
          <h1 id="addv2-dialog-title" className="addv2-title">
            Add New Download
          </h1>
        </div>

        <button
          type="button"
          className="addv2-close-btn"
          aria-label="Close Add New Download dialog"
          onClick={handleRequestClose}
        >
          <CloseIcon />
        </button>
      </header>

      <div className="addv2-body">
        <span className="addv2-sr-only" role="status" aria-live="polite">
          {state.statusAnnouncement}
        </span>

        <DownloadUrlInput
          url={state.urlInput}
          isDiscovering={isDiscovering}
          validationError={state.validationError}
          inputRef={urlInputRef}
          onUrlChange={(next, debounce) => ctrl.setUrlInput(next, { scheduleDebounce: debounce })}
          onDetect={() => void ctrl.detectUrl()}
          onClear={() => void ctrl.clearUrl()}
        />

        {isDiscovering && (
          <DiscoveryStatus
            stageText={
              state.phase === 'VALIDATING'
                ? 'Validating download address…'
                : 'Detecting resource metadata and available formats…'
            }
            onCancel={() => void ctrl.cancelDiscovery()}
          />
        )}

        {state.phase === 'CANCELED' && (
          <div className="addv2-alert addv2-alert-info" role="status">
            <div className="addv2-alert-body">
              <InfoCircleIcon className="addv2-alert-icon" />
              <span>Detection was canceled. Edit the URL or press Detect to inspect again.</span>
            </div>
          </div>
        )}

        {state.errorMessage && !isDiscovering && (
          <DiscoveryError
            message={state.errorMessage}
            recoveryHint={state.errorRecoveryHint}
            retryable={state.errorRetryable}
            onRetry={() => void ctrl.detectUrl(undefined, { forceRefresh: true })}
          />
        )}

        <ResourceTypeBanner
          classification={state.classification}
          discovery={state.discovery}
          onUseCurrentVideo={() => void ctrl.useCurrentVideo()}
          onInspectPlaylist={() => void ctrl.inspectPlaylist()}
          onOpenPlaylistModal={
            onOpenPlaylist
              ? (playlistUrl) => {
                  onOpenPlaylist(playlistUrl);
                  onClose();
                }
              : undefined
          }
        />

        {state.discovery &&
          state.discovery.status !== 'failed' &&
          state.discovery.status !== 'cancelled' && (
            <MediaPreview
              discovery={state.discovery}
              catalog={state.catalog}
              planned={planned}
              thumbnailDataUri={state.thumbnailDataUri}
            />
          )}

        {isMediaWithCatalog && state.catalog && (
          <>
            <div className="addv2-tablist" role="tablist" aria-label="Download media mode">
              <button
                ref={videoTabRef}
                type="button"
                role="tab"
                id="addv2-tab-video"
                className="addv2-tab"
                aria-selected={state.activeTab === 'video'}
                tabIndex={state.activeTab === 'video' ? 0 : -1}
                onClick={() => ctrl.setActiveTab('video')}
                onKeyDown={(e) => handleTabKeyDown(e, 'video')}
              >
                <VideoIcon />
                <span>Video</span>
              </button>

              <button
                ref={audioTabRef}
                type="button"
                role="tab"
                id="addv2-tab-audio"
                className="addv2-tab"
                aria-selected={state.activeTab === 'audio'}
                tabIndex={state.activeTab === 'audio' ? 0 : -1}
                onClick={() => ctrl.setActiveTab('audio')}
                onKeyDown={(e) => handleTabKeyDown(e, 'audio')}
              >
                <AudioIcon />
                <span>Audio Only</span>
              </button>
            </div>

            <div
              role="tabpanel"
              aria-labelledby="addv2-tab-video"
              hidden={state.activeTab !== 'video'}
              className="addv2-tabpanel"
            >
              {state.activeTab === 'video' && (
                <VideoQualityPicker
                  catalog={state.catalog}
                  prefs={state.videoPrefs}
                  preferredLanguage={state.audioPrefs.preferredLanguage}
                  planned={planned}
                  unavailable={unavailable}
                  onChangePrefs={ctrl.updateVideoPrefs}
                  onChangeLanguage={(lang) => ctrl.updateAudioPrefs({ preferredLanguage: lang })}
                />
              )}
            </div>

            <div
              role="tabpanel"
              aria-labelledby="addv2-tab-audio"
              hidden={state.activeTab !== 'audio'}
              className="addv2-tabpanel"
            >
              {state.activeTab === 'audio' && (
                <AudioQualityPicker
                  catalog={state.catalog}
                  tools={state.tools}
                  prefs={state.audioPrefs}
                  planned={planned}
                  onChangePrefs={ctrl.updateAudioPrefs}
                />
              )}
            </div>
          </>
        )}

        {state.catalog &&
          (isDirectFile || isMediaWithCatalog) && (
            <>
              {planned && <FormatDetails catalog={state.catalog} planned={planned} />}

              <OutputSettings
                isDirectFile={isDirectFile}
                isVideoTab={state.activeTab === 'video'}
                filename={state.filename}
                filenameError={state.filenameError}
                destinationDir={state.destinationDir}
                destinationError={state.destinationError}
                requestedContainer={state.videoPrefs.requestedContainer}
                allowVideoTranscode={state.videoPrefs.allowTranscode}
                connections={state.connections}
                execution={state.execution}
                planned={planned}
                onFilenameChange={ctrl.setFilename}
                onFilenameBlur={ctrl.commitFilenameReplan}
                onDestinationChange={ctrl.setDestinationDir}
                onBrowseDestination={() => void ctrl.browseDestination()}
                onContainerChange={(requestedContainer) =>
                  ctrl.updateVideoPrefs({ requestedContainer })
                }
                onAllowTranscodeChange={(allowTranscode) =>
                  ctrl.updateVideoPrefs({ allowTranscode })
                }
                onConnectionsChange={ctrl.setConnections}
              />

              <AdvancedDownloadOptions
                collisionPolicy={state.collisionPolicy}
                priority={state.priority}
                isScheduled={state.isScheduled}
                scheduledDate={state.scheduledDate}
                scheduledTime={state.scheduledTime}
                execution={state.execution}
                planned={planned}
                defaultOpen={defaultAdvancedOpen}
                onCollisionChange={ctrl.setCollisionPolicy}
                onPriorityChange={ctrl.setPriority}
                onScheduleChange={ctrl.setScheduling}
              />
            </>
          )}
      </div>

      <DownloadActionFooter
        execution={state.execution}
        isBusy={isDiscovering || state.phase === 'PLANNING'}
        isSubmitting={state.phase === 'SUBMITTING'}
        isScheduled={state.isScheduled}
        scheduleInvalidOrPast={schedInfo.isInPast || schedInfo.isInvalid}
        hasFormErrors={hasFormErrors}
        onCancel={handleRequestClose}
        onAddToQueue={() => void ctrl.submitDownload(false)}
        onStartDownload={() => void ctrl.submitDownload(true)}
      />
    </dialog>
  );
};
