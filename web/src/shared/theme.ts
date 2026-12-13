import { createTheme, type ButtonProps, type MantineTheme } from '@mantine/core';

// 中国传统色阶：青瓷石绿（主色）
const jade = [
  '#eef7f5',
  '#d9ede8',
  '#b4dbd2',
  '#8ac5b8',
  '#63ae9e',
  '#3e8f80',
  '#2b6e63',
  '#225950',
  '#1b463f',
  '#13342f',
] as const;

// 汝窑天青（运行中 / 链路态）
const celadon = [
  '#edf6f8',
  '#d6eaef',
  '#aed4de',
  '#81bccb',
  '#5aa3b5',
  '#3b879a',
  '#2c7285',
  '#225c6c',
  '#1a4956',
  '#133741',
] as const;

// 竹叶翠绿（完成 / 所有者态）
const bamboo = [
  '#eef7f1',
  '#d7ecdf',
  '#afd8bf',
  '#82c29c',
  '#59ac7d',
  '#399364',
  '#2b7a52',
  '#226342',
  '#1a4d33',
  '#123825',
] as const;

// 印泥朱砂（异常 / 印章警示）
const cinnabar = [
  '#fdf1f0',
  '#f9dfdd',
  '#f1beb9',
  '#e79992',
  '#dc766d',
  '#cc564c',
  '#b8433e',
  '#993531',
  '#7c2a27',
  '#60201d',
] as const;

// 秋香琥珀（部分完成 / 提醒）
const amber = [
  '#fcf6ea',
  '#f7e9cc',
  '#eed29b',
  '#e4b868',
  '#d99f3f',
  '#c68628',
  '#a96d1e',
  '#8a5617',
  '#6e4312',
  '#54320d',
] as const;

// 远山茶墨（中性灰，带极轻暖宣色调）
const ink = [
  '#f7f6f2',
  '#eeece5',
  '#dfddd3',
  '#cbc8bc',
  '#a8a599',
  '#7e847e',
  '#5d6661',
  '#424c48',
  '#2b3431',
  '#1b2321',
] as const;

export const appTheme = createTheme({
  primaryColor: 'jade',
  primaryShade: { light: 6, dark: 4 },
  colors: {
    jade,
    celadon,
    bamboo,
    cinnabar,
    amber,
    ink,
    // 兼容现有语义色别名，全部统一到东方传统色阶
    indigo: jade,
    teal: jade,
    cyan: celadon,
    blue: celadon,
    violet: celadon,
    green: bamboo,
    success: bamboo,
    red: cinnabar,
    error: cinnabar,
    yellow: amber,
    orange: amber,
    warning: amber,
    gray: ink,
  },
  defaultRadius: '10px',
  black: '#1a2320',
  white: '#fcfbf7',
  fontFamily:
    '"DM Sans", "PingFang SC", "HarmonyOS Sans SC", "Microsoft YaHei UI", "Hiragino Sans GB", sans-serif',
  fontFamilyMonospace: '"JetBrains Mono", ui-monospace, SFMono-Regular, monospace',
  headings: {
    fontFamily:
      '"Noto Serif SC", "Source Han Serif SC", "Songti SC", "STZhongsong", "PingFang SC", "Microsoft YaHei UI", serif',
    fontWeight: '600',
    sizes: {
      h1: { fontSize: '30px', lineHeight: '1.3' },
      h2: { fontSize: '23px', lineHeight: '1.35' },
      h3: { fontSize: '20px', lineHeight: '1.4' },
      h4: { fontSize: '15px', lineHeight: '1.5' },
    },
  },
  fontSizes: { xs: '12px', sm: '13.5px', md: '15px', lg: '22px', xl: '30px' },
  spacing: { xs: '8px', sm: '12px', md: '16px', lg: '24px', xl: '32px' },
  components: {
    Button: {
      defaultProps: { size: 'sm', radius: 'xl' },
      vars: (_theme: MantineTheme, props: ButtonProps) => ({
        root: {
          '--button-height':
            props.size === 'xs'
              ? '30px'
              : props.size === 'sm'
                ? '36px'
                : props.size === 'lg' || props.size === 'xl'
                  ? '44px'
                  : '38px',
          '--button-fz': props.size === 'xs' ? '12.5px' : '13.5px',
          '--button-radius': '999px',
        },
      }),
    },
    ActionIcon: {
      defaultProps: { radius: 'xl' },
    },
    Input: {
      defaultProps: { radius: 10 },
      styles: { input: { fontSize: '13.5px' } },
    },
    Select: {
      defaultProps: { radius: 10 },
    },
    NumberInput: {
      defaultProps: { radius: 10 },
    },
    TextInput: {
      defaultProps: { radius: 10 },
    },
    Textarea: {
      defaultProps: { radius: 12 },
    },
    Checkbox: { defaultProps: { radius: 'md', size: 'sm' } },
    Badge: { defaultProps: { radius: 'xl', variant: 'light' } },
    Table: { defaultProps: { highlightOnHover: true, horizontalSpacing: 16, verticalSpacing: 12 } },
    Paper: { defaultProps: { radius: 16 } },
    Modal: { defaultProps: { radius: 20 } },
    Drawer: { defaultProps: { radius: 0 } },
    Alert: { defaultProps: { radius: 14 } },
    Menu: { defaultProps: { radius: 14 } },
    SegmentedControl: { defaultProps: { radius: 'xl' } },
  },
  focusRing: 'auto',
});
