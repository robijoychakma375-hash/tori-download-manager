import React from 'react';
import { AlertTriangleIcon } from './AddDownloadV2Icons';

export interface DiscoveryErrorProps {
  message: string;
  recoveryHint?: string | null;
  retryable: boolean;
  onRetry: () => void;
}

export const DiscoveryError: React.FC<DiscoveryErrorProps> = ({
  message,
  recoveryHint,
  retryable,
  onRetry,
}) => (
  <div className="addv2-alert addv2-alert-error" role="alert">
    <div className="addv2-alert-body">
      <AlertTriangleIcon className="addv2-alert-icon" />
      <div>
        <div>
          <strong>Could not inspect link</strong>
        </div>
        <div>{message}</div>
        {recoveryHint && <div className="addv2-hint">{recoveryHint}</div>}
      </div>
    </div>
    {retryable && (
      <div className="addv2-alert-actions">
        <button type="button" className="btn addv2-btn-compact" onClick={onRetry}>
          Retry
        </button>
      </div>
    )}
  </div>
);
