import {
  Group,
  Progress,
  SegmentedControl,
  Select,
  Table,
  Text,
  TextInput,
} from '@mantine/core';
import { useEffect, useMemo, useState } from 'react';
import { api, downloadFile } from '../api';
import { Icon } from '../components/Icons';
import { PaginationFooter } from '../components/PaginationFooter';
import { pushToast } from '../components/ToastHost';
import {
  formatClockMs,
  formatRunDuration,
  formatShortTime,
  STAGE_LABELS,
} from '../shared/format';
import type { BatchTaskSummaryView, ExecutionLogView } from '../types';

const STAGE_FILTER_OPTIONS = [
  { value: 'all', label: '全部执行阶段' },
  { value: 'login', label: '登录认证' },
  { value: 'discover', label: '发现空间' },
  { value: 'invite', label: '发送邀请' },
  { value: 'accept', label: '接受邀请' },
  { value: 'grant_owner', label: '授予所有者' },
  { value: 'sub2_auth', label: 'Sub2 授权' },
  { value: 'health_check', label: '账号体检' },
  { value: 'remove_member', label: '移除成员' },
  { value: 'change_role', label: '修改角色' },
  { value: 'proxy', label: '代理调度' },
];

/**
 * 运行记录与全局审计页（3+1 菜单中的「运行记录」）：
 * - 视图 1「批量任务历史」：列出所有持久化批量 Studio 批次，支持按类型与状态筛选，点击「打开工作台」直接以 Studio 弹窗回看完整结果或重试失败项；
 * - 视图 2「全局执行日志」：按级别 / 范围 / 关键词检索全库结构化协议与代理日志。
 */
