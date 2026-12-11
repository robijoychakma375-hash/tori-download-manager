import React, { useEffect, useMemo, useRef, useState } from 'react';
import type { DownloadJob } from '../types';
import { CloseIcon, ClockIcon } from './AddDownloadV2/AddDownloadV2Icons';
import './AddDownloadV2/AddDownloadV2.css';

export interface RescheduleModalProps {
  job: DownloadJob;
  onClose: () => void;
  onConfirm: (job: DownloadJob, scheduledAtIso: string | null) => Promise<void>;
}

function initialDateTimeFromIso(iso?: string | null): { date: string; time: string } {
  const base = iso ? new Date(iso) : new Date(Date.now() + 3600_000);
  const valid = Number.isNaN(base.getTime()) ? new Date(Date.now() + 3600_000) : base;
  const yyyy = valid.getFullYear();
  const mm = String(valid.getMonth() + 1).padStart(2, '0');
  const dd = String(valid.getDate()).padStart(2, '0');
  const hh = String(valid.getHours()).padStart(2, '0');
  const min = String(valid.getMinutes()).padStart(2, '0');
  return { date: `${yyyy}-${mm}-${dd}`, time: `${hh}:${min}` };
}

/** Accessible, validated scheduling modal replacing legacy `window.prompt()` (Gate 38.4 Phase 14). */
export const RescheduleModal: React.FC<RescheduleModalProps> = ({ job, onClose, onConfirm }) => {
  const dialogRef = useRef<HTMLDialogElement | null>(null);
  const initial = useMemo(() => initialDateTimeFromIso(job.scheduled_at), [job.scheduled_at]);
  const [date, setDate] = useState(initial.date);
  const [time, setTime] = useState(initial.time);
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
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
    return () => {
      if (dialog && dialog.open && typeof dialog.close === 'function') {
        try {
          dialog.close();
        } catch {
          // ignore
        }
      }
    };
  }, []);

  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const t = setInterval(() => setNow(Date.now()), 5_000);
    return () => clearInterval(t);
  }, []);

  const parsedTarget = useMemo(() => {
    if (!date || !time) return null;
    const d = new Date(`${date}T${time}`);
    return Number.isNaN(d.getTime()) ? null : d;
  }, [date, time]);

  const isInPast = parsedTarget !== null && parsedTarget.getTime() <= now;

  const submitSchedule = async (clearSchedule: boolean) => {
    setError(null);
    if (!clearSchedule) {
      if (!parsedTarget) {
        setError('Please enter a valid date and time.');
        return;
      }
      if (parsedTarget.getTime() <= Date.now()) {
        setError('Scheduled time must be in the future.');
        return;
      }
    }
    setSubmitting(true);
    try {
      await onConfirm(job, clearSchedule ? null : parsedTarget!.toISOString());
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
      setSubmitting(false);
    }
  };

  return (
    <dialog
      ref={dialogRef}
      className="addv2-dialog"
      style={{ width: 'min(440px, calc(100vw - 32px))' }}
      aria-labelledby="resched-title"
      onCancel={(e) => {
        e.preventDefault();
        if (!submitting) onClose();
      }}
    >
      <header className="addv2-header">
        <div className="addv2-title-wrap">
          <ClockIcon />
          <h1 id="resched-title" className="addv2-title">
            Reschedule Download
          </h1>
        </div>
        <button
          type="button"
          className="addv2-close-btn"
          aria-label="Close reschedule dialog"
          onClick={onClose}
          disabled={submitting}
        >
          <CloseIcon />
        </button>
      </header>

      <div className="addv2-body">
        <div className="addv2-hint" title={job.filename}>
          File: <strong>{job.filename}</strong>
        </div>

        <div className="addv2-grid-2">
          <div className="addv2-field-group">
            <label htmlFor="resched-date" className="addv2-label">
              Scheduled Date
            </label>
            <input
              id="resched-date"
              type="date"
              className="addv2-input"
              value={date}
              onChange={(e) => setDate(e.target.value)}
            />
          </div>
          <div className="addv2-field-group">
            <label htmlFor="resched-time" className="addv2-label">
              Scheduled Time
            </label>
            <input
              id="resched-time"
              type="time"
              className="addv2-input"
              value={time}
              onChange={(e) => setTime(e.target.value)}
            />
          </div>
        </div>

        {(error || isInPast) && (
          <div role="alert" className="addv2-error-text">
            {error || 'Scheduled time must be in the future.'}
          </div>
        )}
      </div>

      <footer className="addv2-footer">
        <div className="addv2-footer-actions">
          <button
            type="button"
            className="btn addv2-btn-compact"
            onClick={() => void submitSchedule(true)}
            disabled={submitting}
          >
            Clear Schedule &amp; Queue
          </button>
          <div className="addv2-footer-right">
            <button
              type="button"
              className="btn addv2-btn-compact"
              onClick={onClose}
              disabled={submitting}
            >
              Cancel
            </button>
            <button
              type="button"
              className="btn def addv2-btn-compact"
              onClick={() => void submitSchedule(false)}
              disabled={submitting || !parsedTarget || isInPast}
            >
              {submitting ? 'Saving…' : 'Save Schedule'}
            </button>
          </div>
        </div>
      </footer>
    </dialog>
  );
};
