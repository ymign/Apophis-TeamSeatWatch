import {
  ActionIcon,
  Alert,
  Badge,
  Box,
  Button,
  Group,
  Menu,
  NumberInput,
  Select,
  Stack,
  Table,
  Text,
  TextInput,
  Title,
  Tooltip,
} from '@mantine/core';
import { useState } from 'react';
import { api, downloadFile } from '../api';
import { InkLandscapeMotif } from '../components/ChineseMotif';
import type { EditMaterialTarget } from '../components/EditMaterialModal';
import { Icon } from '../components/Icons';
import type { LogTarget } from '../components/LogDrawer';
import { ChildStepBar, MotherStepBar } from '../components/StepProgress';
import type { DashboardResponse, RunStatus, WorkspaceRunView } from '../types';

const RUN_STATUS_META: Record<string, { label: string; color: string }> = {
  queued: { label: '排队中', color: 'gray' },
  running: { label: '运行中', color: 'celadon' },
  discovered: { label: '已发现', color: 'jade' },
  completed: { label: '已完成', color: 'bamboo' },
  partial: { label: '部分完成', color: 'amber' },
  failed: { label: '执行失败', color: 'cinnabar' },
  skipped: { label: '已跳过', color: 'amber' },
  paused: { label: '已暂停', color: 'gray' },
};

const PROXY_MODE_LABELS: Record<string, string> = {
  direct: '本机直连',
  cliproxy: 'CLIProxy 按需 Sticky',
  b2proxy: 'B2Proxy 按需 Sticky',
  proxy1024: '1024Proxy 按需 Sticky',
  custom_template: '自定义动态 Sticky',
  static_list: '静态代理列表',
};

