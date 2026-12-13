import {
  ActionIcon,
  Alert,
  Badge,
  Box,
  Button,
  Group,
  Menu,
  NumberInput,
  Stack,
  Table,
  Text,
  TextInput,
  Tooltip,
} from '@mantine/core';
import { useEffect, useMemo, useState } from 'react';
import { api, downloadFile } from '../api';
import type { EditMaterialTarget } from '../components/EditMaterialModal';
import { Icon } from '../components/Icons';
import type { LogTarget } from '../components/LogDrawer';
import { PaginationFooter } from '../components/PaginationFooter';
import { ChildStepBar, MotherStepBar } from '../components/StepProgress';
import type { DashboardResponse, RunStatus, WorkspaceRunView } from '../types';

const RUN_STATUS_META: Record<string, { label: string; color: string }> = {
  queued: { label: '排队中', color: 'gray' },
  running: { label: '运行中', color: 'azure' },
  discovered: { label: '已发现', color: 'celadon' },
  completed: { label: '已完成', color: 'bamboo' },
  partial: { label: '部分完成', color: 'amber' },
  failed: { label: '执行失败', color: 'cinnabar' },
  skipped: { label: '已跳过', color: 'amber' },
  paused: { label: '已暂停', color: 'gray' },
};

const PROXY_MODE_LABELS: Record<string, string> = {
  direct: '本机直连',
  cliproxy: 'CLIProxy Sticky',
  b2proxy: 'B2Proxy Sticky',
  proxy1024: '1024Proxy Sticky',
  custom_template: '自定义 Sticky',
  static_list: '静态代理列表',
};

