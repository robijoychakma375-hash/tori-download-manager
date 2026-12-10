import React from 'react';
import logo256 from '../assets/tori-logo-256.webp';
import logo512 from '../assets/tori-logo-512.webp';

export type ToriIconName =
  | 'all'
  | 'run'
  | 'done'
  | 'pause'
  | 'fail'
  | 'play'
  | 'x'
  | 'fd'
  | 'tr'
  | 'rt'
  | 'clk'
  | 'set'
  | 'inf'
  | 'ex'
  | 'db'
  | 'up'
  | 'pal'
  | 'bolt'
  | 'lnk'
  | 'search'
  | 'gauge'
  | 'tools';

const ICON_PATHS: Record<ToriIconName, string> = {
  all: 'M3 10l9-7 9 7v10a1 1 0 01-1 1h-5v-6H9v6H4a1 1 0 01-1-1z',
  run: 'M12 4v10M8 10l4 4 4-4M5 19h14',
  done: 'M5 12l5 5 9-10',
  pause: 'M9 5v14M15 5v14',
  fail: 'M12 7v6M12 17h.01M12 3a9 9 0 100 18 9 9 0 000-18z',
  play: 'M7 4v16l13-8z',
  x: 'M6 6l12 12M18 6L6 18',
  fd: 'M3 7a2 2 0 012-2h4l2 2h8a2 2 0 012 2v8a2 2 0 01-2 2H5a2 2 0 01-2-2z',
  tr: 'M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13',
  rt: 'M20 12a8 8 0 11-2.6-5.9M20 4v5h-5',
  clk: 'M12 4a8 8 0 100 16 8 8 0 000-16zM12 8v4l3 2',
  set: 'M12 15a3 3 0 100-6 3 3 0 000 6zM4 12h2M18 12h2M12 4v2M12 18v2M6.3 6.3l1.4 1.4M16.3 16.3l1.4 1.4M17.7 6.3l-1.4 1.4M7.7 16.3l-1.4 1.4',
  inf: 'M12 11v5M12 8h.01M12 3a9 9 0 100 18 9 9 0 000-18z',
  ex: 'M9 4H5v16h4M14 8l4 4-4 4M18 12H9',
  db: 'M4 6c0-1.7 3.6-3 8-3s8 1.3 8 3-3.6 3-8 3-8-1.3-8-3zM4 6v6c0 1.7 3.6 3 8 3s8-1.3 8-3V6M4 12v6c0 1.7 3.6 3 8 3s8-1.3 8-3v-6',
  up: 'M12 3a9 9 0 100 18 9 9 0 000-18zM12 16V8M8 12l4-4 4 4',
  pal: 'M12 3a9 9 0 100 18c1 0 2-1 2-2s-1-1.5 0-2.5 2 0 3.5 0S21 12 21 11a9 9 0 00-9-8z',
  bolt: 'M13 3L5 14h6l-1 7 8-11h-6z',
  lnk: 'M10 14a4 4 0 005.7 0l3-3a4 4 0 00-5.7-5.7l-1 1M14 10a4 4 0 00-5.7 0l-3 3a4 4 0 005.7 5.7l1-1',
  search: 'M11 4a7 7 0 100 14 7 7 0 000-14zM20 20l-4-4',
  gauge: 'M4 18a8 8 0 1116 0M12 18l4-6',
  tools: 'M14.7 6.3a4 4 0 00-5.4 5.4l-5 5a1.5 1.5 0 002.1 2.1l5-5a4 4 0 005.4-5.4l-2.3 2.3-2.1-2.1 2.3-2.3z',
};

export const ToriIcon: React.FC<{
  name: ToriIconName;
  size?: number;
  className?: string;
  style?: React.CSSProperties;
  filled?: boolean;
}> = React.memo(({ name, size, className = 'i', style, filled = false }) => {
  const pathD = ICON_PATHS[name];
  return (
    <svg
      className={className}
      viewBox="0 0 24 24"
      width={size}
      height={size}
      style={
        filled
          ? { fill: 'currentColor', stroke: 'none', ...style }
          : style
      }
      aria-hidden="true"
    >
      <path d={pathD} />
    </svg>
  );
});
ToriIcon.displayName = 'ToriIcon';

/** Exact original TORI circular brand logo without recoloring or substitution. */
export const ToriLogo: React.FC<{
  size?: number;
  variant?: '256' | '512';
  className?: string;
  alt?: string;
}> = React.memo(({ size = 26, variant, className, alt = 'TORI Download Manager' }) => {
  const use512 = variant ? variant === '512' : size > 64;
  return (
    <img
      src={use512 ? logo512 : logo256}
      width={size}
      height={size}
      alt={alt}
      className={className}
      draggable={false}
      style={{
        display: 'block',
        width: size,
        height: size,
        objectFit: 'contain',
        flexShrink: 0,
      }}
    />
  );
});
ToriLogo.displayName = 'ToriLogo';

export const SectionChip: React.FC<{
  icon: ToriIconName;
  color: string;
  large?: boolean;
}> = React.memo(({ icon, color, large = false }) => (
  <i
    className={`ch ${large ? 'ch-lg' : ''}`}
    style={{ '--c': color } as React.CSSProperties}
    aria-hidden="true"
  >
    <ToriIcon name={icon} />
  </i>
));
SectionChip.displayName = 'SectionChip';
