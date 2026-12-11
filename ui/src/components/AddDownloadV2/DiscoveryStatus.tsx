import React from 'react';
import { InfoCircleIcon } from './AddDownloadV2Icons';

export interface DiscoveryStatusProps {
  stageText: string;
  onCancel: () => void;
}

export const DiscoveryStatus: React.FC<DiscoveryStatusProps> = ({ stageText, onCancel }) => (
  <div className="addv2-status-card" role="status" aria-live="polite">
    <div className="addv2-status-info">
      <InfoCircleIcon size={18} />
      <div className="addv2-status-text">
        <strong>{stageText}</strong>
        <progress className="addv2-progress-bar" aria-label="Detecting download metadata" />
      </div>
    </div>
    <button
      type="button"
      className="btn addv2-btn-compact"
      onClick={onCancel}
    >
      Cancel Detection
    </button>
  </div>
);