export function PipelineWorkbenchPage({
  dashboard,
  loading,
  statusFilter,
  search,
  onStatusFilterChange,
  onSearchChange,
  onRefresh,
  onOpenLogs,
  onEditMaterial,
  onOpenImport,
  onNavigateProxy,
}: {
  dashboard: DashboardResponse | null;
  loading: boolean;
  statusFilter: string;
  search: string;
  onStatusFilterChange: (v: string) => void;
  onSearchChange: (v: string) => void;
  onRefresh: () => void;
  onOpenLogs: (target: LogTarget) => void;
  onEditMaterial: (target: EditMaterialTarget) => void;
  onOpenImport: (kind: 'mother' | 'child') => void;
  onNavigateProxy: () => void;
}) {
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const [busyAction, setBusyAction] = useState<string | null>(null);
  const [feedback, setFeedback] = useState<{ tone: 'bamboo' | 'cinnabar' | 'jade'; text: string } | null>(null);

  const stats = dashboard?.stats;
  const settings = dashboard?.settings;
  const runs = dashboard?.runs ?? [];

  const totalRunCount = runs.length;
  const completionPct =
    totalRunCount > 0 ? Math.min(100, Math.round(((stats?.completedRuns ?? 0) / totalRunCount) * 100)) : 0;

  function toggleExpand(runId: string) {
    setExpanded((prev) => {
      const next = new Set(prev);
      if (next.has(runId)) next.delete(runId);
      else next.add(runId);
      return next;
    });
  }

  async function runAction(key: string, fn: () => Promise<void>, successText?: string) {
    setBusyAction(key);
    setFeedback(null);
    try {
      await fn();
      if (successText) setFeedback({ tone: 'bamboo', text: successText });
      onRefresh();
    } catch (err) {
      setFeedback({
        tone: 'cinnabar',
        text: err instanceof Error ? err.message : '操作失败，请稍后重试',
      });
    } finally {
      setBusyAction(null);
    }
  }

  async function quickUpdateSeatsOrConcurrency(patch: {
    defaultSeatsPerWorkspace?: number;
    motherConcurrency?: number;
  }) {
    if (!settings) return;
    await runAction('quick-settings', async () => {
      await api.updateSettings({
        defaultSeatsPerWorkspace: patch.defaultSeatsPerWorkspace ?? settings.defaultSeatsPerWorkspace,
        motherConcurrency: patch.motherConcurrency ?? settings.motherConcurrency,
        childConcurrency: settings.childConcurrency,
        proxyMaxRetries: settings.proxyMaxRetries,
        remoteAuthEnabled: settings.remoteAuthEnabled,
      });
    });
  }

  return (
    <Stack gap={18}>
      {/* 卷首画幅：东方留白水墨底纹 + 核心一键操作 */}
      <div className="tsw-bezel">
        <div className="tsw-hero-banner">
          <InkLandscapeMotif />
          <Group justify="space-between" align="center" wrap="wrap" gap="md" style={{ position: 'relative', zIndex: 1 }}>
            <Stack gap={6}>
              <span className="tsw-eyebrow" style={{ width: 'fit-content' }}>
                <span className="tsw-eyebrow-dot" />
                纯协议引擎 · 一号一 Sticky 链路
              </span>
              <Title order={2} className="tsw-serif-title" style={{ fontSize: 24 }}>
                流水线工作台
              </Title>
              <Text size="sm" c="dimmed">
                登录母号 · 发现空间 · 分配邀子号 · 子号入群 · 授予所有者，全自动并发推进
              </Text>
            </Stack>

            <Group gap={10} wrap="wrap">
              <Button
                variant="default"
                size="sm"
                leftSection={<Icon name="upload" size={14} />}
                onClick={() => onOpenImport('mother')}
              >
                导入母号
              </Button>
              <Button
                variant="default"
                size="sm"
                leftSection={<Icon name="upload" size={14} />}
                onClick={() => onOpenImport('child')}
              >
                导入子号
              </Button>
              <Menu shadow="md" width={220}>
                <Menu.Target>
                  <Button variant="default" size="sm" leftSection={<Icon name="download" size={14} />}>
                    导出结果
                  </Button>
                </Menu.Target>
                <Menu.Dropdown>
                  <Menu.Item
                    onClick={() =>
                      void runAction(
                        'export-owners',
                        () => downloadFile('/exports/owner-children.txt', 'owner-children.txt'),
                        '已导出所有者子号清单 (TXT)',
                      )
                    }
                  >
                    导出已成所有者子号 (TXT)
                  </Menu.Item>
                  <Menu.Item
                    onClick={() =>
                      void runAction(
                        'export-csv',
                        () => downloadFile('/exports/workspace-summary.csv', 'workspace-summary.csv'),
                        '已导出按空间汇总明细 (CSV)',
                      )
                    }
                  >
                    导出按空间汇总明细 (CSV)
                  </Menu.Item>
                  <Menu.Item
                    onClick={() =>
                      void runAction(
                        'export-failed',
                        () => downloadFile('/exports/failed-accounts.txt', 'failed-accounts.txt'),
                        '已导出异常失败清单 (TXT)',
                      )
                    }
                  >
                    导出异常失败账号清单 (TXT)
                  </Menu.Item>
                </Menu.Dropdown>
              </Menu>

              <button
                type="button"
                className="tsw-cta-primary"
                disabled={busyAction !== null}
                onClick={() =>
                  void runAction(
                    'start-all',
                    async () => {
                      const res = await api.startPipeline({ scope: 'all_pending', mode: 'full' });
                      if (res.queuedCount === 0) {
                        throw new Error('当前没有待处理的母号，请先导入母号');
                      }
                    },
                    '已启动全部待处理母号的全自动流水线',
                  )
                }
              >
                <span>{busyAction === 'start-all' ? '启动中...' : '一键全自动运行'}</span>
                <span className="tsw-cta-orb" aria-hidden="true">
                  <Icon name="play" size={13} />
                </span>
              </button>
            </Group>
          </Group>
        </div>
      </div>

      {/* 非对称雅集 Bento 态势区：左侧账号池总览大卡 + 右侧三张精巧态势卡 */}
      <div className="tsw-bento-grid">
        {/* 左大卡：账号池与完成进度总览 */}
        <div className="tsw-bezel">
          <div className="tsw-bezel-core tsw-bento-card">
            <Group justify="space-between" align="center" mb={12}>
              <Group gap={8}>
                <Text size="xs" fw={600} c="dimmed" style={{ letterSpacing: '0.06em' }}>
                  号池与席位总览
                </Text>
              </Group>
              <Text size="xs" c="dimmed" ff="monospace">
                完成度 {completionPct}%
              </Text>
            </Group>

            <Group justify="space-between" align="flex-end" wrap="wrap" gap="md" mb={14}>
              <div>
                <Text size="xs" c="dimmed" mb={4}>
                  待处理母号
                </Text>
                <Group align="baseline" gap={6}>
                  <span className="tsw-metric-figure">{stats?.pendingMothers ?? 0}</span>
                  <span className="tsw-metric-sub">/ 共 {stats?.totalMothers ?? 0}</span>
                </Group>
              </div>

              <div>
                <Text size="xs" c="dimmed" mb={4}>
                  空闲子号池
                </Text>
                <Group align="baseline" gap={6}>
                  <span className="tsw-metric-figure" style={{ color: 'var(--tsw-jade)' }}>
                    {stats?.idleChildren ?? 0}
                  </span>
                  <span className="tsw-metric-sub">/ 共 {stats?.totalChildren ?? 0}</span>
                </Group>
              </div>

              <div>
                <Text size="xs" c="dimmed" mb={4}>
                  已成所有者
                </Text>
                <Group align="baseline" gap={6}>
                  <span className="tsw-metric-figure" style={{ color: 'var(--tsw-bamboo)' }}>
                    {stats?.ownerChildren ?? 0}
                  </span>
                  <span className="tsw-metric-sub">席</span>
                </Group>
              </div>
            </Group>

            <div className="tsw-bamboo-bar" aria-label={`空间完成进度 ${completionPct}%`}>
              <div className="tsw-bamboo-bar-fill" style={{ width: `${completionPct}%` }} />
            </div>
          </div>
        </div>

        {/* 右侧三张精巧卡片 */}
        <div className="tsw-bento-right">
          {/* 1. 并发运行态 */}
          <div className="tsw-bezel">
            <div className="tsw-bezel-core tsw-bento-card">
              <Group justify="space-between" align="center">
                <Text size="xs" fw={600} c="dimmed">
                  并发运行中
                </Text>
                {stats?.paused ? (
                  <Badge size="xs" color="amber" variant="light">
                    已暂停
                  </Badge>
                ) : stats?.runningRuns ? (
                  <Badge size="xs" color="celadon" variant="dot">
                    推进中
                  </Badge>
                ) : (
                  <Badge size="xs" color="gray" variant="light">
                    空闲
                  </Badge>
                )}
              </Group>
              <Box mt={14}>
                <span
                  className="tsw-metric-figure"
                  style={{ color: stats?.runningRuns ? 'var(--tsw-celadon)' : 'var(--tsw-muted)' }}
                >
                  {stats?.runningRuns ?? 0}
                </span>
                <Text size="xs" c="dimmed" mt={4}>
                  并发上限 {settings?.motherConcurrency ?? 3} 母号
                </Text>
              </Box>
            </div>
          </div>

          {/* 2. 已完成与异常待处理 */}
          <div
            className={`tsw-bezel ${stats?.attentionRuns ? 'tsw-bezel-interactive' : ''}`}
            onClick={() => {
              if (stats?.attentionRuns) {
                onStatusFilterChange(statusFilter === 'failed' ? '' : 'failed');
              }
            }}
          >
            <div className="tsw-bezel-core tsw-bento-card">
              <Group justify="space-between" align="center">
                <Text size="xs" fw={600} c="dimmed">
                  已完成 / 异常
                </Text>
                {stats?.attentionRuns ? (
                  <Badge size="xs" color="cinnabar" variant="light">
                    待处理 {stats.attentionRuns}
                  </Badge>
                ) : (
                  <Badge size="xs" color="bamboo" variant="light">
                    一切正常
                  </Badge>
                )}
              </Group>
              <Box mt={14}>
                <Group align="baseline" gap={8}>
                  <span className="tsw-metric-figure" style={{ color: 'var(--tsw-bamboo)' }}>
                    {stats?.completedRuns ?? 0}
                  </span>
                  <Text size="xs" c={stats?.attentionRuns ? 'cinnabar' : 'dimmed'} fw={600}>
                    异常 {stats?.attentionRuns ?? 0}
                  </Text>
                </Group>
                <Text size="xs" c="dimmed" mt={4}>
                  {stats?.attentionRuns ? '点击快速筛查异常任务' : '单子号失败自动隔离'}
                </Text>
              </Box>
            </div>
          </div>

          {/* 3. 按需代理策略 */}
          <div className="tsw-bezel tsw-bezel-interactive" onClick={onNavigateProxy}>
            <div className="tsw-bezel-core tsw-bento-card">
              <Group justify="space-between" align="center">
                <Text size="xs" fw={600} c="dimmed">
                  代理策略
                </Text>
                <span className="tsw-orb-badge" aria-hidden="true">
                  <Icon name="arrow-up-right" size={14} />
                </span>
              </Group>
              <Box mt={12}>
                <Text size="sm" fw={700} truncate>
                  {PROXY_MODE_LABELS[stats?.proxyMode ?? 'direct'] ?? stats?.proxyMode}
                </Text>
                <Group gap={6} mt={6}>
                  <Badge size="xs" color={stats?.activeProxyCount ? 'jade' : 'gray'} variant="light">
                    活跃链路 {stats?.activeProxyCount ?? 0} 条
                  </Badge>
                </Group>
              </Box>
            </div>
          </div>
        </div>
      </div>

      {/* 清简调度控制带 */}
      <div className="tsw-bezel">
        <div className="tsw-bezel-core" style={{ padding: '14px 18px' }}>
          <Group justify="space-between" align="flex-end" wrap="wrap" gap="md">
            <Group gap="sm" align="flex-end" wrap="wrap">
              <NumberInput
                label="每空间目标子号数"
                size="xs"
                w={136}
                min={1}
                max={20}
                allowDecimal={false}
                value={settings?.defaultSeatsPerWorkspace ?? 4}
                disabled={!settings || busyAction !== null}
                onBlur={(e) => {
                  const v = Number(e.currentTarget.value);
                  if (v >= 1 && v <= 20 && v !== settings?.defaultSeatsPerWorkspace) {
                    void quickUpdateSeatsOrConcurrency({ defaultSeatsPerWorkspace: v });
                  }
                }}
              />
              <NumberInput
                label="母号并发数"
                size="xs"
                w={104}
                min={1}
                max={20}
                allowDecimal={false}
                value={settings?.motherConcurrency ?? 3}
                disabled={!settings || busyAction !== null}
                onBlur={(e) => {
                  const v = Number(e.currentTarget.value);
                  if (v >= 1 && v <= 20 && v !== settings?.motherConcurrency) {
                    void quickUpdateSeatsOrConcurrency({ motherConcurrency: v });
                  }
                }}
              />
              <TextInput
                placeholder="搜索母号 / 空间 / 子号邮箱"
                size="xs"
                w={236}
                leftSection={<Icon name="search" size={14} />}
                value={search}
                onChange={(e) => onSearchChange(e.currentTarget.value)}
              />
              <Select
                placeholder="全部状态"
                clearable
                size="xs"
                w={132}
                value={statusFilter || null}
                onChange={(v) => onStatusFilterChange(v ?? '')}
                data={[
                  { value: 'running', label: '运行中' },
                  { value: 'queued', label: '排队中' },
                  { value: 'completed', label: '已完成' },
                  { value: 'partial', label: '部分完成' },
                  { value: 'failed', label: '执行失败' },
                  { value: 'discovered', label: '仅已发现' },
                  { value: 'skipped', label: '已跳过' },
                ]}
              />
            </Group>

            <Group gap={8} wrap="wrap">
              {stats?.paused ? (
                <Button
                  variant="light"
                  color="bamboo"
                  size="xs"
                  leftSection={<Icon name="play" size={13} />}
                  loading={busyAction === 'resume'}
                  onClick={() =>
                    void runAction('resume', () => api.resumePipeline().then(() => undefined), '已恢复流水线调度')
                  }
                >
                  恢复派发
                </Button>
              ) : (
                <Button
                  variant="default"
                  size="xs"
                  leftSection={<Icon name="pause" size={13} />}
                  loading={busyAction === 'pause'}
                  onClick={() =>
                    void runAction('pause', () => api.pausePipeline().then(() => undefined), '已暂停新任务派发')
                  }
                >
                  暂停派发
                </Button>
              )}

              <Button
                variant="default"
                size="xs"
                leftSection={<Icon name="compass" size={13} />}
                loading={busyAction === 'discover-all'}
                onClick={() =>
                  void runAction(
                    'discover-all',
                    async () => {
                      const res = await api.startPipeline({ scope: 'all_pending', mode: 'discover_only' });
                      if (res.queuedCount === 0) {
                        throw new Error('当前没有待处理的母号，请先导入母号');
                      }
                    },
                    '已启动全部待处理母号的「仅发现空间」任务',
                  )
                }
              >
                仅批量发现空间
              </Button>

              <Tooltip label="立即刷新">
                <ActionIcon variant="subtle" color="gray" size={30} loading={loading} onClick={onRefresh}>
                  <Icon name="refresh" size={15} />
                </ActionIcon>
              </Tooltip>
            </Group>
          </Group>
        </div>
      </div>

      {feedback ? (
        <Alert
          color={feedback.tone}
          variant="light"
          withCloseButton
          onClose={() => setFeedback(null)}
        >
          {feedback.text}
        </Alert>
      ) : null}

      {/* 多母号并发流水线卷轴列表（支持行展开查看子号 4 步状态） */}
      <div className="tsw-bezel">
        <div className="tsw-bezel-core">
          {!runs.length ? (
            <Stack align="center" gap="sm" py={64} px="md">
              <Box className="tsw-empty-icon">
                <Icon name="workflow" size={24} />
              </Box>
              <Title order={4} className="tsw-serif-title" style={{ fontSize: 17 }}>
                尚无正在运行的流水线
              </Title>
              <Text size="sm" c="dimmed" ta="center" maw={440}>
                导入母号与空闲子号，按需配置 Sticky 代理，点击上方「一键全自动运行」即可并发推进所有空间。
              </Text>
              <Group gap="sm" mt={6}>
                <Button variant="default" size="sm" onClick={() => onOpenImport('mother')}>
                  导入母号
                </Button>
                <Button variant="light" color="jade" size="sm" onClick={() => onOpenImport('child')}>
                  导入子号
                </Button>
              </Group>
            </Stack>
          ) : (
            <Stack gap={0}>
              {runs.map((run) => (
                <RunRowCard
                  key={run.id}
                  run={run}
                  isOpen={expanded.has(run.id) || run.status === 'running' || run.failedCount > 0}
                  explicitOpen={expanded.has(run.id)}
                  onToggle={() => toggleExpand(run.id)}
                  busyAction={busyAction}
                  onRetryRun={() =>
                    void runAction(
                      `retry-run:${run.id}`,
                      () => api.retryRun(run.id).then(() => undefined),
                      `已将母号 ${run.motherEmail} 重新入队续跑`,
                    )
                  }
                  onRetryChild={(childId, email) =>
                    void runAction(
                      `retry-child:${childId}`,
                      () => api.retryChild(run.id, childId).then(() => undefined),
                      `已触发子号 ${email} 单号重试`,
                    )
                  }
                  onReplaceChild={(childId, email) =>
                    void runAction(
                      `replace-child:${childId}`,
                      () => api.replaceChild(run.id, childId).then(() => undefined),
                      `已为 ${email} 从空闲池补位新子号并入队`,
                    )
                  }
                  onOpenLogs={onOpenLogs}
                  onEditMaterial={onEditMaterial}
                />
              ))}
            </Stack>
          )}
        </div>
      </div>
    </Stack>
  );
}

