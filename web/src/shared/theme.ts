import { createTheme, type ButtonProps, type MantineTheme } from '@mantine/core';

// Obsidian / Zinc 极简黑白灰主色阶（对标 Linear / Vercel / 量序云工业级极简工作台）
const ink = [
  '#fafafa',
  '#f4f4f5',
  '#e4e4e7',
  '#d4d4d8',
  '#a1a1aa',
  '#71717a',
  '#52525b',
  '#3f3f46',
  '#27272a',
  '#18181b',
] as const;

// 克制语义色：仅用于微圆点、4px 进度条与极少数语义数值
const bamboo = [
  '#ecfdf5',
  '#d1fae5',
  '#a7f3d0',
  '#6ee7b7',
  '#34d399',
  '#10b981',
  '#059669',
  '#047857',
  '#065f46',
  '#064e3b',
] as const;

const cinnabar = [
  '#fef2f2',
  '#fee2e2',
  '#fecaca',
  '#fca5a5',
  '#f87171',
  '#ef4444',
  '#dc2626',
  '#b91c1c',
  '#991b1b',
  '#7f1d1d',
] as const;

const amber = [
  '#fffbeb',
  '#fef3c7',
  '#fde68a',
  '#fcd34d',
  '#fbbf24',
  '#f59e0b',
  '#d97706',
  '#b45309',
  '#92400e',
  '#78350f',
] as const;

export const appTheme = createTheme({
  primaryColor: 'ink',
  primaryShade: { light: 9, dark: 0 },
  autoContrast: true,
  luminanceThreshold: 0.42,
  colors: {
    ink,
    azure: ink,
    jade: ink,
    indigo: ink,
    blue: ink,
    celadon: ink,
    cyan: ink,
    teal: bamboo,
    bamboo,
    green: bamboo,
    success: bamboo,
    cinnabar,
    red: cinnabar,
    error: cinnabar,
    amber,
    yellow: amber,
    orange: amber,
    warning: amber,
    gray: ink,
  },
  defaultRadius: '8px',
  black: '#09090b',
  white: '#ffffff',
  fontFamily:
    '"Geist Variable", "PingFang SC", "HarmonyOS Sans SC", "Microsoft YaHei UI", "Hiragino Sans GB", sans-serif',
  fontFamilyMonospace: '"Geist Mono Variable", ui-monospace, SFMono-Regular, monospace',
  headings: {
    fontFamily:
      '"Geist Variable", "PingFang SC", "HarmonyOS Sans SC", "Microsoft YaHei UI", sans-serif',
    fontWeight: '500',
    sizes: {
      h1: { fontSize: '21px', lineHeight: '1.25' },
      h2: { fontSize: '17px', lineHeight: '1.3' },
      h3: { fontSize: '14.5px', lineHeight: '1.35' },
      h4: { fontSize: '13px', lineHeight: '1.4' },
    },
  },
  fontSizes: { xs: '12px', sm: '13px', md: '14px', lg: '17px', xl: '21px' },
  spacing: { xs: '8px', sm: '12px', md: '16px', lg: '20px', xl: '24px' },
  components: {
    Button: {
      defaultProps: { size: 'xs', radius: 7 },
      styles: {
        root: {
          fontWeight: 500,
          letterSpacing: '-0.005em',
        },
      },
      vars: (_theme: MantineTheme, props: ButtonProps) => {
        const isPrimaryFilled =
          (!props.variant || props.variant === 'filled') &&
          (!props.color ||
            ['ink', 'azure', 'jade', 'indigo', 'blue', 'celadon', 'cyan'].includes(props.color));
        const isDefault = props.variant === 'default';
        return {
          root: {
            '--button-height':
              props.size === 'xs'
                ? '29px'
                : props.size === 'sm'
                  ? '33px'
                  : props.size === 'lg'
                    ? '38px'
                    : '31px',
            '--button-fz': props.size === 'xs' ? '12px' : '12.5px',
            '--button-radius': '7px',
            ...(isPrimaryFilled
              ? {
                  '--button-bg': 'var(--tsw-primary)',
                  '--button-hover': 'var(--tsw-primary-hover)',
                  '--button-color': 'var(--tsw-primary-fg)',
                }
              : isDefault
                ? {
                    '--button-bg': 'var(--tsw-surface)',
                    '--button-hover': 'var(--tsw-hover)',
                    '--button-bd': '1px solid var(--tsw-border-strong)',
                    '--button-color': 'var(--tsw-text)',
                  }
                : {}),
          },
        };
      },
    },
    ActionIcon: {
      defaultProps: { radius: 7 },
    },
    InputWrapper: {
      styles: {
        label: {
          fontSize: '12px',
          fontWeight: 500,
          color: 'var(--tsw-text-secondary)',
          marginBottom: '4px',
        },
        description: {
          fontSize: '11px',
          color: 'var(--tsw-muted)',
          marginBottom: '5px',
        },
      },
    },
    Input: {
      defaultProps: { radius: 7 },
      styles: {
        input: {
          fontSize: '12.5px',
          borderColor: 'var(--tsw-border-strong)',
          backgroundColor: 'var(--tsw-surface)',
        },
      },
    },
    Select: { defaultProps: { radius: 7 } },
    NumberInput: { defaultProps: { radius: 7 } },
    TextInput: { defaultProps: { radius: 7 } },
    Textarea: { defaultProps: { radius: 7 } },
    Checkbox: { defaultProps: { radius: 4, size: 'xs' } },
    Badge: {
      defaultProps: { radius: 6, variant: 'light' },
      styles: { root: { fontWeight: 500, textTransform: 'none' } },
    },
    Table: { defaultProps: { highlightOnHover: true, horizontalSpacing: 14, verticalSpacing: 10 } },
    Paper: { defaultProps: { radius: 10 } },
    Modal: { defaultProps: { radius: 12 } },
    Alert: { defaultProps: { radius: 8 } },
    Menu: { defaultProps: { radius: 10 } },
    SegmentedControl: {
      defaultProps: { radius: 7 },
      styles: {
        root: {
          backgroundColor: 'var(--tsw-surface-card)',
          border: '1px solid var(--tsw-border)',
          padding: '2px',
        },
        label: {
          fontWeight: 500,
          fontSize: '12px',
        },
      },
    },
  },
  focusRing: 'auto',
});