export function RunsHistoryPage({
  batches,
  loadingBatches,
  revision,
  onReloadBatches,
  onOpenBatch,
}: {
  batches: BatchTaskSummaryView[];
  loadingBatches: boolean;
  revision: number;
  onReloadBatches: () => void;
  onOpenBatch: (batch: BatchTaskSummaryView) => void;
}) {
  const [view, setView] = useState<'batches' | 'logs'>('batches');

  // 批次筛选
  const [kindFilter, setKindFilter] = useState<'all' | 'discover' | 'invite_owner'>('all');
  const [batchSearch, setBatchSearch] = useState('');
  const [batchPage, setBatchPage] = useState(1);
  const [batchPageSize, setBatchPageSize] = useState(20);

  // 全局日志筛选
  const [logs, setLogs] = useState<ExecutionLogView[]>([]);
  const [logsLoading, setLogsLoading] = useState(false);
  const [logLevel, setLogLevel] = useState<'all' | 'error' | 'warn' | 'info'>('all');
  const [logStage, setLogStage] = useState<string>('all');
  const [logSearch, setLogSearch] = useState('');
  const [logPage, setLogPage] = useState(1);
  const [logPageSize, setLogPageSize] = useState(20);
  const [exportingLogs, setExportingLogs] = useState(false);

  async function loadLogs() {
    setLogsLoading(true);
    try {
      const items = await api.listLogs({
        level: logLevel === 'all' ? undefined : logLevel,
        stage: logStage === 'all' ? undefined : logStage,
        limit: 400,
      });
      setLogs(items);
    } finally {
      setLogsLoading(false);
    }
  }

  async function handleExportLogs() {
    setExportingLogs(true);
    try {
      const qs = new URLSearchParams();
      if (logLevel !== 'all') qs.set('level', logLevel);
      if (logStage !== 'all') qs.set('stage', logStage);
      qs.set('limit', '2000');
      await downloadFile(
        `/logs/export.txt?${qs.toString()}`,
        `doraemon-execution-logs-${logStage === 'all' ? 'all' : logStage}.txt`,
      );
      pushToast('ok', '已开始下载全局执行日志 (TXT，最多最近 2000 条)');
    } catch (err) {
      pushToast('err', err instanceof Error ? err.message : '导出日志失败');
    } finally {
      setExportingLogs(false);
    }
  }

  useEffect(() => {
    if (view !== 'logs') return;
    void loadLogs();
  }, [view, logLevel, logStage, revision]);

  useEffect(() => {
    setBatchPage(1);
  }, [kindFilter, batchSearch]);

  useEffect(() => {
    setLogPage(1);
  }, [logLevel, logStage, logSearch]);

  const filteredBatches = useMemo(() => {
    const q = batchSearch.trim().toLowerCase();
    return batches.filter((b) => {
      if (kindFilter !== 'all' && b.kind !== kindFilter) return false;
      if (q && !b.title.toLowerCase().includes(q) && !b.id.toLowerCase().includes(q)) return false;
      return true;
    });
  }, [batches, kindFilter, batchSearch]);

  const batchTotalPages = Math.max(1, Math.ceil(filteredBatches.length / batchPageSize));
  const safeBatchPage = Math.min(batchPage, batchTotalPages);
  const pagedBatches = useMemo(() => {
    const start = (safeBatchPage - 1) * batchPageSize;
    return filteredBatches.slice(start, start + batchPageSize);
  }, [filteredBatches, safeBatchPage, batchPageSize]);

  const filteredLogs = useMemo(() => {
    const q = logSearch.trim().toLowerCase();
    if (!q) return logs;
    return logs.filter(
      (l) =>
        l.message.toLowerCase().includes(q) ||
        (l.motherEmail ?? '').toLowerCase().includes(q) ||
        (l.childEmail ?? '').toLowerCase().includes(q) ||
        (l.proxyTag ?? '').toLowerCase().includes(q),
    );
  }, [logs, logSearch]);

  const logTotalPages = Math.max(1, Math.ceil(filteredLogs.length / logPageSize));
  const safeLogPage = Math.min(logPage, logTotalPages);
  const pagedLogs = useMemo(() => {
    const start = (safeLogPage - 1) * logPageSize;
    return filteredLogs.slice(start, start + logPageSize);
  }, [filteredLogs, safeLogPage, logPageSize]);

  return (
    <div className="tsw-page-fill">
      {/* 统一建筑页眉 */}
      <div className="tsw-page-header">
        <div>
          <h1 className="tsw-page-title">运行记录</h1>
          <p className="tsw-page-subtitle">
            批量空间发现 / 定向邀请历史回溯与全局协议执行审计日志
          </p>
        </div>
        <button
          type="button"
          className="tsw-ghost-action"
          style={{ height: 29, padding: '0 10px' }}
          disabled={view === 'batches' ? loadingBatches : logsLoading}
          onClick={() => (view === 'batches' ? onReloadBatches() : void loadLogs())}
        >
          <Icon name="refresh" size={13} />
          <span>{(view === 'batches' ? loadingBatches : logsLoading) ? '刷新中...' : '刷新数据'}</span>
        </button>
      </div>

      {/* 极简下划线视图切换 */}
      <div className="tsw-tab-strip">
        <div className="tsw-status-tabs" role="tablist" aria-label="运行记录视图切换">
          <button
            type="button"
            role="tab"
            className="tsw-status-tab"
            data-active={view === 'batches' || undefined}
            onClick={() => setView('batches')}
          >
            <span>批量任务历史</span>
            <span className="tsw-status-tab-count">{batches.length}</span>
          </button>
          <button
            type="button"
            role="tab"
            className="tsw-status-tab"
            data-active={view === 'logs' || undefined}
            onClick={() => setView('logs')}
          >
            <span>全局执行日志</span>
            {logs.length > 0 ? <span className="tsw-status-tab-count">{logs.length}</span> : null}
          </button>
        </div>
      </div>

      {/* 视图 1：批量 Studio 历史批次 */}
      {view === 'batches' ? (
        <>
          <div className="tsw-toolbar-card">
            <Group justify="space-between" align="center" wrap="wrap" gap="sm">
              <Group gap={8} wrap="wrap">
                <SegmentedControl
                  size="xs"
                  value={kindFilter}
                  onChange={(v) => setKindFilter(v as 'all' | 'discover' | 'invite_owner')}
                  data={[
                    { value: 'all', label: '全部类型' },
                    { value: 'discover', label: '发现空间' },
                    { value: 'invite_owner', label: '邀请设Owner' },
                  ]}
                />
                <TextInput
                  size="xs"
                  w={240}
                  placeholder="搜索批次名称..."
                  leftSection={<Icon name="search" size={13} />}
                  value={batchSearch}
                  onChange={(e) => setBatchSearch(e.currentTarget.value)}
                />
              </Group>
              <Text size="xs" c="dimmed">
                点击任意批次的「打开工作台」可直接恢复 Studio 弹窗回看明细、复制结果或一键重试失败项
              </Text>
            </Group>
          </div>

          <div className="tsw-table-card">
            <div className="tsw-table-scroll">
              {pagedBatches.length > 0 ? (
                <Table highlightOnHover verticalSpacing={9} horizontalSpacing={14} miw={900}>
                  <Table.Thead>
                    <Table.Tr>
                      <Table.Th>批次任务</Table.Th>
                      <Table.Th w={132}>类型 / 席位策略</Table.Th>
                      <Table.Th w={175}>执行进度</Table.Th>
                      <Table.Th w={230}>结果统计</Table.Th>
                      <Table.Th w={100}>状态</Table.Th>
                      <Table.Th w={146}>创建时间 / 耗时</Table.Th>
                      <Table.Th w={114} ta="right">
                        操作
                      </Table.Th>
                    </Table.Tr>
                  </Table.Thead>
                  <Table.Tbody>
                    {pagedBatches.map((b) => {
                      const pct = b.totalCount > 0 ? Math.min(100, Math.round((b.doneCount / b.totalCount) * 100)) : 0;
                      const isRunning = b.status === 'running';
                      const isDiscover = b.kind === 'discover';
                      return (
                        <Table.Tr key={b.id}>
                          <Table.Td>
                            <Text size="xs" fw={500} style={{ color: 'var(--tsw-text)' }}>
                              {b.title}
                            </Text>
                            <Text size="xs" c="dimmed" ff="monospace" mt={2}>
                              并发 {b.motherConcurrency}
                              {!isDiscover ? ` · 子号 ${b.childConcurrency}` : ''}
                            </Text>
                          </Table.Td>
                          <Table.Td>
                            <span className="tsw-meta-line">
                              <span style={{ color: 'var(--tsw-text-secondary)' }}>
                                {isDiscover ? '发现空间' : '邀请设 Owner'}
                              </span>
                              {!isDiscover ? (
                                <>
                                  <span className="tsw-meta-sep">·</span>
                                  <span>
                                    {b.seatMode === 'explicit'
                                      ? `定向 ${b.targetSeats} 子号`
                                      : b.seatMode === 'fill_all'
                                        ? '填满空位'
                                        : `上限 ${b.targetSeats}`}
                                  </span>
                                </>
                              ) : null}
                            </span>
                          </Table.Td>
                          <Table.Td>
                            <Group justify="space-between" mb={4}>
                              <Text size="xs" ff="monospace" fw={500}>
                                {b.doneCount} / {b.totalCount}
                              </Text>
                              <Text size="xs" ff="monospace" c="dimmed">
                                {pct}%
                              </Text>
                            </Group>
                            <Progress
                              value={pct}
                              size={3}
                              radius="xl"
                              animated={isRunning}
                              color={
                                b.failedCount > 0 && !isRunning
                                  ? 'orange'
                                  : pct === 100 && !isRunning
                                    ? 'teal'
                                    : 'ink'
                              }
                            />
                          </Table.Td>
                          <Table.Td>
                            {isDiscover ? (
                              <span className="tsw-meta-line" style={{ fontFamily: 'var(--tsw-font-mono)' }}>
                                <span
                                  style={{
                                    color:
                                      b.availableSeatMothers > 0
                                        ? 'var(--tsw-bamboo-text)'
                                        : 'var(--tsw-muted)',
                                  }}
                                >
                                  有空位 {b.availableSeatMothers}
                                </span>
                                <span className="tsw-meta-sep">·</span>
                                <span>满席 {b.fullSeatMothers}</span>
                                <span className="tsw-meta-sep">·</span>
                                <span
                                  style={{
                                    color:
                                      b.failedCount > 0
                                        ? 'var(--tsw-cinnabar-text)'
                                        : 'var(--tsw-muted)',
                                  }}
                                >
                                  失败 {b.failedCount}
                                </span>
                              </span>
                            ) : (
                              <span className="tsw-meta-line" style={{ fontFamily: 'var(--tsw-font-mono)' }}>
                                <span
                                  style={{
                                    color:
                                      b.succeededCount > 0
                                        ? 'var(--tsw-bamboo-text)'
                                        : 'var(--tsw-muted)',
                                  }}
                                >
                                  完成 {b.succeededCount}
                                </span>
                                <span className="tsw-meta-sep">·</span>
                                <span
                                  style={{
                                    color:
                                      b.partialCount > 0
                                        ? 'var(--tsw-amber-text)'
                                        : 'var(--tsw-muted)',
                                  }}
                                >
                                  部分 {b.partialCount}
                                </span>
                                <span className="tsw-meta-sep">·</span>
                                <span>跳过 {b.skippedCount}</span>
                                <span className="tsw-meta-sep">·</span>
                                <span
                                  style={{
                                    color:
                                      b.failedCount > 0
                                        ? 'var(--tsw-cinnabar-text)'
                                        : 'var(--tsw-muted)',
                                  }}
                                >
                                  失败 {b.failedCount}
                                </span>
                              </span>
                            )}
                          </Table.Td>
                          <Table.Td>
                            <span
                              className="tsw-status-dot"
                              style={{
                                color: isRunning
                                  ? 'var(--tsw-text)'
                                  : b.status === 'stopped'
                                    ? 'var(--tsw-amber-text)'
                                    : b.failedCount > 0
                                      ? 'var(--tsw-cinnabar-text)'
                                      : 'var(--tsw-bamboo-text)',
                              }}
                            >
                              {isRunning ? '执行中' : b.status === 'stopped' ? '已停止' : '已结束'}
                            </span>
                          </Table.Td>
                          <Table.Td>
                            <Text size="xs" ff="monospace">
                              {formatShortTime(b.createdAt)}
                            </Text>
                            <Text size="xs" c="dimmed" ff="monospace">
                              耗时 {formatRunDuration(b.createdAt, b.finishedAt)}
                            </Text>
                          </Table.Td>
                          <Table.Td ta="right">
                            <button
                              type="button"
                              className={isRunning ? 'tsw-soft-action' : 'tsw-ghost-action'}
                              onClick={() => onOpenBatch(b)}
                            >
                              打开工作台
                            </button>
                          </Table.Td>
                        </Table.Tr>
                      );
                    })}
                  </Table.Tbody>
                </Table>
              ) : (
                <div className="tsw-empty-box">
                  <div className="tsw-empty-icon">
                    <Icon name="history" size={22} />
                  </div>
                  <Text fw={600} size="sm">
                    暂无批量运行记录
                  </Text>
                  <Text size="xs" c="dimmed">
                    在「母号管理」执行「发现空间」或「邀请并设 Owner」后，每次批次都会自动持久化记录在这里。
                  </Text>
                </div>
              )}
            </div>

            <PaginationFooter
              total={filteredBatches.length}
              page={safeBatchPage}
              pageSize={batchPageSize}
              currentPageCount={pagedBatches.length}
              onPageChange={setBatchPage}
              onPageSizeChange={(n) => {
                setBatchPageSize(n);
                setBatchPage(1);
              }}
            />
          </div>
        </>
      ) : (
        /* 视图 2：全局执行日志审计 */
        <>
          <div className="tsw-toolbar-card">
            <Group justify="space-between" align="center" wrap="wrap" gap="sm">
              <Group gap={8} wrap="wrap">
                <SegmentedControl
                  size="xs"
                  value={logLevel}
                  onChange={(v) => setLogLevel(v as 'all' | 'error' | 'warn' | 'info')}
                  data={[
                    { value: 'all', label: '全部级别' },
                    { value: 'error', label: '仅错误' },
                    { value: 'warn', label: '仅告警' },
                    { value: 'info', label: '仅常规' },
                  ]}
                />
                <Select
                  size="xs"
                  w={148}
                  allowDeselect={false}
                  data={STAGE_FILTER_OPTIONS}
                  value={logStage}
                  onChange={(v) => setLogStage(v ?? 'all')}
                />
                <TextInput
                  size="xs"
                  w={250}
                  placeholder="搜索母号 / 子号 / 代理标签 / 日志内容..."
                  leftSection={<Icon name="search" size={13} />}
                  value={logSearch}
                  onChange={(e) => setLogSearch(e.currentTarget.value)}
                />
              </Group>
              <Group gap={8}>
                <Text size="xs" c="dimmed">
                  当前匹配 {filteredLogs.length} 条
                </Text>
                <button
                  type="button"
                  className="tsw-ghost-action"
                  style={{ height: 28, padding: '0 10px' }}
                  disabled={exportingLogs}
                  onClick={() => void handleExportLogs()}
                >
                  <Icon name="download" size={12} />
                  <span>{exportingLogs ? '导出中...' : '导出日志 TXT'}</span>
                </button>
              </Group>
            </Group>
          </div>

          <div className="tsw-table-card">
            <div className="tsw-table-scroll">
              {pagedLogs.length > 0 ? (
                <Table highlightOnHover verticalSpacing={7} horizontalSpacing={12} miw={900}>
                  <Table.Thead>
                    <Table.Tr>
                      <Table.Th w={106}>时间</Table.Th>
                      <Table.Th w={86}>级别 / 阶段</Table.Th>
                      <Table.Th w={210}>账号</Table.Th>
                      <Table.Th w={156}>代理标签 / 耗时</Table.Th>
                      <Table.Th>详情</Table.Th>
                    </Table.Tr>
                  </Table.Thead>
                  <Table.Tbody>
                    {pagedLogs.map((l) => (
                      <Table.Tr key={l.id}>
                        <Table.Td>
                          <Text size="xs" ff="monospace" c="dimmed">
                            {formatClockMs(l.createdAt)}
                          </Text>
                        </Table.Td>
                        <Table.Td>
                          <span
                            className="tsw-dot-chip"
                            data-tone={l.level === 'error' ? 'err' : l.level === 'warn' ? 'warn' : 'ok'}
                          >
                            <span
                              className="tsw-micro-dot"
                              data-tone={l.level === 'error' ? 'err' : l.level === 'warn' ? 'warn' : 'ok'}
                            />
                            {STAGE_LABELS[l.stage] ?? l.stage}
                          </span>
                        </Table.Td>
                        <Table.Td>
                          <Text size="xs" ff="monospace" lineClamp={1}>
                            {l.childEmail || l.motherEmail || '系统'}
                          </Text>
                        </Table.Td>
                        <Table.Td>
                          <Group gap={5} wrap="nowrap">
                            {l.proxyTag ? (
                              <Text size="xs" ff="monospace" c="dimmed" lineClamp={1}>
                                {l.proxyTag}
                              </Text>
                            ) : (
                              <Text size="xs" c="dimmed">
                                —
                              </Text>
                            )}
                            {l.durationMs != null ? (
                              <Text size="xs" ff="monospace" c="dimmed">
                                {l.durationMs}ms
                              </Text>
                            ) : null}
                          </Group>
                        </Table.Td>
                        <Table.Td>
                          <Text
                            size="xs"
                            style={{
                              wordBreak: 'break-word',
                              color:
                                l.level === 'error'
                                  ? 'var(--tsw-cinnabar)'
                                  : l.level === 'warn'
                                    ? 'var(--tsw-amber)'
                                    : undefined,
                            }}
                          >
                            {l.message}
                          </Text>
                        </Table.Td>
                      </Table.Tr>
                    ))}
                  </Table.Tbody>
                </Table>
              ) : (
                <div className="tsw-empty-box">
                  <div className="tsw-empty-icon">
                    <Icon name="logs" size={22} />
                  </div>
                  <Text fw={600} size="sm">
                    暂无匹配的日志记录
                  </Text>
                </div>
              )}
            </div>

            <PaginationFooter
              total={filteredLogs.length}
              page={safeLogPage}
              pageSize={logPageSize}
              currentPageCount={pagedLogs.length}
              onPageChange={setLogPage}
              onPageSizeChange={(n) => {
                setLogPageSize(n);
                setLogPage(1);
              }}
            />
          </div>
        </>
      )}
    </div>
  );
}
