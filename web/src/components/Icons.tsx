import type { CSSProperties } from 'react';

export type IconName =
  | 'workflow'
  | 'mothers'
  | 'children'
  | 'proxy'
  | 'play'
  | 'pause'
  | 'refresh'
  | 'upload'
  | 'download'
  | 'logs'
  | 'search'
  | 'sun'
  | 'moon'
  | 'chevron-right'
  | 'chevron-down'
  | 'check'
  | 'x'
  | 'alert'
  | 'shield'
  | 'swap'
  | 'edit'
  | 'trash'
  | 'compass'
  | 'sidebar'
  | 'arrow-up-right'
  | 'spark';

const PATHS: Record<IconName, string> = {
  workflow: 'M4 5.5h5.5v5.5H4zM14.5 5.5H20v5.5h-5.5zM9.25 14h5.5v5.5h-5.5zM9.5 8.25h5M12 11v3',
  mothers: 'M12 3l7 3.8v5.2c0 4.4-3 7.5-7 9-4-1.5-7-4.6-7-9V6.8L12 3z',
  children: 'M16 20.5v-1.8a3.8 3.8 0 0 0-3.8-3.8H6.8A3.8 3.8 0 0 0 3 18.7v1.8M9.5 11a3.6 3.6 0 1 0 0-7.2 3.6 3.6 0 0 0 0 7.2M21 20.5v-1.8a3.6 3.6 0 0 0-2.8-3.5M15.8 3.9a3.6 3.6 0 0 1 0 7',
  proxy: 'M12 2.5a9.5 9.5 0 1 0 0 19 9.5 9.5 0 0 0 0-19zM2.8 12h18.4M12 2.5a14.5 14.5 0 0 1 3.7 9.5 14.5 14.5 0 0 1-3.7 9.5 14.5 14.5 0 0 1-3.7-9.5A14.5 14.5 0 0 1 12 2.5z',
  play: 'M7 5.2l11.6 6.8L7 18.8V5.2z',
  pause: 'M7 5h3.2v14H7zM13.8 5H17v14h-3.2z',
  refresh: 'M20.5 12a8.5 8.5 0 1 1-2.5-6l2.5 2.5M20.5 3.8v4.7h-4.7',
  upload: 'M20 15.5v3a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2v-3M16.5 8.5L12 4 7.5 8.5M12 4v11',
  download: 'M20 15.5v3a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2v-3M7.5 10.5L12 15l4.5-4.5M12 15V4',
  logs: 'M4.5 6.5h15M4.5 12h15M4.5 17.5h9.5',
  search: 'M11 18.5a7.5 7.5 0 1 0 0-15 7.5 7.5 0 0 0 0 15zM20.5 20.5l-4.2-4.2',
  sun: 'M12 3.2v2M12 18.8v2M5.4 5.4l1.4 1.4M17.2 17.2l1.4 1.4M3.2 12h2M18.8 12h2M5.4 18.6l1.4-1.4M17.2 6.8l1.4-1.4M12 8.2a3.8 3.8 0 1 0 0 7.6 3.8 3.8 0 0 0 0-7.6z',
  moon: 'M20.4 13.2A8.5 8.5 0 1 1 10.8 3.6a6.8 6.8 0 0 0 9.6 9.6z',
  'chevron-right': 'M9.5 6.5L15 12l-5.5 5.5',
  'chevron-down': 'M6.5 9.5L12 15l5.5-5.5',
  check: 'M5.5 12.6l4.2 4.2 8.8-9.3',
  x: 'M6.5 6.5l11 11M17.5 6.5l-11 11',
  alert: 'M12 9v3.8M12 16.8h.01M10.4 4.2L2.3 18a1.9 1.9 0 0 0 1.6 2.8h16.2a1.9 1.9 0 0 0 1.6-2.8L13.6 4.2a1.9 1.9 0 0 0-3.2 0z',
  shield: 'M12 21.5s7.5-3.8 7.5-9.5V5.5L12 2.8 4.5 5.5V12c0 5.7 7.5 9.5 7.5 9.5zM9 12.2l2.1 2.1 4-4.2',
  swap: 'M16.5 3.5l3.5 3.5-3.5 3.5M4 11V9.5A2.5 2.5 0 0 1 6.5 7H20M7.5 20.5L4 17l3.5-3.5M20 13v1.5a2.5 2.5 0 0 1-2.5 2.5H4',
  edit: 'M11 4.5H5a2 2 0 0 0-2 2V19a2 2 0 0 0 2 2h12.5a2 2 0 0 0 2-2v-6M18.2 3.2a2 2 0 0 1 2.8 2.8L12.2 14.8l-3.8.9.9-3.8 8.9-8.7z',
  trash: 'M4 6.5h16M9 6.5V4.8A1.3 1.3 0 0 1 10.3 3.5h3.4A1.3 1.3 0 0 1 15 4.8v1.7M17.5 6.5v12.2a1.8 1.8 0 0 1-1.8 1.8H8.3a1.8 1.8 0 0 1-1.8-1.8V6.5',
  compass: 'M12 2.5a9.5 9.5 0 1 0 0 19 9.5 9.5 0 0 0 0-19zm3.4 6.1l-1.9 4.9-4.9 1.9 1.9-4.9 4.9-1.9z',
  sidebar: 'M3.5 5.5a2 2 0 0 1 2-2h13a2 2 0 0 1 2 2v13a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2v-13zm5.5-2v17',
  'arrow-up-right': 'M7 17L17 7M9 7h8v8',
  spark: 'M12 3l1.9 5.6L19.5 10.5l-5.6 1.9L12 18l-1.9-5.6-5.6-1.9 5.6-1.9L12 3z',
};

/** 轻盈细线东方图标（1.55px 精准细线） */
export function Icon({
  name,
  size = 16,
  style,
}: {
  name: IconName;
  size?: number;
  style?: CSSProperties;
}) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.55}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      style={{ flexShrink: 0, ...style }}
    >
      <path d={PATHS[name]} />
    </svg>
  );
}
