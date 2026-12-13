import { Group, Text } from '@mantine/core';
import { useEffect, useState } from 'react';
import { Icon } from './Icons';

/**
 * 构建分页按钮序列（如 [1, 2, 3, '...', 12]），完全对标主流管理后台底部页码条。
 */
function buildPageTokens(current: number, totalPages: number): (number | 'ellipsis')[] {
  if (totalPages <= 7) {
    return Array.from({ length: totalPages }, (_, i) => i + 1);
  }
  const tokens: (number | 'ellipsis')[] = [1];
  const start = Math.max(2, current - 1);
  const end = Math.min(totalPages - 1, current + 1);
  if (start > 2) tokens.push('ellipsis');
  for (let p = start; p <= end; p++) tokens.push(p);
  if (end < totalPages - 1) tokens.push('ellipsis');
  tokens.push(totalPages);
  return tokens;
}

/**
 * 永久固定在视图底端的分页栏组件：
 * 左侧：快捷全选/取消全选 + 当前页与总计条数；
 * 右侧：每页条数选择器 + 页码按钮组 + 快捷跳页输入框。
 */
export function PaginationFooter({
  total,
  page,
  pageSize,
  currentPageCount,
  selectedCount,
  onPageChange,
  onPageSizeChange,
  onSelectAllFiltered,
  onClearSelection,
}: {
  total: number;
  page: number;
  pageSize: number;
  currentPageCount: number;
  selectedCount?: number;
  onPageChange: (nextPage: number) => void;
  onPageSizeChange: (nextSize: number) => void;
  onSelectAllFiltered?: () => void;
  onClearSelection?: () => void;
}) {
  const totalPages = Math.max(1, Math.ceil(total / pageSize));
  const safePage = Math.min(Math.max(1, page), totalPages);
  const [jumpText, setJumpText] = useState(String(safePage));

  useEffect(() => {
    setJumpText(String(safePage));
  }, [safePage]);

  function commitJump() {
    const parsed = Number.parseInt(jumpText.trim(), 10);
    if (!Number.isNaN(parsed)) {
      const clamped = Math.min(Math.max(1, parsed), totalPages);
      onPageChange(clamped);
      setJumpText(String(clamped));
    } else {
      setJumpText(String(safePage));
    }
  }

  const tokens = buildPageTokens(safePage, totalPages);

  return (
    <div className="tsw-pagination-bar">
      {/* 左侧：全选操作与条数汇总 */}
      <Group gap={12} wrap="wrap">
        {onSelectAllFiltered && total > 0 ? (
          <button
            type="button"
            className="tsw-page-btn"
            style={{ fontFamily: 'inherit', padding: '0 6px' }}
            onClick={onSelectAllFiltered}
          >
            全选筛选 ({total})
          </button>
        ) : null}
        {onClearSelection && (selectedCount ?? 0) > 0 ? (
          <button
            type="button"
            className="tsw-page-btn"
            style={{ fontFamily: 'inherit', padding: '0 6px', color: 'var(--tsw-primary)' }}
            onClick={onClearSelection}
          >
            取消全选 ({selectedCount})
          </button>
        ) : null}
        <Text size="xs" c="dimmed">
          当前页共 <strong style={{ color: 'var(--tsw-text)', fontFamily: 'var(--mantine-font-family-monospace)' }}>{currentPageCount}</strong> 条 · 共{' '}
          <strong style={{ color: 'var(--tsw-text)', fontFamily: 'var(--mantine-font-family-monospace)' }}>{total}</strong> 条记录
        </Text>
      </Group>

      {/* 右侧：每页条数 + 页码按钮 + 前往第 N 页 */}
      <Group gap={10} wrap="wrap">
        <Group gap={6}>
          <Text size="xs" c="dimmed">
            每页
          </Text>
          <select
            aria-label="每页显示条数"
            className="tsw-page-size-select"
            value={pageSize}
            onChange={(e) => onPageSizeChange(Number(e.target.value) || 20)}
          >
            {[10, 20, 50, 100].map((size) => (
              <option key={size} value={size}>
                {size}
              </option>
            ))}
          </select>
          <Text size="xs" c="dimmed">
            条
          </Text>
        </Group>

        <Group gap={2} wrap="nowrap">
          <button
            type="button"
            className="tsw-page-btn"
            aria-label="上一页"
            disabled={safePage <= 1}
            onClick={() => onPageChange(safePage - 1)}
          >
            <Icon name="chevron-right" size={13} style={{ transform: 'rotate(180deg)' }} />
          </button>

          {tokens.map((tok, idx) =>
            tok === 'ellipsis' ? (
              <span key={`e-${idx}`} style={{ padding: '0 4px', color: 'var(--tsw-muted)' }}>
                ···
              </span>
            ) : (
              <button
                key={tok}
                type="button"
                className="tsw-page-btn"
                data-active={tok === safePage || undefined}
                onClick={() => onPageChange(tok)}
              >
                {tok}
              </button>
            ),
          )}

          <button
            type="button"
            className="tsw-page-btn"
            aria-label="下一页"
            disabled={safePage >= totalPages}
            onClick={() => onPageChange(safePage + 1)}
          >
            <Icon name="chevron-right" size={13} />
          </button>
        </Group>

        <Group gap={6}>
          <Text size="xs" c="dimmed">
            前往
          </Text>
          <input
            type="text"
            inputMode="numeric"
            aria-label="跳转到指定页"
            className="tsw-page-jump"
            value={jumpText}
            onChange={(e) => setJumpText(e.target.value.replace(/[^\d]/g, ''))}
            onBlur={commitJump}
            onKeyDown={(e) => {
              if (e.key === 'Enter') commitJump();
            }}
          />
          <Text size="xs" c="dimmed">
            页
          </Text>
        </Group>
      </Group>
    </div>
  );
}
