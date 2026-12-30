import { Tooltip } from '@mantine/core';
import { formatShortTime, SUB2_STEP_LABELS } from '../shared/format';
import type { Sub2Status, Sub2Step } from '../types';

const AUTH_STEPS: Sub2Step[] = ['proxy', 'login', 'authorize', 'workspace', 'exchange'];

/**
 * 子号 Sub2API OAuth 授权状态与 5 步实时微进度指示器：
 * - 授权中：绿点呼吸 + 当前步骤中文名 + 5 段微进度条；
 * - 已就绪：微圆点「已入库」+ Token 到期时间与空间尾号；
 * - 授权失败：微红点 + 悬浮显示脱敏后的具体错误诊断。
 */
export function Sub2StatusCell({
  status,
  step,
  hasJson,
  expiresAt,
  updatedAt,
  workspaceId,
  error,
}: {
  status: Sub2Status;
  step: Sub2Step;
  hasJson: boolean;
  expiresAt?: string | null | undefined;
  updatedAt?: string | null | undefined;
  workspaceId?: string | null | undefined;
  error?: string | null | undefined;
}) {
  if (status === 'authorizing') {
    const activeIdx = Math.max(0, AUTH_STEPS.indexOf(step));
    const stepLabel = SUB2_STEP_LABELS[step] ?? '授权中';
    return (
      <div style={{ display: 'inline-flex', flexDirection: 'column', gap: 4 }}>
        <span className="tsw-dot-chip" data-tone="live" style={{ width: 'fit-content' }}>
          <span className="tsw-micro-dot" data-tone="live" />
          <span>{stepLabel}...</span>
        </span>
        <div
          style={{
            display: 'inline-flex',
            alignItems: 'center',
            gap: 3,
            paddingLeft: 2,
          }}
          title={`实时步骤：${stepLabel} (${activeIdx + 1}/${AUTH_STEPS.length})`}
        >
          {AUTH_STEPS.map((s, idx) => (
            <span
              key={s}
              style={{
                width: 14,
                height: 3,
                borderRadius: 999,
                background:
                  idx < activeIdx
                    ? 'var(--tsw-bamboo)'
                    : idx === activeIdx
                      ? 'var(--tsw-text)'
                      : 'var(--tsw-border-strong)',
                transition: 'background-color 180ms ease',
              }}
            />
          ))}
        </div>
      </div>
    );
  }

  if (status === 'failed') {
    return (
      <Tooltip label={error || 'Sub2API OAuth 授权失败'} multiline maw={340} withArrow>
        <div style={{ display: 'inline-flex', flexDirection: 'column', gap: 2 }}>
          <span className="tsw-dot-chip" data-tone="err" style={{ width: 'fit-content' }}>
            <span className="tsw-micro-dot" data-tone="err" />
            <span>授权失败</span>
          </span>
          <span
            style={{
              fontSize: 11,
              color: 'var(--tsw-cinnabar-text)',
              maxWidth: 165,
              overflow: 'hidden',
              textOverflow: 'ellipsis',
              whiteSpace: 'nowrap',
            }}
          >
            {error || '点击重获或查看日志'}
          </span>
        </div>
      </Tooltip>
    );
  }

  if (status === 'ready' || hasJson) {
    const wsTail = workspaceId ? workspaceId.slice(-6) : null;
    return (
      <Tooltip
        label={`已加密存入数据库${workspaceId ? ` · 绑定空间 ${workspaceId}` : ''}${updatedAt ? ` · 更新于 ${formatShortTime(updatedAt)}` : ''}`}
        withArrow
        openDelay={180}
      >
        <div style={{ display: 'inline-flex', flexDirection: 'column', gap: 2 }}>
          <span className="tsw-dot-chip" data-tone="ok" style={{ width: 'fit-content' }}>
            <span className="tsw-micro-dot" data-tone="ok" />
            <span>已入库</span>
            {wsTail ? (
              <span style={{ fontFamily: 'var(--tsw-font-mono)', opacity: 0.78 }}>#{wsTail}</span>
            ) : null}
          </span>
          {expiresAt ? (
            <span
              style={{
                fontSize: 10.5,
                color: 'var(--tsw-muted)',
                fontFamily: 'var(--tsw-font-mono)',
              }}
            >
              至 {formatShortTime(expiresAt)}
            </span>
          ) : null}
        </div>
      </Tooltip>
    );
  }

  return (
    <span style={{ fontSize: 12, color: 'var(--tsw-muted)' }}>未授权</span>
  );
}
