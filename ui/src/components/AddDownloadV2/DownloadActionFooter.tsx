import React from 'react';
import type { RuntimeExecutionAssessment } from '../../types/downloadV2';
import { AlertTriangleIcon } from './AddDownloadV2Icons';

export interface DownloadActionFooterProps {
  execution: RuntimeExecutionAssessment | null;
  isBusy: boolean;
  isSubmitting: boolean;
  isScheduled: boolean;
  scheduleInvalidOrPast: boolean;
  hasFormErrors: boolean;
  onCancel: () => void;
  onAddToQueue: () => void;
  onStartDownload: () => void;
}

export const DownloadActionFooter: React.FC<DownloadActionFooterProps> = ({
  execution,
  isBusy,
  isSubmitting,
  isScheduled,
  scheduleInvalidOrPast,
  hasFormErrors,
  onCancel,
  onAddToQueue,
  onStartDownload,
}) => {
  const showCapabilityBanner =
    execution !== null &&
    (execution.capability === 'REQUIRES_FUTURE_ENGINE' ||
      execution.capability === 'REQUIRES_TOOL' ||
      execution.capability === 'UNSUPPORTED');

  const queueDisabled =
    isBusy || isSubmitting || hasFormErrors || !execution || !execution.can_queue;

  const primaryDisabled =
    isBusy ||
    isSubmitting ||
    hasFormErrors ||
    !execution ||
    (isScheduled
      ? !execution.can_schedule || scheduleInvalidOrPast
      : !execution.can_start_now);

  const primaryLabel = isSubmitting
    ? isScheduled
      ? 'Scheduling…'
      : 'Starting…'
    : isScheduled
      ? 'Schedule Download'
      : 'Start Download';

  return (
    <footer className="addv2-footer">
      {showCapabilityBanner && execution && (
        <div
          id="addv2-exec-gate-reason"
          className="addv2-capability-note"
          role="status"
          data-testid="execution-capability-banner"
          data-capability={execution.capability}
        >
          <AlertTriangleIcon className="addv2-alert-icon" />
          <span>
            {execution.target_gate ? <strong>{execution.target_gate} required: </strong> : null}
            {execution.reason}
          </span>
        </div>
      )}

      <div className="addv2-footer-actions">
        <button
          type="button"
          className="btn addv2-btn-compact"
          onClick={onCancel}
          disabled={isSubmitting}
        >
          Cancel
        </button>

        <div className="addv2-footer-right">
          {!isScheduled && (
            <button
              type="button"
              id="addv2-queue-btn"
              className="btn addv2-btn-compact"
              onClick={onAddToQueue}
              disabled={queueDisabled}
              aria-describedby={showCapabilityBanner ? 'addv2-exec-gate-reason' : undefined}
            >
              Add to Queue
            </button>
          )}

          <button
            type="button"
            id="addv2-start-btn"
            className="btn def addv2-btn-compact"
            onClick={onStartDownload}
            disabled={primaryDisabled}
            aria-describedby={showCapabilityBanner ? 'addv2-exec-gate-reason' : undefined}
          >
            {primaryLabel}
          </button>
        </div>
      </div>
    </footer>
  );
};
