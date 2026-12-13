import {
  ActionIcon,
  Alert,
  Badge,
  Box,
  Button,
  Group,
  Menu,
  NumberInput,
  Paper,
  Select,
  SimpleGrid,
  Stack,
  Table,
  Text,
  TextInput,
  Title,
  Tooltip,
} from '@mantine/core';
import { useState } from 'react';
import { api, downloadFile } from '../api';
import type { EditMaterialTarget } from '../components/EditMaterialModal';
import { Icon } from '../components/Icons';
import type { LogTarget } from '../components/LogDrawer';
import { ChildStepBar, MotherStepBar } from '../components/StepProgress';
import type { DashboardResponse, RunStatus, WorkspaceRunView } from '../types';

const RUN_STATUS_META: Record<string, { label: string; color: string }> = {
  queued: { label: '排队中', color: 'gray' },
  running: { label: '运行中', color: 'indigo' },
  discovered: { label: '已发现', color: 'cyan' },
  completed: { label: '已完成', color: 'green' },
  partial: { label: '部分完成', color: 'yellow' },
  failed: { label: '执行失败', color: 'red' },
  skipped: { label: '已跳过', color: 'orange' },
  paused: { label: '已暂停', color: 'gray' },
};

const PROXY_MODE_LABELS: Record<string, string> = {
  direct: '直连模式',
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
  const [feedback, setFeedback] = useState<{ tone: 'green' | 'red' | 'indigo'; text: string } | null>(null);

  const stats = dashboard?.stats;
  const settings = dashboard?.settings;
  const runs = dashboard?.runs ?? [];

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
      if (successText) setFeedback({ tone: 'green', text: successText });
      onRefresh();
    } catch (err) {
      setFeedback({
        tone: 'red',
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
    <Stack gap={20}>
      {/* 页头与主操作按钮 */}
      <Group justify="space-between" align="center" wrap="wrap" gap="sm">
        <div>
          <Title order={2} size="h3">
            流水线工作台
          </Title>
          <Text size="sm" c="dimmed">
            多母号并发全自动推进：登录母号 → 发现空间 → 分配并邀请子号 → 子号接受邀请 → 授予所有者
          </Text>
        </div>

        <Group gap={8} wrap="wrap">
          <Button
            variant="default"
            size="sm"
            leftSection={<Icon name="upload" size={15} />}
            onClick={() => onOpenImport('mother')}
          >
            导入母号
          </Button>
          <Button
            variant="default"
            size="sm"
            leftSection={<Icon name="upload" size={15} />}
            onClick={() => onOpenImport('child')}
          >
            导入子号
          </Button>
          <Menu shadow="md" width={220}>
            <Menu.Target>
              <Button variant="default" size="sm" leftSection={<Icon name="download" size={15} />}>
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
        </Group>
      </Group>

      {/* KPI 状态卡条 */}
      <SimpleGrid cols={{ base: 2, sm: 3, lg: 5 }} spacing="sm">
        <Paper withBorder p="md" radius={12} className="tsw-kpi-card">
          <Text size="xs" c="dimmed" fw={500}>
            母号池 / 待处理
          </Text>
          <Group align="baseline" gap={6} mt={6}>
            <Text size="xl" fw={700} ff="monospace">
              {stats?.pendingMothers ?? 0}
            </Text>
            <Text size="xs" c="dimmed">
              / 共 {stats?.totalMothers ?? 0}
            </Text>
          </Group>
        </Paper>

        <Paper withBorder p="md" radius={12} className="tsw-kpi-card">
          <Text size="xs" c="dimmed" fw={500}>
            空闲子号池 / 已成所有者
          </Text>
          <Group align="baseline" gap={6} mt={6}>
            <Text size="xl" fw={700} ff="monospace" c="indigo">
              {stats?.idleChildren ?? 0}
            </Text>
            <Text size="xs" c="green" fw={600}>
              已成 Owner {stats?.ownerChildren ?? 0}
            </Text>
          </Group>
        </Paper>

        <Paper withBorder p="md" radius={12} className="tsw-kpi-card">
          <Text size="xs" c="dimmed" fw={500}>
            并发运行中
          </Text>
          <Group align="baseline" gap={8} mt={6}>
            <Text size="xl" fw={700} ff="monospace" c={stats?.runningRuns ? 'indigo' : 'dimmed'}>
              {stats?.runningRuns ?? 0}
            </Text>
            {stats?.paused ? (
              <Badge size="xs" color="yellow" variant="light">
                已暂停派发
              </Badge>
            ) : null}
          </Group>
        </Paper>

        <Paper withBorder p="md" radius={12} className="tsw-kpi-card">
          <Text size="xs" c="dimmed" fw={500}>
            已完成空间 / 异常待处理
          </Text>
          <Group align="baseline" gap={8} mt={6}>
            <Text size="xl" fw={700} ff="monospace" c="green">
              {stats?.completedRuns ?? 0}
            </Text>
            <Text size="xs" c={stats?.attentionRuns ? 'red' : 'dimmed'} fw={600}>
              异常 {stats?.attentionRuns ?? 0}
            </Text>
          </Group>
        </Paper>

        <Paper
          withBorder
          p="md"
          radius={12}
          className="tsw-kpi-card tsw-kpi-clickable"
          onClick={onNavigateProxy}
        >
          <Group justify="space-between" gap={4}>
            <Text size="xs" c="dimmed" fw={500}>
              代理策略
            </Text>
            <Badge size="xs" color={stats?.activeProxyCount ? 'indigo' : 'gray'} variant="light">
              活跃 {stats?.activeProxyCount ?? 0} 条
            </Badge>
          </Group>
          <Text size="sm" fw={600} mt={10} truncate>
            {PROXY_MODE_LABELS[stats?.proxyMode ?? 'direct'] ?? stats?.proxyMode}
          </Text>
        </Paper>
      </SimpleGrid>

      {/* 指挥控制条 */}
      <Paper withBorder p="md" radius={12}>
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
              w={230}
              leftSection={<Icon name="search" size={14} />}
              value={search}
              onChange={(e) => onSearchChange(e.currentTarget.value)}
            />
            <Select
              placeholder="全部状态"
              clearable
              size="xs"
              w={130}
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
                color="green"
                size="sm"
                leftSection={<Icon name="play" size={15} />}
                loading={busyAction === 'resume'}
                onClick={() =>
                  void runAction('resume', () => api.resumePipeline().then(() => undefined), '已恢复流水线调度')
                }
              >
                恢复调度
              </Button>
            ) : (
              <Button
                variant="default"
                size="sm"
                leftSection={<Icon name="pause" size={15} />}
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
              size="sm"
              leftSection={<Icon name="compass" size={15} />}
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

            <Button
              size="sm"
              leftSection={<Icon name="play" size={15} />}
              loading={busyAction === 'start-all'}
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
              一键全自动运行
            </Button>

            <Tooltip label="手动刷新">
              <ActionIcon variant="subtle" color="gray" size="lg" loading={loading} onClick={onRefresh}>
                <Icon name="refresh" size={16} />
              </ActionIcon>
            </Tooltip>
          </Group>
        </Group>
      </Paper>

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

      {/* 多母号并发流水线列表（支持行展开看 4 个子号各自微步骤条） */}
      <Paper withBorder radius={12} style={{ overflow: 'hidden' }}>
        {!runs.length ? (
          <Stack align="center" gap="sm" py={56} px="md">
            <Box className="tsw-empty-icon">
              <Icon name="workflow" size={24} />
            </Box>
            <Text fw={600} size="md">
              还没有流水线任务
            </Text>
            <Text size="sm" c="dimmed" ta="center" maw={440}>
              先导入母号和空闲子号，配置好按需 Sticky 代理，点击上方「一键全自动运行」即可并发跑完所有空间。
            </Text>
            <Group gap="sm" mt={4}>
              <Button variant="default" size="sm" onClick={() => onOpenImport('mother')}>
                导入母号
              </Button>
              <Button variant="default" size="sm" onClick={() => onOpenImport('child')}>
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
      </Paper>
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
                  color="violet"
                  variant="outline"
                  style={{ fontFamily: 'var(--mantine-font-family-monospace)' }}
                >
                  母号链路 {run.activeProxyTag}
                </Badge>
              ) : null}
            </Group>
          </div>
        </Group>

        {/* 母号 5 步步骤条 */}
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
            <Text size="xs" c={run.status === 'skipped' ? 'orange' : 'red'} mt={4}>
              {run.errorMsg}
            </Text>
          ) : null}
        </Box>

        {/* 行尾操作 */}
        <Group gap={6} wrap="nowrap">
          <Button
            variant="subtle"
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

      {/* 子号展开面板（每个子号自带 4 步微步骤条与独立代理标识） */}
      {isOpen || explicitOpen ? (
        <Box className="tsw-run-children">
          {!run.children.length ? (
            <Text size="xs" c="dimmed" px={16} py={10}>
              尚未分配子号（发现空间并核对空位后自动从空闲子号池锁定）
            </Text>
          ) : (
            <Table.ScrollContainer minWidth={760}>
              <Table fz="xs" verticalSpacing={8} horizontalSpacing={12} highlightOnHover>
                <Table.Thead>
                  <Table.Tr>
                    <Table.Th w={44}>#</Table.Th>
                    <Table.Th>子号邮箱</Table.Th>
                    <Table.Th>子号 4 步状态条</Table.Th>
                    <Table.Th>独立代理 / 诊断</Table.Th>
                    <Table.Th w={210} ta="right">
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
                              color="cyan"
                              variant="outline"
                              w="fit-content"
                              style={{ fontFamily: 'var(--mantine-font-family-monospace)' }}
                            >
                              {child.activeProxyTag}
                            </Badge>
                          ) : null}
                          {child.errorMsg ? (
                            <Text size="xs" c="red">
                              {child.errorMsg}
                            </Text>
                          ) : child.step === 'owner' ? (
                            <Text size="xs" c="green" fw={500}>
                              已确认成为空间所有者
                            </Text>
                          ) : child.status === 'running' ? (
                            <Text size="xs" c="indigo">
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
                                  color="orange"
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
