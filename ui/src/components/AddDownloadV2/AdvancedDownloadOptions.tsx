import React from 'react';
import type {
  CollisionPolicy,
  RuntimeExecutionAssessment,
  ValidatedSelectionPlan,
} from '../../types/downloadV2';
import { computeScheduledIso } from '../../state/downloadDiscovery';
import { ChevronIcon, ClockIcon } from './AddDownloadV2Icons';

export interface AdvancedDownloadOptionsProps {
  collisionPolicy: CollisionPolicy;
  priority: 'high' | 'normal' | 'low';
  isScheduled: boolean;
  scheduledDate: string;
  scheduledTime: string;
  execution: RuntimeExecutionAssessment | null;
  planned: ValidatedSelectionPlan | null;
  defaultOpen?: boolean;
  onCollisionChange: (policy: CollisionPolicy) => void;
  onPriorityChange: (priority: 'high' | 'normal' | 'low') => void;
  onScheduleChange: (patch: {
    isScheduled?: boolean;
    scheduledDate?: string;
    scheduledTime?: string;
  }) => void;
}

export const AdvancedDownloadOptions: React.FC<AdvancedDownloadOptionsProps> = ({
  collisionPolicy,
  priority,
  isScheduled,
  scheduledDate,
  scheduledTime,
  execution,
  planned,
  defaultOpen = false,
  onCollisionChange,
  onPriorityChange,
  onScheduleChange,
}) => {
  const canSchedule = execution?.can_schedule ?? false;
  const schedCheck = computeScheduledIso(isScheduled, scheduledDate, scheduledTime);

  return (
    <details className="addv2-details" open={defaultOpen || isScheduled} data-testid="advanced-options">
      <summary>
        <span className="addv2-inline-row">
          <ClockIcon />
          <span>Queue, Schedule &amp; Advanced Options</span>
        </span>
        <ChevronIcon />
      </summary>

      <div className="addv2-details-body">
        <div className="addv2-grid-2">
          <div className="addv2-field-group">
            <label htmlFor="acollision-v2" className="addv2-label">
              If File Exists
            </label>
            <select
              id="acollision-v2"
              className="addv2-select"
              value={collisionPolicy}
              onChange={(e) => onCollisionChange(e.target.value as CollisionPolicy)}
            >
              <option value="auto_rename">Auto-rename (e.g. file (1))</option>
              <option value="overwrite">Overwrite existing file</option>
              <option value="fail">Fail safely without overwriting</option>
            </select>
          </div>

          <div className="addv2-field-group">
            <label htmlFor="apriority-v2" className="addv2-label">
              Queue Priority
            </label>
            <select
              id="apriority-v2"
              className="addv2-select"
              value={priority}
              onChange={(e) => onPriorityChange(e.target.value as 'high' | 'normal' | 'low')}
            >
              <option value="high">High</option>
              <option value="normal">Normal</option>
              <option value="low">Low</option>
            </select>
          </div>
        </div>

        <fieldset
          style={{
            border: '1px solid var(--pline)',
            borderRadius: 5,
            padding: '7px 10px',
            margin: 0,
            display: 'flex',
            flexDirection: 'column',
            gap: 6,
          }}
        >
          <legend className="addv2-label" style={{ padding: '0 4px' }}>
            Start Timing
          </legend>

          <div className="addv2-inline-row" style={{ gap: 16 }}>
            <label className="cb" style={{ fontSize: 12 }}>
              <input
                type="radio"
                name="addv2_schedule_mode"
                checked={!isScheduled}
                onChange={() => onScheduleChange({ isScheduled: false })}
              />
              <span>Download now / manual queue</span>
            </label>

            <label className="cb" style={{ fontSize: 12, opacity: canSchedule ? 1 : 0.55 }}>
              <input
                type="radio"
                name="addv2_schedule_mode"
                checked={isScheduled}
                disabled={!canSchedule}
                onChange={() => onScheduleChange({ isScheduled: true })}
              />
              <span>Schedule for later</span>
            </label>
          </div>

          {!canSchedule && (
            <span className="addv2-hint">
              Scheduling is enabled only for plans executable by the current runtime.
            </span>
          )}

          {isScheduled && canSchedule && (
            <div className="addv2-grid-2">
              <div className="addv2-field-group">
                <label htmlFor="asched-date-v2" className="addv2-hint">
                  Date
                </label>
                <input
                  id="asched-date-v2"
                  type="date"
                  className="addv2-input"
                  value={scheduledDate}
                  aria-invalid={schedCheck.isInPast || schedCheck.isInvalid ? 'true' : undefined}
                  onChange={(e) => onScheduleChange({ scheduledDate: e.target.value })}
                />
              </div>
              <div className="addv2-field-group">
                <label htmlFor="asched-time-v2" className="addv2-hint">
                  Time
                </label>
                <input
                  id="asched-time-v2"
                  type="time"
                  className="addv2-input"
                  value={scheduledTime}
                  aria-invalid={schedCheck.isInPast || schedCheck.isInvalid ? 'true' : undefined}
                  onChange={(e) => onScheduleChange({ scheduledTime: e.target.value })}
                />
              </div>
            </div>
          )}

          {isScheduled && canSchedule && (schedCheck.isInPast || schedCheck.isInvalid) && (
            <span role="alert" className="addv2-error-text">
              Selected schedule time must be in the future.
            </span>
          )}
        </fieldset>

        {planned && planned.processing_plan.ffmpeg_arg_template && planned.processing_plan.ffmpeg_arg_template.length > 0 && (
          <div className="addv2-hint">
            <strong>Planned Processing:</strong> {planned.processing_plan.decision} via verified
            FFmpeg ({planned.processing_plan.required_muxer || 'native'} muxer
            {planned.processing_plan.required_audio_encoder
              ? `, encoder ${planned.processing_plan.required_audio_encoder}`
              : ''}
            ).
          </div>
        )}
      </div>
    </details>
  );
};
