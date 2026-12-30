import { Badge, Button, Drawer, Group, Progress, ScrollArea, Stack, Text } from '@mantine/core';
import { formatShortTime } from '../shared/format';
import type { BatchTaskSummaryView } from '../types';
import { Icon } from './Icons';

/**
 * 任务中心抽屉（对标 yhm-gpt--register AccountTaskCenter.vue）：
 * 汇总全部运行中与近期批量 Studio 任务，关闭 Studio 弹窗后后台继续执行，随时在此一键重开工作台。
 */
export function TaskCenterDrawer({
  opened,
  batches,
  loading,
  onClose,
  onRefresh,
  onOpenBatch,
}: {
  opened: boolean;
  batches: BatchTaskSummaryView[];
  loading: boolean;
  onClose: () => void;
  onRefresh: () => void;
  onOpenBatch: (batch: BatchTaskSummaryView) => void;
}) {
  const runningBatches = batches.filter((b) => b.status === 'running');
  const recentBatches = batches.filter((b) => b.status !== 'running');

  function renderCard(batch: BatchTaskSummaryView) {
    const pct = batch.totalCount > 0 ? Math.min(100, Math.round((batch.doneCount / batch.totalCount) * 100)) : 0;
    const isRunning = batch.status === 'running';
    const isDiscover = batch.kind === 'discover';

    return (
      <div
        key={batch.id}
        className="tsw-task-center-card"
        data-running={isRunning || undefined}
      >
        <Group justify="space-between" align="flex-start" gap={8} mb={6} wrap="nowrap">
          <div style={{ minWidth: 0 }}>
            <Group gap={6} mb={2} wrap="wrap">
              <Badge size="xs" variant="light" color={isDiscover ? 'cyan' : 'blue'}>
                {isDiscover ? '发现空间' : '邀请设Owner'}
              </Badge>
              <Badge
                size="xs"
                variant={isRunning ? 'filled' : 'light'}
                color={
                  isRunning
                    ? 'blue'
                    : batch.status === 'stopped'
                      ? 'orange'
                      : batch.failedCount > 0
                        ? 'yellow'
                        : 'teal'
                }
              >
                {isRunning ? `执行中 ${batch.runningCount} · 排队 ${batch.queuedCount}` : batch.status === 'stopped' ? '已停止' : '已结束'}
              </Badge>
            </Group>
            <Text size="sm" fw={600} lineClamp={1}>
              {batch.title}
            </Text>
          </div>
          <Button
            size="compact-xs"
            variant={isRunning ? 'filled' : 'default'}
            onClick={() => {
              onClose();
              onOpenBatch(batch);
            }}
          >
            打开工作台
          </Button>
        </Group>

        <Progress
          value={pct}
          size={5}
          radius="xl"
          animated={isRunning}
          color={batch.failedCount > 0 && !isRunning ? 'orange' : isDiscover ? 'cyan' : 'blue'}
          mb={6}
        />

        <Group justify="space-between" gap={8} wrap="wrap">
          <Group gap={10} wrap="wrap">
            <Text size="xs" c="dimmed" ff="monospace">
              进度 {batch.doneCount}/{batch.totalCount} ({pct}%)
            </Text>
            {isDiscover ? (
              <Text size="xs" c="dimmed">
                有空位 <b style={{ color: 'var(--tsw-bamboo)' }}>{batch.availableSeatMothers}</b> · 满席 <b>{batch.fullSeatMothers}</b> · 失败{' '}
                <b style={{ color: batch.failedCount ? 'var(--tsw-cinnabar)' : undefined }}>{batch.failedCount}</b>
              </Text>
            ) : (
              <Text size="xs" c="dimmed">
                完成 <b style={{ color: 'var(--tsw-bamboo)' }}>{batch.succeededCount}</b> · 部分 <b>{batch.partialCount}</b> · 失败{' '}
                <b style={{ color: batch.failedCount ? 'var(--tsw-cinnabar)' : undefined }}>{batch.failedCount}</b>
              </Text>
            )}
          </Group>
          <Text size="xs" c="dimmed" ff="monospace">
            {formatShortTime(batch.createdAt)}
          </Text>
        </Group>
      </div>
    );
  }

  return (
    <Drawer
      opened={opened}
      onClose={onClose}
      position="right"
      size={480}
      zIndex={220}
      title={
        <Group gap={10}>
          <span className="tsw-studio-title-icon">
            <Icon name="layers" size={16} />
          </span>
          <div>
            <Text fw={700} size="sm">
              批量任务中心
            </Text>
            <Text size="xs" c="dimmed">
              运行中 {runningBatches.length} 个 · 近期记录 {batches.length} 条
            </Text>
          </div>
        </Group>
      }
    >
      <Stack gap="sm" h="calc(100vh - 94px)">
        <Group justify="space-between">
          <Text size="xs" c="dimmed">
            关闭 Studio 弹窗不会中断后台任务，可随时在此点击重开查看进度与重试。
          </Text>
          <Button
            size="compact-xs"
            variant="default"
            leftSection={<Icon name="refresh" size={12} />}
            loading={loading}
            onClick={onRefresh}
          >
            刷新
          </Button>
        </Group>

        <ScrollArea style={{ flex: 1 }} offsetScrollbars>
          {!batches.length ? (
            <div className="tsw-empty-box" style={{ minHeight: 260 }}>
              <div className="tsw-empty-icon">
                <Icon name="layers" size={20} />
              </div>
              <Text size="sm" fw={600}>
                暂无批量任务记录
              </Text>
              <Text size="xs" c="dimmed" ta="center">
                在「母号管理」勾选或筛选母号后，点击「发现空间」或「邀请并设 Owner」即可创建批量任务。
              </Text>
            </div>
          ) : (
            <Stack gap="md" pr={6}>
              {runningBatches.length > 0 ? (
                <Stack gap={8}>
                  <Group gap={6}>
                    <span className="tsw-micro-dot" data-tone="live" />
                    <Text size="xs" fw={600}>
                      正在后台执行 ({runningBatches.length})
                    </Text>
                  </Group>
                  {runningBatches.map(renderCard)}
                </Stack>
              ) : null}

              {recentBatches.length > 0 ? (
                <Stack gap={8}>
                  <Text size="xs" fw={700} c="dimmed">
                    近期批量任务 ({recentBatches.length})
                  </Text>
                  {recentBatches.map(renderCard)}
                </Stack>
              ) : null}
            </Stack>
          )}
        </ScrollArea>
      </Stack>
    </Drawer>
  );
}
