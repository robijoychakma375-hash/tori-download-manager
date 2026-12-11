import React from 'react';
import type {
  OutputContainer,
  RuntimeExecutionAssessment,
  ValidatedSelectionPlan,
} from '../../types/downloadV2';
import { formatOutputContainerExtension } from '../../types/downloadV2';
import { FolderIcon } from './AddDownloadV2Icons';

export interface OutputSettingsProps {
  isDirectFile: boolean;
  isVideoTab: boolean;
  filename: string;
  filenameError: string | null;
  destinationDir: string;
  destinationError: string | null;
  requestedContainer: OutputContainer | null;
  allowVideoTranscode: boolean;
  connections: number;
  execution: RuntimeExecutionAssessment | null;
  planned: ValidatedSelectionPlan | null;
  onFilenameChange: (next: string) => void;
  onFilenameBlur: () => void;
  onDestinationChange: (next: string) => void;
  onBrowseDestination: () => void;
  onContainerChange: (container: OutputContainer | null) => void;
  onAllowTranscodeChange: (allow: boolean) => void;
  onConnectionsChange: (conns: number) => void;
}

export const OutputSettings: React.FC<OutputSettingsProps> = ({
  isDirectFile,
  isVideoTab,
  filename,
  filenameError,
  destinationDir,
  destinationError,
  requestedContainer,
  allowVideoTranscode,
  connections,
  execution,
  planned,
  onFilenameChange,
  onFilenameBlur,
  onDestinationChange,
  onBrowseDestination,
  onContainerChange,
  onAllowTranscodeChange,
  onConnectionsChange,
}) => {
  const containerValue =
    requestedContainer === null
      ? 'auto'
      : typeof requestedContainer === 'string'
        ? requestedContainer
        : 'auto';

  const handleContainerSelect = (val: string) => {
    if (val === 'auto') {
      onContainerChange(null);
    } else if (val === 'mp4' || val === 'mkv' || val === 'webm') {
      onContainerChange(val);
    }
  };

  return (
    <div className="addv2-section-card" data-testid="output-settings">
      <div className={isVideoTab && !isDirectFile ? 'addv2-grid-2' : 'addv2-field-group'}>
        <div className="addv2-field-group">
          <label htmlFor="afilename-v2" className="addv2-label">
            File Name
          </label>
          <input
            id="afilename-v2"
            name="output_filename"
            type="text"
            className="addv2-input"
            value={filename}
            placeholder={
              planned?.task_plan.output_plan.final_filename || 'Suggested filename from backend'
            }
            aria-invalid={filenameError ? 'true' : undefined}
            aria-describedby={filenameError ? 'afilename-v2-err' : undefined}
            onChange={(e) => onFilenameChange(e.target.value)}
            onBlur={onFilenameBlur}
          />
          {filenameError && (
            <span id="afilename-v2-err" role="alert" className="addv2-error-text">
              {filenameError}
            </span>
          )}
        </div>

        {isVideoTab && !isDirectFile && (
          <div className="addv2-field-group">
            <label htmlFor="acontainer-v2" className="addv2-label">
              Output Container
            </label>
            <select
              id="acontainer-v2"
              className="addv2-select"
              value={containerValue}
              onChange={(e) => handleContainerSelect(e.target.value)}
            >
              <option value="auto">
                Auto compatible (
                {planned
                  ? `.${formatOutputContainerExtension(planned.task_plan.output_plan.container)}`
                  : 'stream copy'}
                )
              </option>
              <option value="mp4">MP4 (.mp4)</option>
              <option value="mkv">MKV (.mkv — broad codec compatibility)</option>
              <option value="webm">WebM (.webm — VP9/AV1/Opus)</option>
            </select>
          </div>
        )}
      </div>

      {isVideoTab && !isDirectFile && (
        <label className="cb" style={{ fontSize: 11.5 }}>
          <input
            type="checkbox"
            checked={allowVideoTranscode}
            onChange={(e) => onAllowTranscodeChange(e.target.checked)}
          />
          <span>Allow FFmpeg transcoding when stream copy is incompatible with chosen container</span>
        </label>
      )}

      <div className="addv2-field-group">
        <label htmlFor="adir-v2" className="addv2-label">
          Save To
        </label>
        <div className="addv2-inline-row">
          <input
            id="adir-v2"
            name="destination_dir"
            type="text"
            className="addv2-input"
            value={destinationDir}
            aria-invalid={destinationError ? 'true' : undefined}
            aria-describedby={destinationError ? 'adir-v2-err' : undefined}
            onChange={(e) => onDestinationChange(e.target.value)}
          />
          <button
            type="button"
            className="btn addv2-btn-compact"
            onClick={onBrowseDestination}
          >
            <FolderIcon />
            <span>Browse…</span>
          </button>
        </div>
        {destinationError && (
          <span id="adir-v2-err" role="alert" className="addv2-error-text">
            {destinationError}
          </span>
        )}
      </div>

      {isDirectFile && (
        <div className="addv2-field-group" data-testid="direct-connections-section">
          <div className="addv2-label-row">
            <label htmlFor="acon-v2" className="addv2-label">
              Parallel Connections
            </label>
            <span className="addv2-hint">
              {execution?.supports_custom_connections
                ? `${connections} of max ${execution.max_supported_connections} (HTTP Range supported)`
                : 'Single-stream transfer (1 connection — server does not support HTTP Range)'}
            </span>
          </div>
          {execution?.supports_custom_connections ? (
            <div className="addv2-inline-row">
              <input
                id="acon-v2"
                type="range"
                min={1}
                max={execution.max_supported_connections || 32}
                value={connections}
                onChange={(e) => onConnectionsChange(parseInt(e.target.value, 10))}
                style={{ flex: 1, width: 'auto' }}
              />
              <strong style={{ minWidth: 26, textAlign: 'right' }}>{connections}</strong>
            </div>
          ) : null}
        </div>
      )}
    </div>
  );
};