const STATUS_TABS: { value: string; label: string }[] = [
  { value: '', label: '全部流水线' },
  { value: 'running', label: '运行中' },
  { value: 'queued', label: '排队中' },
  { value: 'completed', label: '已完成' },
  { value: 'partial', label: '部分完成' },
  { value: 'failed', label: '异常失败' },
  { value: 'discovered', label: '仅已发现' },
  { value: 'skipped', label: '已跳过' },
];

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
  const [feedback, setFeedback] = useState<{ tone: 'bamboo' | 'cinnabar' | 'azure'; text: string } | null>(null);
  const [page, setPage] = useState(1);
  const [pageSize, setPageSize] = useState(20);
  const [seatsDraft, setSeatsDraft] = useState<number>(4);
  const [concDraft, setConcDraft] = useState<number>(3);

  const stats = dashboard?.stats;
  const settings = dashboard?.settings;
  const allRuns = dashboard?.runs ?? [];

  useEffect(() => {
    if (settings) {
      setSeatsDraft(settings.defaultSeatsPerWorkspace);
      setConcDraft(settings.motherConcurrency);
    }
  }, [settings?.defaultSeatsPerWorkspace, settings?.motherConcurrency]);

  // 筛选条件改变时自动回到第 1 页
  useEffect(() => {
    setPage(1);
  }, [statusFilter, search]);

  // 实时计算全部状态 Tab 的精确计数
  const tabCounts = useMemo(() => {
    const map: Record<string, number> = { '': allRuns.length };
    for (const r of allRuns) {
      map[r.status] = (map[r.status] ?? 0) + 1;
    }
    return map;
  }, [allRuns]);

  // 本地毫秒级状态与关键字筛选
  const runs = useMemo(() => {
    const q = search.trim().toLowerCase();
    return allRuns.filter((r) => {
      if (statusFilter && r.status !== statusFilter) return false;
      if (q) {
        const hitMother = r.motherEmail.toLowerCase().includes(q);
        const hitWs = (r.workspaceName ?? '').toLowerCase().includes(q);
        const hitChild = r.children.some((c) => c.email.toLowerCase().includes(q));
        if (!hitMother && !hitWs && !hitChild) return false;
      }
      return true;
    });
  }, [allRuns, statusFilter, search]);

  const totalPages = Math.max(1, Math.ceil(runs.length / pageSize));
  const safePage = Math.min(page, totalPages);

  const pageRuns = useMemo(() => {
    const start = (safePage - 1) * pageSize;
    return runs.slice(start, start + pageSize);
  }, [runs, safePage, pageSize]);

  function tabCount(tabValue: string): number {
    return tabCounts[tabValue] ?? 0;
  }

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
    <div className="tsw-page-fill">
      {/* 顶部状态标签行 + 核心导入导出与启动按钮（完全对标参考图顶部布局） */}
      <div className="tsw-tab-strip">
        <div className="tsw-status-tabs" role="tablist" aria-label="流水线状态筛选">
          {STATUS_TABS.map((tab) => {
            const cnt = tabCount(tab.value);
            return (
              <button
                key={tab.value || 'all'}
                type="button"
                role="tab"
                className="tsw-status-tab"
                data-active={statusFilter === tab.value || undefined}
                onClick={() => onStatusFilterChange(tab.value)}
              >
                <span>{tab.label}</span>
                {cnt !== null ? <span className="tsw-status-tab-count">{cnt}</span> : null}
              </button>
            );
          })}
        </div>

        <Group gap={8} wrap="wrap">
          <Button
            variant="default"
            size="xs"
            leftSection={<Icon name="upload" size={13} />}
            onClick={() => onOpenImport('mother')}
          >
            导入母号
          </Button>
          <Button
            variant="default"
            size="xs"
            leftSection={<Icon name="upload" size={13} />}
            onClick={() => onOpenImport('child')}
          >
            导入子号
          </Button>
          <Menu shadow="md" width={220}>
            <Menu.Target>
              <Button variant="default" size="xs" leftSection={<Icon name="download" size={13} />}>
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
          <Button
            size="xs"
            leftSection={<Icon name="play" size={13} />}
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
        </Group>
      </div>

      {/* 紧凑搜索与调度参数工具栏 */}
      <div className="tsw-toolbar-card">
        <Group justify="space-between" align="center" wrap="wrap" gap="sm">
          <Group gap={10} wrap="wrap">
            <TextInput
              placeholder="搜索母号邮箱 / 空间名称 / 子号邮箱"
              size="xs"
              w={260}
              leftSection={<Icon name="search" size={13} />}
              value={search}
              onChange={(e) => onSearchChange(e.currentTarget.value)}
            />
            <Group gap={6} wrap="nowrap">
              <Text size="xs" c="dimmed">
                目标子号:
              </Text>
              <NumberInput
                aria-label="每空间目标子号数"
                size="xs"
                w={68}
                min={1}
                max={20}
                allowDecimal={false}
                value={seatsDraft}
                disabled={!settings || busyAction !== null}
                onChange={(v) => {
                  const num = Number(v);
                  if (!Number.isNaN(num)) setSeatsDraft(num);
                }}
                onBlur={() => {
                  const v = Math.min(20, Math.max(1, Math.round(seatsDraft || 4)));
                  setSeatsDraft(v);
                  if (settings && v !== settings.defaultSeatsPerWorkspace) {
                    void quickUpdateSeatsOrConcurrency({ defaultSeatsPerWorkspace: v });
                  }
                }}
              />
            </Group>
            <Group gap={6} wrap="nowrap">
              <Text size="xs" c="dimmed">
                母号并发:
              </Text>
              <NumberInput
                aria-label="母号并发数"
                size="xs"
                w={68}
                min={1}
                max={20}
                allowDecimal={false}
                value={concDraft}
                disabled={!settings || busyAction !== null}
                onChange={(v) => {
                  const num = Number(v);
                  if (!Number.isNaN(num)) setConcDraft(num);
                }}
                onBlur={() => {
                  const v = Math.min(20, Math.max(1, Math.round(concDraft || 3)));
                  setConcDraft(v);
                  if (settings && v !== settings.motherConcurrency) {
                    void quickUpdateSeatsOrConcurrency({ motherConcurrency: v });
                  }
                }}
              />
            </Group>
            <Button
              variant="subtle"
              color="gray"
              size="xs"
              leftSection={<Icon name="proxy" size={13} />}
              onClick={onNavigateProxy}
            >
              代理：{PROXY_MODE_LABELS[stats?.proxyMode ?? 'direct'] ?? stats?.proxyMode}
              {stats?.activeProxyCount ? ` (活跃 ${stats.activeProxyCount})` : ''}
            </Button>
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
              <ActionIcon variant="default" size={30} loading={loading} onClick={onRefresh}>
                <Icon name="refresh" size={14} />
              </ActionIcon>
            </Tooltip>
          </Group>
        </Group>
      </div>

      {feedback ? (
        <Alert
          color={feedback.tone}
          variant="light"
          py={6}
          withCloseButton
          onClose={() => setFeedback(null)}
          style={{ flexShrink: 0 }}
        >
          {feedback.text}
        </Alert>
      ) : null}

      {/* 主列表卡片（flex: 1 撑满剩余高度，内部自滚动，底部分页永久固定显示！） */}
      <div className="tsw-table-card">
        <div className="tsw-table-subbar">
          <Text size="xs" c="dimmed">
            共 <strong>{runs.length}</strong> 条空间流水线 · 待处理母号{' '}
            <strong>{stats?.pendingMothers ?? 0}</strong> · 空闲子号{' '}
            <strong style={{ color: 'var(--tsw-primary)' }}>{stats?.idleChildren ?? 0}</strong> · 已成所有者{' '}
            <strong style={{ color: 'var(--tsw-bamboo)' }}>{stats?.ownerChildren ?? 0}</strong>
          </Text>
          {statusFilter || search ? (
            <Button
              variant="subtle"
              size="compact-xs"
              onClick={() => {
                onStatusFilterChange('');
                onSearchChange('');
              }}
            >
              清空筛选
            </Button>
          ) : null}
        </div>

        <div className="tsw-table-scroll">
          {!pageRuns.length ? (
            <div className="tsw-empty-box">
              <Box className="tsw-empty-icon">
                <Icon name="workflow" size={22} />
              </Box>
              <Text fw={600} size="sm">
                暂无流水线任务
              </Text>
              <Text size="xs" c="dimmed" ta="center" maw={420}>
                导入母号与空闲子号后，点击右上角「一键全自动运行」即可按需分配 Sticky 代理并并发推进全流程。
              </Text>
              <Group gap={8} mt={4}>
                <Button variant="default" size="xs" onClick={() => onOpenImport('mother')}>
                  导入母号
                </Button>
                <Button size="xs" onClick={() => onOpenImport('child')}>
                  导入子号
                </Button>
              </Group>
            </div>
          ) : (
            <div>
              {pageRuns.map((run) => (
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
            </div>
          )}
        </div>

        {/* 永久固定在界面下端的分页栏 */}
        <PaginationFooter
          total={runs.length}
          page={safePage}
          pageSize={pageSize}
          currentPageCount={pageRuns.length}
          onPageChange={setPage}
          onPageSizeChange={(nextSize) => {
            setPageSize(nextSize);
            setPage(1);
          }}
        />
      </div>
    </div>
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
      <div className="tsw-run-header">
        <Group gap={10} wrap="nowrap" style={{ minWidth: 250, flex: '1 1 260px' }}>
          <ActionIcon
            variant="subtle"
            color="gray"
            size="sm"
            aria-label={isOpen ? '收起子号详情' : '展开子号详情'}
            onClick={onToggle}
          >
            <Icon name={isOpen ? 'chevron-down' : 'chevron-right'} size={14} />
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
            <Group gap={8} mt={2} wrap="wrap">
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

        <Box style={{ flex: '2 1 420px' }}>
          <MotherStepBar
            step={run.step}
            status={run.status}
            targetCount={run.children.length || run.targetCount}
            invitedCount={run.invitedCount}
            joinedCount={run.joinedCount}
            ownerCount={run.ownerCount}
          />
          {run.errorMsg ? (
            <Text size="xs" c={run.status === 'skipped' ? 'amber' : 'cinnabar'} mt={3}>
              {run.errorMsg}
            </Text>
          ) : null}
        </Box>

        <Group gap={6} wrap="nowrap">
          <Button
            variant="subtle"
            size="compact-xs"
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
              size="compact-xs"
              loading={busyAction === `retry-run:${run.id}`}
              disabled={busyAction !== null}
              onClick={onRetryRun}
            >
              {run.status === 'discovered' ? '继续跑完整流程' : '续跑重试'}
            </Button>
          ) : null}
        </Group>
      </div>

      {isOpen || explicitOpen ? (
        <Box className="tsw-run-children">
          {!run.children.length ? (
            <Text size="xs" c="dimmed" px={12} py={8}>
              尚未分配子号（发现空间并核对空位后自动从空闲子号池锁定）
            </Text>
          ) : (
            <Table fz="xs" verticalSpacing={7} horizontalSpacing={10} highlightOnHover>
              <Table.Thead>
                <Table.Tr>
                  <Table.Th w={40}>#</Table.Th>
                  <Table.Th>子号邮箱</Table.Th>
                  <Table.Th>子号 4 步状态条</Table.Th>
                  <Table.Th>独立代理 / 诊断</Table.Th>
                  <Table.Th w={180} ta="right">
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
                          <Text size="xs" c="azure">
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
                                <Icon name="edit" size={13} />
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
                                <Icon name="swap" size={13} />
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
          )}
        </Box>
      ) : null}
    </Box>
  );
}
