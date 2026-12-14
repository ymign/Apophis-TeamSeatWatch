import { Badge, Group, Popover, ScrollArea, Stack, Text, Tooltip } from '@mantine/core';
import { useMemo } from 'react';
import {
  formatClockOnly,
  RUN_STATUS_META,
  STAGE_LABELS,
} from '../shared/format';
import type { StepTrailEntry, WorkspaceRunView } from '../types';

/**
 * 现代步骤进度单元格（对标 yhm-gpt--register AccountProgressCell.vue）：
 * - 第一行：语义状态标签 + 当前所处阶段 + 活跃 Sticky 代理标签；
 * - 第二行：近期实际步骤轨迹（步骤1 › 步骤2 › 步骤3）+ 点击弹出完整时间戳时间线；
 * - 错误/跳过提示：单行截断展示，悬浮显示完整诊断说明。
 */
export function ProgressTrailCell({
  run,
  trail,
}: {
  run: WorkspaceRunView;
  trail: StepTrailEntry[];
}) {
  const statusMeta = RUN_STATUS_META[run.status] ?? {
    label: run.status,
    colorVar: 'var(--tsw-muted)',
    badgeColor: 'gray',
  };

  // 提取去重且有序的阶段简称轨迹（最多展示最近 4 步，避免单行过宽）
  const stageTrail = useMemo(() => {
    const seq: string[] = [];
    for (const item of trail) {
      const label = STAGE_LABELS[item.stage] ?? item.stage;
      if (seq[seq.length - 1] !== label) {
        seq.push(label);
      }
    }
    if (!seq.length && run.step && run.step !== 'pending') {
      seq.push(STAGE_LABELS[run.step] ?? run.step);
    }
    return seq.slice(-4);
  }, [trail, run.step]);

  const latestMsg = trail.length ? trail[trail.length - 1]?.message : null;
  const detailText = run.errorMsg || latestMsg || (run.status === 'queued' ? '等待并发槽位派发...' : '');

  return (
    <div className="tsw-progress-cell">
      <div className="tsw-progress-top">
        <span className="tsw-status-dot" style={{ color: statusMeta.colorVar }}>
          {statusMeta.label}
        </span>
        <span className="tsw-progress-stage">
          {STAGE_LABELS[run.step] ?? run.step}
        </span>
        {run.activeProxyTag ? (
          <Badge
            size="xs"
            variant="outline"
            color="gray"
            style={{ fontFamily: 'var(--mantine-font-family-monospace)' }}
          >
            {run.activeProxyTag}
          </Badge>
        ) : null}
        {trail.length > 0 ? (
          <Popover width={440} position="bottom-start" withArrow shadow="md" zIndex={320}>
            <Popover.Target>
              <button type="button" className="tsw-trail-trigger">
                {trail.length} 步 · 查看
              </button>
            </Popover.Target>
            <Popover.Dropdown p={12}>
              <Group justify="space-between" mb={8}>
                <Text size="xs" fw={700}>
                  步骤执行时间线 · {run.motherEmail}
                </Text>
                <Text size="xs" c="dimmed" ff="monospace">
                  共 {trail.length} 条
                </Text>
              </Group>
              <ScrollArea.Autosize mah={280} offsetScrollbars>
                <Stack gap={6} pr={4}>
                  {trail.map((entry, idx) => {
                    const color =
                      entry.level === 'error'
                        ? 'var(--tsw-cinnabar)'
                        : entry.level === 'warn'
                          ? 'var(--tsw-amber)'
                          : 'var(--tsw-bamboo)';
                    return (
                      <div key={`${entry.createdAt}-${idx}`} className="tsw-timeline-row">
                        <span className="tsw-timeline-dot" style={{ background: color }} />
                        <div style={{ flex: 1, minWidth: 0 }}>
                          <Group gap={6} justify="space-between" wrap="nowrap">
                            <Group gap={6} wrap="nowrap">
                              <Text size="xs" fw={600}>
                                {STAGE_LABELS[entry.stage] ?? entry.stage}
                              </Text>
                              {entry.proxyTag ? (
                                <Text size="xs" ff="monospace" c="dimmed">
                                  {entry.proxyTag}
                                </Text>
                              ) : null}
                            </Group>
                            <Text size="xs" ff="monospace" c="dimmed" style={{ flexShrink: 0 }}>
                              {formatClockOnly(entry.createdAt)}
                              {entry.durationMs != null ? ` · ${entry.durationMs}ms` : ''}
                            </Text>
                          </Group>
                          <Text
                            size="xs"
                            c={entry.level === 'error' ? 'red' : entry.level === 'warn' ? 'orange' : 'dimmed'}
                            style={{ wordBreak: 'break-word', lineHeight: 1.45 }}
                          >
                            {entry.message}
                          </Text>
                        </div>
                      </div>
                    );
                  })}
                </Stack>
              </ScrollArea.Autosize>
            </Popover.Dropdown>
          </Popover>
        ) : null}
      </div>

      {stageTrail.length > 0 ? (
        <div className="tsw-trail-pills">
          {stageTrail.map((label, idx) => (
            <span key={`${label}-${idx}`} className="tsw-trail-step">
              {idx > 0 ? <span className="tsw-trail-arrow">›</span> : null}
              <span>{label}</span>
            </span>
          ))}
        </div>
      ) : null}

      {detailText ? (
        <Tooltip label={detailText} multiline maw={420} withArrow openDelay={260}>
          <div
            className="tsw-progress-detail"
            data-tone={
              run.status === 'failed'
                ? 'error'
                : run.status === 'skipped' || run.status === 'partial'
                  ? 'warn'
                  : undefined
            }
          >
            {detailText}
          </div>
        </Tooltip>
      ) : null}
    </div>
  );
}
