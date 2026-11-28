import React from 'react';
import { ClipboardIcon } from './AddDownloadV2Icons';

export interface DownloadUrlInputProps {
  url: string;
  isDiscovering: boolean;
  validationError: string | null;
  inputRef: React.RefObject<HTMLInputElement | null>;
  onUrlChange: (next: string, scheduleDebounce?: boolean) => void;
  onDetect: () => void;
  onClear: () => void;
}

export const DownloadUrlInput: React.FC<DownloadUrlInputProps> = ({
  url,
  isDiscovering,
  validationError,
  inputRef,
  onUrlChange,
  onDetect,
  onClear,
}) => {
  const handlePasteClick = async () => {
    try {
      if (navigator.clipboard && typeof navigator.clipboard.readText === 'function') {
        const text = (await navigator.clipboard.readText()).trim();
        if (text) {
          onUrlChange(text, true);
          inputRef.current?.focus();
        }
      }
    } catch {
      inputRef.current?.focus();
    }
  };

  const handleKeyDown = (e: React.KeyboardEvent<HTMLInputElement>) => {
    if (e.key === 'Enter' && !e.nativeEvent.isComposing) {
      e.preventDefault();
      if (url.trim() && !isDiscovering) {
        onDetect();
      }
    }
  };

  return (
    <div className="addv2-field-group">
      <div className="addv2-label-row">
        <label htmlFor="aurl-v2" className="addv2-label">
          Download Address (URL)
        </label>
        <span id="aurl-v2-hint" className="addv2-hint">
          Direct file, YouTube video, audio, HLS/DASH, or playlist link
        </span>
      </div>

      <div className="addv2-url-row">
        <input
          ref={inputRef}
          id="aurl-v2"
          name="download_url"
          type="url"
          className="addv2-url-input"
          value={url}
          placeholder="https://example.com/file.iso or https://www.youtube.com/watch?v=..."
          autoCorrect="off"
          autoCapitalize="none"
          spellCheck={false}
          aria-invalid={validationError ? 'true' : undefined}
          aria-describedby={validationError ? 'aurl-v2-error aurl-v2-hint' : 'aurl-v2-hint'}
          onChange={(e) => onUrlChange(e.target.value, false)}
          onPaste={(e) => {
            const pasted = e.clipboardData?.getData('text')?.trim();
            if (pasted && !url.trim()) {
              e.preventDefault();
              onUrlChange(pasted, true);
            }
          }}
          onKeyDown={handleKeyDown}
        />

        <button
          type="button"
          className="btn addv2-btn-icon"
          onClick={handlePasteClick}
          title="Paste URL from clipboard"
          aria-label="Paste URL from clipboard"
        >
          <ClipboardIcon />
          <span>Paste</span>
        </button>

        {url.length > 0 && (
          <button
            type="button"
            className="btn addv2-btn-compact"
            onClick={onClear}
            aria-label="Clear URL"
          >
            Clear
          </button>
        )}

        <button
          type="button"
          className="btn def addv2-btn-compact"
          onClick={onDetect}
          disabled={!url.trim() || isDiscovering}
        >
          {isDiscovering ? 'Detecting…' : 'Detect'}
        </button>
      </div>

      {validationError && (
        <div id="aurl-v2-error" role="alert" className="addv2-error-text">
          {validationError}
        </div>
      )}
    </div>
  );
};
