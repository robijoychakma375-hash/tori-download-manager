import React, { useState } from 'react';
import { TitleBar } from './TitleBar';
import type { DownloadJob } from '../types';

interface DeleteConfirmModalProps {
  job?: DownloadJob | null;
  jobs?: DownloadJob[];
  onConfirm: (jobs: DownloadJob[], deleteFiles: boolean) => Promise<void>;
  onClose: () => void;
}

export const DeleteConfirmModal: React.FC<DeleteConfirmModalProps> = ({
  job,
  jobs = [],
  onConfirm,
  onClose,
}) => {
  const targetJobs = jobs.length > 0 ? jobs : job ? [job] : [];
  const [deleteFiles, setDeleteFiles] = useState(false);
  const [isDeleting, setIsDeleting] = useState(false);

  const count = targetJobs.length;
  const isMultiple = count > 1;
  const title = isMultiple ? `Delete ${count} Downloads` : 'Delete Download';

  const handleDelete = async () => {
    setIsDeleting(true);
    try {
      await onConfirm(targetJobs, deleteFiles);
      onClose();
    } catch (err) {
      console.error(err);
    } finally {
      setIsDeleting(false);
    }
  };

  return (
    <>
      <div className="dim on" onClick={onClose} aria-hidden="true" />
      <div
        className="pop on"
        style={{ width: 460 }}
        role="dialog"
        aria-modal="true"
        aria-labelledby="delete-modal-title"
      >
        <TitleBar title={title} onClose={onClose} isModal />

        <div className="pop-body">
          <p id="delete-modal-title" style={{ margin: '0 0 14px', fontSize: 13.5, lineHeight: '19px' }}>
            {isMultiple ? (
              <>
                Are you sure you want to remove <b>{count} downloads</b> from your download list?
              </>
            ) : (
              <>
                Are you sure you want to remove <b>&ldquo;{targetJobs[0]?.filename || 'download'}&rdquo;</b> from your download list?
              </>
            )}
          </p>

          <label className="cb">
            <input
              type="checkbox"
              checked={deleteFiles}
              onChange={(e) => setDeleteFiles(e.target.checked)}
            />
            <span>Also delete downloaded file(s) from disk</span>
          </label>
        </div>

        <div className="pop-foot">
          <button type="button" className="bt" onClick={onClose} disabled={isDeleting}>
            Cancel
          </button>
          <button
            type="button"
            className="bt def"
            onClick={handleDelete}
            disabled={isDeleting || count === 0}
          >
            {isDeleting ? 'Deleting…' : isMultiple ? `Delete ${count} Downloads` : 'Delete'}
          </button>
        </div>
      </div>
    </>
  );
};