function RunRowCard({
  run,
  isOpen,
  explicitOpen,
  onToggle,
  busyAction,
  onRetryRun,
  onRetryChild,
  onReplaceChild,
  onOpenLogs,
  onEditMaterial,
}: {
  run: WorkspaceRunView;
  isOpen: boolean;
  explicitOpen: boolean;
  onToggle: () => void;
  busyAction: string | null;
  onRetryRun: () => void;
  onRetryChild: (childId: string, email: string) => void;
  onReplaceChild: (childId: string, email: string) => void;
  onOpenLogs: (target: LogTarget) => void;
  onEditMaterial: (target: EditMaterialTarget) => void;
}) {
  const statusMeta = RUN_STATUS_META[run.status as RunStatus] ?? { label: run.status, color: 'gray' };
  const canRetry = ['failed', 'partial', 'paused', 'discovered', 'skipped'].includes(run.status);

  return (
    <Box className="tsw-run-card" data-status={run.status}>
      {/* 母号主行 */}
      <div className="tsw-run-header">
        <Group gap={10} wrap="nowrap" style={{ minWidth: 250, flex: '1 1 260px' }}>
          <ActionIcon
            variant="subtle"
            color="gray"
            size="sm"
            aria-label={isOpen ? '收起子号详情' : '展开子号详情'}
            onClick={onToggle}
          >
            <Icon name={isOpen ? 'chevron-down' : 'chevron-right'} size={15} />
          </ActionIcon>
          <div style={{ minWidth: 0 }}>
            <Group gap={8} wrap="nowrap">
              <Text size="sm" fw={600} ff="monospace" truncate title={run.motherEmail}>
                {run.motherEmail}
              </Text>
              <Badge size="xs" color={statusMeta.color} variant="light">
                {statusMeta.label}
              </Badge>
            </Group>
            <Group gap={8} mt={3} wrap="wrap">
              <Text size="xs" c="dimmed">
                {run.workspaceName ? `空间：${run.workspaceName}` : '等待发现空间'}
                {run.seatLimit != null ? ` · 席位 ${run.seatUsed ?? 0}/${run.seatLimit}` : ''}
              </Text>
              {run.activeProxyTag ? (
                <Badge
                  size="xs"
                  color="celadon"
                  variant="outline"
                  style={{ fontFamily: 'var(--mantine-font-family-monospace)' }}
                >
                  母号链路 {run.activeProxyTag}
                </Badge>
              ) : null}
            </Group>
          </div>
        </Group>

        {/* 母号 5 步青瓷步骤条 */}
        <Box style={{ flex: '2 1 430px' }}>
          <MotherStepBar
            step={run.step}
            status={run.status}
            targetCount={run.children.length || run.targetCount}
            invitedCount={run.invitedCount}
            joinedCount={run.joinedCount}
            ownerCount={run.ownerCount}
          />
          {run.errorMsg ? (
            <Text size="xs" c={run.status === 'skipped' ? 'amber' : 'cinnabar'} mt={5}>
              {run.errorMsg}
            </Text>
          ) : null}
        </Box>

        {/* 行尾操作 */}
        <Group gap={6} wrap="nowrap">
          <Button
            variant="subtle"
            color="gray"
            size="xs"
            leftSection={<Icon name="logs" size={14} />}
            onClick={() =>
              onOpenLogs({
                title: `${run.motherEmail}${run.workspaceName ? ` · ${run.workspaceName}` : ''}`,
                runId: run.id,
              })
            }
          >
            日志
          </Button>
          {canRetry ? (
            <Button
              variant="light"
              color="jade"
              size="xs"
              loading={busyAction === `retry-run:${run.id}`}
              disabled={busyAction !== null}
              onClick={onRetryRun}
            >
              {run.status === 'discovered' ? '继续跑完整流程' : '续跑重试'}
            </Button>
          ) : null}
        </Group>
      </div>

      {/* 子号展开面板 */}
      {isOpen || explicitOpen ? (
        <Box className="tsw-run-children">
          {!run.children.length ? (
            <Text size="xs" c="dimmed" px={14} py={10}>
              尚未分配子号（发现空间并核对空位后自动从空闲子号池锁定）
            </Text>
          ) : (
            <Table.ScrollContainer minWidth={720}>
              <Table fz="xs" verticalSpacing={8} horizontalSpacing={12} highlightOnHover>
                <Table.Thead>
                  <Table.Tr>
                    <Table.Th w={44}>#</Table.Th>
                    <Table.Th>子号邮箱</Table.Th>
                    <Table.Th>子号 4 步状态条</Table.Th>
                    <Table.Th>独立代理 / 诊断</Table.Th>
                    <Table.Th w={200} ta="right">
                      单号操作
                    </Table.Th>
                  </Table.Tr>
                </Table.Thead>
                <Table.Tbody>
                  {run.children.map((child) => (
                    <Table.Tr key={child.id}>
                      <Table.Td c="dimmed" ff="monospace">
                        {child.ordinal}
                      </Table.Td>
                      <Table.Td>
                        <Group gap={6} wrap="nowrap">
                          <Text size="xs" fw={600} ff="monospace">
                            {child.email}
                          </Text>
                          {!child.hasTotp ? (
                            <Badge size="xs" color="gray" variant="light">
                              无2FA
                            </Badge>
                          ) : null}
                        </Group>
                      </Table.Td>
                      <Table.Td>
                        <ChildStepBar step={child.step} status={child.status} />
                      </Table.Td>
                      <Table.Td>
                        <Stack gap={2}>
                          {child.activeProxyTag ? (
                            <Badge
                              size="xs"
                              color="celadon"
                              variant="outline"
                              w="fit-content"
                              style={{ fontFamily: 'var(--mantine-font-family-monospace)' }}
                            >
                              {child.activeProxyTag}
                            </Badge>
                          ) : null}
                          {child.errorMsg ? (
                            <Text size="xs" c="cinnabar">
                              {child.errorMsg}
                            </Text>
                          ) : child.step === 'owner' ? (
                            <Text size="xs" c="bamboo" fw={500}>
                              已确认成为空间所有者
                            </Text>
                          ) : child.status === 'running' ? (
                            <Text size="xs" c="celadon">
                              执行中...
                            </Text>
                          ) : (
                            <Text size="xs" c="dimmed">
                              等待推进
                            </Text>
                          )}
                        </Stack>
                      </Table.Td>
                      <Table.Td>
                        <Group gap={4} justify="flex-end" wrap="nowrap">
                          <Button
                            variant="subtle"
                            color="gray"
                            size="compact-xs"
                            onClick={() =>
                              onOpenLogs({
                                title: `子号 ${child.email}`,
                                runId: run.id,
                                childId: child.childId,
                              })
                            }
                          >
                            日志
                          </Button>
                          {child.status === 'failed' && run.status !== 'running' ? (
                            <>
                              <Button
                                variant="light"
                                color="jade"
                                size="compact-xs"
                                loading={busyAction === `retry-child:${child.childId}`}
                                disabled={busyAction !== null}
                                onClick={() => onRetryChild(child.childId, child.email)}
                              >
                                重试
                              </Button>
                              <Tooltip label="修正该子号密码或 2FA">
                                <ActionIcon
                                  variant="subtle"
                                  color="gray"
                                  size="sm"
                                  onClick={() =>
                                    onEditMaterial({
                                      kind: 'child',
                                      id: child.childId,
                                      email: child.email,
                                      hasTotp: child.hasTotp,
                                    })
                                  }
                                >
                                  <Icon name="edit" size={14} />
                                </ActionIcon>
                              </Tooltip>
                              <Tooltip label="从空闲子号池换一个新子号补位">
                                <ActionIcon
                                  variant="light"
                                  color="amber"
                                  size="sm"
                                  loading={busyAction === `replace-child:${child.childId}`}
                                  disabled={busyAction !== null}
                                  onClick={() => onReplaceChild(child.childId, child.email)}
                                >
                                  <Icon name="swap" size={14} />
                                </ActionIcon>
                              </Tooltip>
                            </>
                          ) : null}
                        </Group>
                      </Table.Td>
                    </Table.Tr>
                  ))}
                </Table.Tbody>
              </Table>
            </Table.ScrollContainer>
          )}
        </Box>
      ) : null}
    </Box>
  );
}
