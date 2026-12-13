import { Group, Text } from '@mantine/core';
import './brand.css';

/**
 * 新中式「朱砂印记」品牌标识：
 * 以宋式闲章为灵感，采用极简几何「青岚席监」朱砂方印搭配典雅衬线品名。
 */
export default function BrandIdentity({ compact = false }: { compact?: boolean }) {
  return (
    <Group className="brand-identity" gap={10} wrap="nowrap" role="img" aria-label="青岚席监 TeamSeatWatch">
      <span className="brand-seal" aria-hidden="true">
        <svg width="18" height="18" viewBox="0 0 24 24" fill="none">
          {/* 极简几何回纹与四席归位印记 */}
          <rect x="3.5" y="3.5" width="17" height="17" rx="3" stroke="currentColor" strokeWidth="1.7" />
          <path d="M8 9.2h8M12 6.8v10.4M8.5 13.4h7M9 17h6" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" />
        </svg>
      </span>
      {!compact ? (
        <span className="brand-titles" aria-hidden="true">
          <Text component="span" className="brand-wordmark">
            青岚席监
          </Text>
          <Text component="span" className="brand-submark">
            TeamSeatWatch
          </Text>
        </span>
      ) : null}
    </Group>
  );
}
