import { createTheme, type ButtonProps, type MantineTheme } from '@mantine/core';

// 参考图同款清朗晴山蓝 / 钴蓝主色阶
const azure = [
  '#eff6ff',
  '#dbeafe',
  '#bfdbfe',
  '#93c5fd',
  '#60a5fa',
  '#3b82f6',
  '#2563eb',
  '#1d4ed8',
  '#1e40af',
  '#1e3a8a',
] as const;

// 天青辅助色
const celadon = [
  '#ecfeff',
  '#cffafe',
  '#a5f3fc',
  '#67e8f9',
  '#22d3ee',
  '#06b6d4',
  '#0891b2',
  '#0e7490',
  '#155e75',
  '#164e63',
] as const;

// 清翠竹绿（存活 / 成功 / 所有者）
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

// 警示朱红（过期 / 失败 / 异常）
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

// 琥珀橙（部分完成 / 提醒）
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

// 清爽冷灰中性色
const slate = [
  '#f8fafc',
  '#f1f5f9',
  '#e2e8f0',
  '#cbd5e1',
  '#94a3b8',
  '#64748b',
  '#475569',
  '#334155',
  '#1e293b',
  '#0f172a',
] as const;

export const appTheme = createTheme({
  primaryColor: 'azure',
  primaryShade: { light: 6, dark: 5 },
  colors: {
    azure,
    jade: azure,
    indigo: azure,
    blue: azure,
    celadon,
    cyan: celadon,
    teal: celadon,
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
    gray: slate,
  },
  defaultRadius: '8px',
  black: '#0f172a',
  white: '#ffffff',
  fontFamily:
    '"DM Sans", "PingFang SC", "HarmonyOS Sans SC", "Microsoft YaHei UI", "Hiragino Sans GB", sans-serif',
  fontFamilyMonospace: '"JetBrains Mono", ui-monospace, SFMono-Regular, monospace',
  headings: {
    fontFamily:
      '"PingFang SC", "HarmonyOS Sans SC", "Microsoft YaHei UI", "DM Sans", sans-serif',
    fontWeight: '600',
    sizes: {
      h1: { fontSize: '24px', lineHeight: '1.3' },
      h2: { fontSize: '18px', lineHeight: '1.35' },
      h3: { fontSize: '16px', lineHeight: '1.4' },
      h4: { fontSize: '14px', lineHeight: '1.45' },
    },
  },
  fontSizes: { xs: '12px', sm: '13px', md: '14px', lg: '18px', xl: '24px' },
  spacing: { xs: '8px', sm: '12px', md: '16px', lg: '20px', xl: '24px' },
  components: {
    Button: {
      defaultProps: { size: 'xs', radius: 8 },
      vars: (_theme: MantineTheme, props: ButtonProps) => ({
        root: {
          '--button-height':
            props.size === 'xs'
              ? '30px'
              : props.size === 'sm'
                ? '34px'
                : props.size === 'lg'
                  ? '40px'
                  : '34px',
          '--button-fz': props.size === 'xs' ? '12.5px' : '13px',
          '--button-radius': '8px',
        },
      }),
    },
    ActionIcon: {
      defaultProps: { radius: 8 },
    },
    Input: {
      defaultProps: { radius: 8 },
      styles: { input: { fontSize: '13px' } },
    },
    Select: { defaultProps: { radius: 8 } },
    NumberInput: { defaultProps: { radius: 8 } },
    TextInput: { defaultProps: { radius: 8 } },
    Textarea: { defaultProps: { radius: 8 } },
    Checkbox: { defaultProps: { radius: 4, size: 'xs' } },
    Badge: { defaultProps: { radius: 6, variant: 'light' } },
    Table: { defaultProps: { highlightOnHover: true, horizontalSpacing: 14, verticalSpacing: 10 } },
    Paper: { defaultProps: { radius: 10 } },
    Modal: { defaultProps: { radius: 12 } },
    Alert: { defaultProps: { radius: 8 } },
    Menu: { defaultProps: { radius: 10 } },
    SegmentedControl: { defaultProps: { radius: 8 } },
  },
  focusRing: 'auto',
});
