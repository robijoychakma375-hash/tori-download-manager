import React, { useMemo } from 'react';
import { fmtB, fmtSp } from '../utils';
import { ToriIcon } from './Icons';

interface FooterBarProps {
  totalSpeedBps: number;
  downloadedBytes: number;
  totalBytes: number;
  showSpeedGraph: boolean;
  waveSamples: number[];
}

export const FooterBar: React.FC<FooterBarProps> = React.memo(
  ({
    totalSpeedBps,
    downloadedBytes,
    totalBytes,
    showSpeedGraph,
    waveSamples,
  }) => {
    const { linePath, areaPath } = useMemo(() => {
      const len = Math.max(2, waveSamples.length);
      const maxVal = Math.max(8, ...waveSamples) * 1.1;
      const pts = waveSamples
        .map((v, k) => {
          const x = ((k * 260) / (len - 1)).toFixed(1);
          const y = (32 - (v / maxVal) * 30).toFixed(1);
          return `${k === 0 ? 'M' : 'L'}${x} ${y}`;
        })
        .join('');
      return {
        linePath: pts,
        areaPath: `${pts}L260 34L0 34Z`,
      };
    }, [waveSamples]);

    const speedLabel = totalSpeedBps > 0 ? fmtSp(totalSpeedBps) : '0.0 MB/s';
    const totalsLabel = `${fmtB(downloadedBytes)} / ${fmtB(totalBytes)}`;

    return (
      <footer className="foot">
        <div className="a" title="Combined active download speed">
          <ToriIcon name="gauge" style={{ width: 24, height: 24 }} />
          <span>{speedLabel}</span>
        </div>

        <div className="b" title="Total downloaded vs cumulative queue size">
          <ToriIcon name="run" style={{ width: 20, height: 20 }} />
          <span>{totalsLabel}</span>
        </div>

        {showSpeedGraph && (
          <div className="wave" aria-label="Live transfer speed graph">
            <svg viewBox="0 0 260 34" preserveAspectRatio="none">
              <defs>
                <linearGradient id="tori-wave-grad" x1="0" y1="0" x2="0" y2="1">
                  <stop offset="0" stopColor="#ff3b5c" stopOpacity="0.55" />
                  <stop offset="1" stopColor="#ff3b5c" stopOpacity="0" />
                </linearGradient>
              </defs>
              <path d={areaPath} fill="url(#tori-wave-grad)" />
              <path
                d={linePath}
                fill="none"
                stroke="#ff3b5c"
                strokeWidth="1.6"
                vectorEffect="non-scaling-stroke"
              />
            </svg>
          </div>
        )}
      </footer>
    );
  }
);
FooterBar.displayName = 'FooterBar';
