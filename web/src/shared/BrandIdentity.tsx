import { Group, Text } from '@mantine/core';
import './brand.css';

/**
 * 左侧栏品牌标识：参考图清朗圆角蓝标 + 清雅中文名「青岚席监」
 */
export default function BrandIdentity({ compact = false }: { compact?: boolean }) {
  return (
    <Group className="brand-identity" gap={10} wrap="nowrap" role="img" aria-label="青岚席监 TeamSeatWatch">
      <span className="brand-mark" aria-hidden="true">
        TSW
      </span>
      {!compact ? (
        <span className="brand-titles" aria-hidden="true">
          <Text component="span" className="brand-wordmark">
            青岚席监
          </Text>
          <Text component="span" className="brand-submark">
            空间席位工作台
          </Text>
        </span>
      ) : null}
    </Group>
  );
}
