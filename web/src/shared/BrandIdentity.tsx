import { Group, Text } from '@mantine/core';
import './brand.css';

/**
 * 左侧栏极简品牌标识：实心曜石黑圆角方块 + 极简哆啦A梦铃铛几何标 + 现代无衬线标题
 */
export default function BrandIdentity({ compact = false }: { compact?: boolean }) {
  return (
    <Group className="brand-identity" gap={10} wrap="nowrap" role="img" aria-label="哆啦A梦 TSW 工作台">
      <span className="brand-mark" aria-hidden="true">
        <svg width="16" height="16" viewBox="0 0 20 20" fill="none">
          <circle cx="10" cy="10" r="6.8" stroke="currentColor" strokeWidth="1.65" />
          <line x1="3.6" y1="8.2" x2="16.4" y2="8.2" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" />
          <circle cx="10" cy="12" r="1.45" fill="currentColor" />
          <line x1="10" y1="13.4" x2="10" y2="16.6" stroke="currentColor" strokeWidth="1.45" strokeLinecap="round" />
        </svg>
      </span>
      {!compact ? (
        <span className="brand-titles" aria-hidden="true">
          <Text component="span" className="brand-wordmark">
            哆啦A梦
          </Text>
          <Text component="span" className="brand-submark">
            TSW 工作台
          </Text>
        </span>
      ) : null}
    </Group>
  );
}
