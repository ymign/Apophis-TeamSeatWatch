import {
  ActionIcon,
  Alert,
  Badge,
  Button,
  Group,
  Menu,
  Modal,
  NumberInput,
  SegmentedControl,
  Table,
  Text,
  TextInput,
  Tooltip,
} from '@mantine/core';
import { Fragment, useCallback, useEffect, useMemo, useState } from 'react';
import { api } from '../api';
import {
  classifyDiscoverRun,
  computeMotherMeta,
  copyToClipboard,
  formatRunDuration,
  workspaceRemainingSeats,
} from '../shared/format';
import type {
  AppSettings,
  BatchKind,
  BatchTaskDetailView,
  BatchTaskItemView,
  MotherAccountView,
  SeatMode,
} from '../types';
import { ChildSeatsPanel } from './ChildSeatsPanel';
import type { EditMaterialTarget } from './EditMaterialModal';
import { Icon } from './Icons';
import type { LogTarget } from './LogDrawer';
import { ProgressTrailCell } from './ProgressTrailCell';
import { TaskRunSummaryBar } from './TaskRunSummaryBar';

export interface BatchStudioSession {
  kind: BatchKind;
  motherIds: string[];
  batchId?: string | null;
}

const STUDIO_PAGE_SIZES = [30, 50, 100, 200];

/**
 * 宽屏批量执行 Studio 工作台弹窗（对标 yhm-gpt--register TokenRefreshStudio / EmailRebindCheckStudio）：
 * - 支持两种专注模式：
 *   1) `discover`（批量发现空间工作台）：纯协议登录并扫描 Team 空间、角色与剩余空位，完成后可一键将有空位母号送入邀请工作台；
 *   2) `invite_owner`（批量邀请并设所有者工作台）：支持「按上限」与「自动填满全部剩余空位」双策略，启动前核对空闲子号池，行内可展开查看每个子号 4 步进度并单独重试/改密/换号。
 * - 关闭窗口不中断后台任务，可随时从「任务中心」或「运行记录」重开继续查看。
 */
export function BatchStudioModal({
  session,
  mothers,
  settings,
  idleChildrenCount,
  proxyMode,
  revision,
  onClose,
  onBatchMutated,
  onHandoffToInvite,
  onOpenLogs,
  onEditMaterial,
}: {
  session: BatchStudioSession | null;
  mothers: MotherAccountView[];
  settings: AppSettings;
  idleChildrenCount: number;
  proxyMode: string;
  revision: number;
  onClose: () => void;
  onBatchMutated: () => void;
  onHandoffToInvite: (motherIds: string[]) => void;
  onOpenLogs: (target: LogTarget) => void;
  onEditMaterial: (target: EditMaterialTarget) => void;
}) {
  const [batchId, setBatchId] = useState<string | null>(null);
  const [detail, setDetail] = useState<BatchTaskDetailView | null>(null);
  const [configOpen, setConfigOpen] = useState(true);
  const [filter, setFilter] = useState('all');
  const [search, setSearch] = useState('');
  const [page, setPage] = useState(1);
  const [pageSize, setPageSize] = useState(50);
  const [expandedRuns, setExpandedRuns] = useState<Set<string>>(new Set());

  // 可折叠参数配置（启动前可调，亦可保存为全局默认）
  const [seatMode, setSeatMode] = useState<SeatMode>('cap');
  const [targetSeats, setTargetSeats] = useState<number>(settings.defaultSeatsPerWorkspace || 4);
  const [motherConcurrency, setMotherConcurrency] = useState<number>(settings.motherConcurrency || 3);
  const [childConcurrency, setChildConcurrency] = useState<number>(settings.childConcurrency || 4);

  const [busy, setBusy] = useState(false);
  const [savingDefault, setSavingDefault] = useState(false);
  const [retryingRunId, setRetryingRunId] = useState<string | null>(null);
  const [banner, setBanner] = useState<{ tone: 'blue' | 'teal' | 'orange' | 'red'; text: string } | null>(null);
  const [copiedKey, setCopiedKey] = useState<string | null>(null);
  const [nowMs, setNowMs] = useState(() => Date.now());

  const kind: BatchKind = detail?.summary.kind ?? session?.kind ?? 'discover';
  const isDiscover = kind === 'discover';
  const isRunning = detail?.summary.status === 'running';

  // 会话切换时初始化状态
  useEffect(() => {
    if (!session) {
      setBatchId(null);
      setDetail(null);
      setExpandedRuns(new Set());
      setBanner(null);
      return;
    }
    setBatchId(session.batchId ?? null);
    setDetail(null);
    setConfigOpen(!session.batchId);
    setFilter('all');
    setSearch('');
    setPage(1);
    setExpandedRuns(new Set());
    setBanner(null);
    setTargetSeats(settings.defaultSeatsPerWorkspace || 4);
    setMotherConcurrency(settings.motherConcurrency || 3);
    setChildConcurrency(settings.childConcurrency || 4);
    setSeatMode('cap');
  }, [session?.batchId, session?.kind, session?.motherIds.join(',')]);

  const loadBatch = useCallback(async (id: string) => {
    try {
      const next = await api.getBatch(id);
      setDetail(next);
      setSeatMode(next.summary.seatMode);
      setTargetSeats(next.summary.targetSeats);
      setMotherConcurrency(next.summary.motherConcurrency);
      setChildConcurrency(next.summary.childConcurrency);
      if (next.summary.seatMode === 'explicit' && next.items.length === 1 && next.items[0]) {
        const onlyRunId = next.items[0].run.id;
        setExpandedRuns((prev) => (prev.size === 0 ? new Set([onlyRunId]) : prev));
      }
    } catch (err) {
      setBanner({ tone: 'red', text: err instanceof Error ? err.message : '加载批次详情失败' });
    }
  }, []);

  useEffect(() => {
    if (!session || !batchId) return;
    void loadBatch(batchId);
  }, [session, batchId, revision, loadBatch]);

  // 运行中每 2 秒兜底同步一次耗时与批次详情
  useEffect(() => {
    if (!session || !isRunning) return;
    const tick = window.setInterval(() => {
      setNowMs(Date.now());
      if (batchId) void loadBatch(batchId);
    }, 2000);
    return () => window.clearInterval(tick);
  }, [session, isRunning, batchId, loadBatch]);

  useEffect(() => {
    setPage(1);
  }, [filter, search, pageSize]);

  // 预启动目标母号清单（用于启动前预览及空闲子号池自动核算）
  const previewMothers = useMemo(() => {
    if (!session) return [];
    const byId = new Map(mothers.map((m) => [m.id, m]));
    return session.motherIds
      .map((id) => byId.get(id))
      .filter((m): m is MotherAccountView => Boolean(m));
  }, [session, mothers]);

  // 邀请模式启动前：自动核算已发现空间所需子号数 vs 空闲子号池余量
  const seatPrecheck = useMemo(() => {
    let knownNeed = 0;
    let undiscoveredCount = 0;
    let availableMothers = 0;
    let fullOrUnusable = 0;

    for (const m of previewMothers) {
      const meta = computeMotherMeta(m);
      if (meta.discoveryCategory === 'undiscovered' || meta.discoveryCategory === 'failed') {
        undiscoveredCount += 1;
        continue;
      }
      if (!meta.hasAvailableSeat) {
        fullOrUnusable += 1;
        continue;
      }
      availableMothers += 1;
      for (const ws of meta.ownerWorkspaces) {
        const rem = workspaceRemainingSeats(ws) ?? 0;
        if (rem <= 0) continue;
        knownNeed += seatMode === 'fill_all' ? rem : Math.min(targetSeats, rem);
      }
    }
    const estimatedUndiscoveredNeed = undiscoveredCount * targetSeats;
    const totalEstimated = knownNeed + estimatedUndiscoveredNeed;
    return {
      knownNeed,
      undiscoveredCount,
      availableMothers,
      fullOrUnusable,
      totalEstimated,
      enoughForKnown: idleChildrenCount >= knownNeed,
      enoughForTotal: idleChildrenCount >= totalEstimated,
    };
  }, [previewMothers, seatMode, targetSeats, idleChildrenCount]);

  // 实时项统计（驱动顶部可点击 KPI 卡片）
  const itemList: BatchTaskItemView[] = detail?.items ?? [];

  const stats = useMemo(() => {
    const total = detail ? itemList.length : previewMothers.length;
    let running = 0;
    let queued = 0;
    let available = 0;
    let full = 0;
    let unusable = 0;
    let completed = 0;
    let partial = 0;
    let skipped = 0;
    let failed = 0;

    const availableMotherIds = new Set<string>();

    for (const item of itemList) {
      const r = item.run;
      if (r.status === 'running') running += 1;
      else if (r.status === 'queued') queued += 1;

      if (isDiscover) {
        const cat = classifyDiscoverRun(r);
        if (cat === 'available') {
          available += 1;
          availableMotherIds.add(item.motherId);
        } else if (cat === 'full') full += 1;
        else if (cat === 'unusable') unusable += 1;
        else if (cat === 'failed') failed += 1;
      } else {
        if (r.status === 'completed') completed += 1;
        else if (r.status === 'partial') partial += 1;
        else if (r.status === 'skipped') skipped += 1;
        else if (r.status === 'failed' || r.status === 'paused') failed += 1;
      }
    }

    const done = detail ? total - running - queued : 0;
    const retryableCount = itemList.filter((i) =>
      ['failed', 'partial', 'paused'].includes(i.run.status),
    ).length;

    return {
      total,
      done,
      running,
      queued,
      available,
      full,
      unusable,
      completed,
      partial,
      skipped,
      failed,
      retryableCount,
      availableMotherIds: [...availableMotherIds],
    };
  }, [detail, itemList, previewMothers.length, isDiscover]);

  const filteredItems = useMemo(() => {
    const q = search.trim().toLowerCase();
    return itemList.filter((item) => {
      const r = item.run;
      if (filter !== 'all') {
        if (isDiscover) {
          const cat = classifyDiscoverRun(r);
          if (filter === 'active' && cat !== 'running' && cat !== 'queued') return false;
          if (filter !== 'active' && cat !== filter) return false;
        } else {
          if (filter === 'active' && r.status !== 'running' && r.status !== 'queued') return false;
          if (filter === 'completed' && r.status !== 'completed') return false;
          if (filter === 'partial' && r.status !== 'partial') return false;
          if (filter === 'skipped' && r.status !== 'skipped') return false;
          if (filter === 'failed' && r.status !== 'failed' && r.status !== 'paused') return false;
        }
      }
      if (q) {
        const hitEmail = r.motherEmail.toLowerCase().includes(q);
        const hitWs = (r.workspaceName ?? '').toLowerCase().includes(q);
        if (!hitEmail && !hitWs) return false;
      }
      return true;
    });
  }, [itemList, filter, search, isDiscover]);

  const filteredPreview = useMemo(() => {
    const q = search.trim().toLowerCase();
    if (!q) return previewMothers;
    return previewMothers.filter(
      (m) =>
        m.email.toLowerCase().includes(q) ||
        (m.workspaces ?? []).some((w) => w.name.toLowerCase().includes(q)),
    );
  }, [previewMothers, search]);

  const totalDisplayRows = detail ? filteredItems.length : filteredPreview.length;
  const totalPages = Math.max(1, Math.ceil(totalDisplayRows / pageSize));
  const safePage = Math.min(page, totalPages);
  const pagedItems = useMemo(() => {
    const start = (safePage - 1) * pageSize;
    return filteredItems.slice(start, start + pageSize);
  }, [filteredItems, safePage, pageSize]);
  const pagedPreview = useMemo(() => {
    const start = (safePage - 1) * pageSize;
    return filteredPreview.slice(start, start + pageSize);
  }, [filteredPreview, safePage, pageSize]);

  async function handleSaveDefaults() {
    setSavingDefault(true);
    try {
      await api.updateSettings({
        defaultSeatsPerWorkspace: targetSeats,
        motherConcurrency,
        childConcurrency,
        proxyMaxRetries: settings.proxyMaxRetries,
      });
      setBanner({ tone: 'teal', text: '已保存为全局默认参数，下次打开将自动沿用。' });
      onBatchMutated();
    } catch (err) {
      setBanner({ tone: 'red', text: err instanceof Error ? err.message : '保存默认参数失败' });
    } finally {
      setSavingDefault(false);
    }
  }

  async function handleStartBatch() {
    const targetIds = session?.motherIds.length
      ? session.motherIds
      : [...new Set(itemList.map((i) => i.motherId))];
    if (!targetIds.length) return;
    setBusy(true);
    setBanner(null);
    try {
      const created = await api.createBatch({
        kind,
        motherIds: targetIds,
        seatMode: isDiscover ? 'cap' : seatMode,
        targetSeats,
        motherConcurrency,
        childConcurrency,
      });
      setBatchId(created.summary.id);
      setDetail(created);
      setConfigOpen(false);
      setFilter('all');
      onBatchMutated();
    } catch (err) {
      setBanner({ tone: 'red', text: err instanceof Error ? err.message : '启动批量任务失败' });
    } finally {
      setBusy(false);
    }
  }

  async function handleStopBatch() {
    if (!batchId) return;
    setBusy(true);
    setBanner(null);
    try {
      const stopped = await api.stopBatch(batchId);
      setDetail(stopped);
      setBanner({ tone: 'orange', text: '已停止派发剩余排队项（正在执行中的任务会安全收尾）。' });
      onBatchMutated();
    } catch (err) {
      setBanner({ tone: 'red', text: err instanceof Error ? err.message : '停止批次失败' });
    } finally {
      setBusy(false);
    }
  }

  async function handleRetryFailed() {
    if (!batchId) return;
    setBusy(true);
    setBanner(null);
    try {
      const retried = await api.retryBatchFailed(batchId);
      setDetail(retried);
      setBanner({ tone: 'blue', text: '已将本批次所有失败 / 部分完成 / 已停止项重新入队执行。' });
      onBatchMutated();
    } catch (err) {
      setBanner({ tone: 'red', text: err instanceof Error ? err.message : '批量重试失败' });
    } finally {
      setBusy(false);
    }
  }

  async function handleRetrySingle(runId: string) {
    setRetryingRunId(runId);
    setBanner(null);
    try {
      await api.retryRun(runId);
      if (batchId) await loadBatch(batchId);
      onBatchMutated();
    } catch (err) {
      setBanner({ tone: 'red', text: err instanceof Error ? err.message : '单条重试失败' });
    } finally {
      setRetryingRunId(null);
    }
  }

  function toggleExpand(runId: string) {
    setExpandedRuns((prev) => {
      const next = new Set(prev);
      if (next.has(runId)) next.delete(runId);
      else next.add(runId);
      return next;
    });
  }

  async function handleCopyEmails(categoryKey?: string) {
    let emails: string[];
    if (!detail) {
      emails = filteredPreview.map((m) => m.email);
    } else if (!categoryKey || categoryKey === '__current__') {
      emails = filteredItems.map((i) => i.run.motherEmail);
    } else {
      emails = itemList
        .filter((i) => {
          const r = i.run;
          if (isDiscover) return classifyDiscoverRun(r) === categoryKey;
          if (categoryKey === 'failed') return r.status === 'failed' || r.status === 'paused';
          return r.status === categoryKey;
        })
        .map((i) => i.run.motherEmail);
    }
    const unique = [...new Set(emails)];
    if (!unique.length) return;
    const ok = await copyToClipboard(unique.join('\n'));
    if (ok) {
      const key = categoryKey ?? '__current__';
      setCopiedKey(key);
      setBanner({ tone: 'teal', text: `已复制 ${unique.length} 个母号邮箱到剪贴板。` });
      window.setTimeout(() => setCopiedKey(null), 1500);
    }
  }

  if (!session) return null;

  const kpiCards = isDiscover
    ? [
        { key: 'all', label: '已处理 / 总数', value: `${stats.done} / ${stats.total}`, tone: 'total' },
        { key: 'available', label: '有空位可用', value: String(stats.available), tone: 'success' },
        { key: 'full', label: '已满席', value: String(stats.full), tone: 'warn' },
        { key: 'unusable', label: '无空间 / 非Owner', value: String(stats.unusable), tone: 'muted' },
        { key: 'failed', label: '失败 / 异常', value: String(stats.failed), tone: 'danger' },
      ]
    : [
        { key: 'all', label: '已处理 / 总数', value: `${stats.done} / ${stats.total}`, tone: 'total' },
        { key: 'completed', label: '全部成 Owner', value: String(stats.completed), tone: 'success' },
        { key: 'partial', label: '部分完成', value: String(stats.partial), tone: 'warn' },
        { key: 'skipped', label: '已跳过(满席/无空间)', value: String(stats.skipped), tone: 'muted' },
        { key: 'failed', label: '失败 / 异常', value: String(stats.failed), tone: 'danger' },
        { key: 'active', label: '进行中 / 排队', value: String(stats.running + stats.queued), tone: 'primary' },
      ];

  return (
    <Modal
      opened
      onClose={onClose}
      size="min(1180px, calc(100vw - 32px))"
      centered
      padding={0}
      withCloseButton={false}
      closeOnClickOutside={false}
      radius={12}
      zIndex={260}
      styles={{
        content: {
          height: 'min(86vh, 820px)',
          display: 'flex',
          flexDirection: 'column',
          overflow: 'hidden',
        },
        body: {
          padding: 0,
          flex: 1,
          minHeight: 0,
          display: 'flex',
          flexDirection: 'column',
        },
      }}
    >
      {/* 顶栏（对标 TokenRefreshStudio / EmailRebindCheckStudio Header） */}
      <div className="tsw-studio-header">
        <div className="tsw-studio-title-group">
          <span className="tsw-studio-title-icon" data-kind={kind}>
            <Icon name={isDiscover ? 'compass' : 'play'} size={16} />
          </span>
          <span className="tsw-studio-title">
            {isDiscover ? '批量发现空间工作台' : '批量邀请并设所有者工作台'}
          </span>
          <span className="tsw-studio-mode-pill">
            {isDiscover ? '纯协议登录 · 空间与席位扫描' : '自动测席位 · 邀请 · 入群 · 设Owner'}
          </span>
          <span className="tsw-studio-count-pill">{stats.total} 个目标</span>
          {isRunning ? (
            <span className="tsw-studio-running-pill">
              <span className="tsw-live-dot" />
              进行中 {stats.running} · 排队 {stats.queued}
            </span>
          ) : null}
        </div>
        <Group gap={8}>
          <button
            type="button"
            className="tsw-studio-config-btn"
            onClick={() => setConfigOpen((v) => !v)}
          >
            <Icon name="settings" size={13} />
            <span>{configOpen ? '收起参数配置' : '展开参数配置'}</span>
          </button>
          <ActionIcon variant="subtle" color="gray" size={28} onClick={onClose} aria-label="关闭工作台">
            <Icon name="x" size={15} />
          </ActionIcon>
        </Group>
      </div>

      {/* 主体弹性锁高区 */}
      <div className="tsw-studio-body">
        {/* 可折叠参数配置卡 */}
        {configOpen ? (
          <div className="tsw-studio-config-card">
            <Group justify="space-between" align="flex-end" wrap="wrap" gap="sm">
              {!isDiscover && seatMode !== 'explicit' ? (
                <div>
                  <Text size="xs" fw={600} c="dimmed" mb={4}>
                    席位分配策略（自动检测各空间剩余空位）
                  </Text>
                  <SegmentedControl
                    size="xs"
                    disabled={isRunning || busy}
                    value={seatMode}
                    onChange={(v) => setSeatMode(v as SeatMode)}
                    data={[
                      { value: 'cap', label: '按上限邀请 (min(上限, 剩余空位))' },
                      { value: 'fill_all', label: '自动填满全部剩余空位' },
                    ]}
                  />
                </div>
              ) : !isDiscover && seatMode === 'explicit' ? (
                <Badge size="sm" variant="light" color="blue">
                  定向子号模式（严格邀请本次弹窗导入的子号 · 含取件 URL 优先邮箱验证码登录）
                </Badge>
              ) : null}

              {!isDiscover && seatMode === 'cap' ? (
                <NumberInput
                  label="每空间子号上限"
                  size="xs"
                  w={128}
                  min={1}
                  max={20}
                  disabled={isRunning || busy}
                  value={targetSeats}
                  onChange={(v) => setTargetSeats(Number(v) || 4)}
                />
              ) : null}

              <NumberInput
                label="母号并发数"
                size="xs"
                w={112}
                min={1}
                max={20}
                disabled={isRunning || busy}
                value={motherConcurrency}
                onChange={(v) => setMotherConcurrency(Number(v) || 3)}
              />

              {!isDiscover ? (
                <NumberInput
                  label="单空间子号并发"
                  size="xs"
                  w={124}
                  min={1}
                  max={10}
                  disabled={isRunning || busy}
                  value={childConcurrency}
                  onChange={(v) => setChildConcurrency(Number(v) || 4)}
                />
              ) : null}

              <Group gap={8} ml="auto">
                <Badge size="sm" variant="light" color={proxyMode === 'direct' ? 'gray' : 'blue'}>
                  子号代理：{proxyMode === 'direct' ? '本机直连' : `${proxyMode.toUpperCase()} 动态 IPv4`}
                </Badge>
                <Button
                  size="xs"
                  variant="default"
                  disabled={isRunning || busy}
                  loading={savingDefault}
                  leftSection={<Icon name="check" size={12} />}
                  onClick={() => void handleSaveDefaults()}
                >
                  保存为默认
                </Button>
              </Group>
            </Group>

            {/* 邀请模式启动前：空闲子号池核对条 */}
            {!isDiscover && !detail ? (
              <div
                className="tsw-seat-precheck"
                data-tone={
                  idleChildrenCount === 0
                    ? 'danger'
                    : !seatPrecheck.enoughForKnown
                      ? 'warn'
                      : 'ok'
                }
              >
                <Icon name={seatPrecheck.enoughForKnown && idleChildrenCount > 0 ? 'check' : 'alert'} size={14} />
                <span>
                  <b>空闲子号池核对：</b>
                  当前空闲子号 <b>{idleChildrenCount}</b> 个；已发现有空位母号 {seatPrecheck.availableMothers} 个预计需要{' '}
                  <b>{seatPrecheck.knownNeed}</b> 个子号
                  {seatPrecheck.undiscoveredCount > 0
                    ? `，另有 ${seatPrecheck.undiscoveredCount} 个未发现母号（启动后将自动先扫描空间并按实测空位邀请）`
                    : ''}
                  {seatPrecheck.fullOrUnusable > 0
                    ? `，${seatPrecheck.fullOrUnusable} 个已满席/不可用将自动核验跳过`
                    : ''}
                  。
                  {idleChildrenCount === 0
                    ? ' 请点击母号行的「邀请」按钮直接粘贴导入本次要邀请的子号。'
                    : !seatPrecheck.enoughForKnown
                      ? ' 空闲子号不足以覆盖全部已发现空位，将按队列顺序先分配可用子号。'
                      : ' 子号充足，可直接启动。'}
                </span>
              </div>
            ) : (
              <Text size="xs" c="dimmed" mt={6}>
                {isDiscover
                  ? '优先复用已缓存的有效网页会话；母号默认走本机直连 / v2rayN TUN 通道完成纯协议登录（含 2FA）并同步空间角色、成员与剩余席位。'
                  : '母号固定走稳定通道完成发邀与设所有者；每个子号按需分配独立动态 IPv4 Sticky 代理，优先通过邮箱验证码登录入群并自动授予所有者。'}
              </Text>
            )}
          </div>
        ) : null}

        {banner ? (
          <Alert
            color={banner.tone}
            variant="light"
            py={5}
            withCloseButton
            onClose={() => setBanner(null)}
            style={{ flexShrink: 0 }}
          >
            {banner.text}
          </Alert>
        ) : null}

        {/* 可点击 KPI 状态筛选卡（对标 token-kpi-grid） */}
        <div
          className="tsw-studio-kpi-grid"
          style={{ gridTemplateColumns: `repeat(${kpiCards.length}, minmax(0, 1fr))` }}
        >
          {kpiCards.map((card) => (
            <button
              key={card.key}
              type="button"
              className={`tsw-studio-kpi-card tone-${card.tone}`}
              data-active={filter === card.key || undefined}
              disabled={!detail && card.key !== 'all'}
              onClick={() => setFilter(card.key)}
            >
              <span className="kpi-label">{card.label}</span>
              <span className="kpi-num">{card.value}</span>
            </button>
          ))}
        </div>

        {/* 紧凑进度汇总条 */}
        {detail ? (
          <TaskRunSummaryBar
            label={isDiscover ? '空间发现进度' : '批量邀请设所有者进度'}
            total={stats.total}
            done={stats.done}
            runningCount={stats.running}
            queuedCount={stats.queued}
            isRunning={isRunning}
            startedAt={detail.summary.createdAt}
            finishedAt={detail.summary.finishedAt ?? null}
            tone={!isRunning && stats.failed > 0 ? 'danger' : !isRunning && stats.done === stats.total ? 'success' : 'primary'}
          />
        ) : null}

        {/* 筛选搜索与快捷复制栏 */}
        <div className="tsw-studio-filter-row">
          <Group gap={8} wrap="wrap">
            <TextInput
              size="xs"
              w={230}
              placeholder="过滤母号邮箱或空间名..."
              leftSection={<Icon name="search" size={13} />}
              value={search}
              onChange={(e) => setSearch(e.currentTarget.value)}
            />
            {filter !== 'all' ? (
              <Button size="compact-xs" variant="subtle" onClick={() => setFilter('all')}>
                查看全部 ({stats.total})
              </Button>
            ) : null}
          </Group>

          <Group gap={6}>
            <Button
              size="compact-xs"
              variant="default"
              disabled={totalDisplayRows === 0}
              leftSection={<Icon name={copiedKey === '__current__' ? 'check' : 'copy'} size={12} />}
              onClick={() => void handleCopyEmails('__current__')}
            >
              复制当前筛选邮箱 ({totalDisplayRows})
            </Button>
            {detail ? (
              <Menu shadow="md" width={200} position="bottom-end">
                <Menu.Target>
                  <Button size="compact-xs" variant="default" rightSection={<Icon name="chevron-down" size={12} />}>
                    按分类复制
                  </Button>
                </Menu.Target>
                <Menu.Dropdown>
                  <Menu.Label>按本批结果分类复制</Menu.Label>
                  {kpiCards.slice(1).map((c) => (
                    <Menu.Item
                      key={c.key}
                      disabled={Number(c.value) === 0}
                      onClick={() => void handleCopyEmails(c.key)}
                    >
                      <Group justify="space-between">
                        <span>{c.label}</span>
                        <Text size="xs" ff="monospace" c="dimmed">
                          {c.value}
                        </Text>
                      </Group>
                    </Menu.Item>
                  ))}
                </Menu.Dropdown>
              </Menu>
            ) : null}
          </Group>
        </div>

        {/* 内置可滚动结果表格（表头吸顶，分页固定在下方） */}
        <div className="tsw-studio-table-wrap">
          <div className="tsw-table-scroll">
            <Table highlightOnHover verticalSpacing={7} horizontalSpacing={10} miw={900}>
              <Table.Thead>
                <Table.Tr>
                  {!isDiscover && detail ? <Table.Th w={34} /> : null}
                  <Table.Th w={230}>母号邮箱</Table.Th>
                  <Table.Th w={180}>{isDiscover ? '发现空间与角色' : '目标空间与席位'}</Table.Th>
                  <Table.Th w={128}>{isDiscover ? '席位 / 剩余空位' : '子号 Owner 进度'}</Table.Th>
                  <Table.Th>当前状态与实际步骤</Table.Th>
                  <Table.Th w={76} ta="right">
                    耗时
                  </Table.Th>
                  <Table.Th w={136} ta="right">
                    操作
                  </Table.Th>
                </Table.Tr>
              </Table.Thead>
              <Table.Tbody>
                {!detail
                  ? pagedPreview.map((m) => {
                      const meta = computeMotherMeta(m);
                      return (
                        <Table.Tr key={m.id}>
                          <Table.Td>
                            <Group gap={6} wrap="nowrap">
                              <span className="tsw-mono-ellipsis" style={{ fontSize: 12.5, fontWeight: 600 }}>
                                {m.email}
                              </span>
                              <Badge size="xs" variant="light" color={m.hasTotp ? 'teal' : 'gray'}>
                                {m.hasTotp ? '2FA' : '无'}
                              </Badge>
                            </Group>
                          </Table.Td>
                          <Table.Td>
                            {m.workspaces.length ? (
                              <div className="tsw-ws-mini-list">
                                {m.workspaces.map((w) => (
                                  <span key={w.runId} className="tsw-ws-mini-name">
                                    {w.name} ({w.role === 'owner' ? 'Owner' : w.role})
                                  </span>
                                ))}
                              </div>
                            ) : (
                              <Text size="xs" c="dimmed">
                                尚未发现（启动后自动扫描）
                              </Text>
                            )}
                          </Table.Td>
                          <Table.Td>
                            {meta.ownerWorkspaces.length ? (
                              <Badge
                                size="xs"
                                variant="light"
                                color={meta.hasAvailableSeat ? 'blue' : 'gray'}
                                style={{ fontFamily: 'var(--mantine-font-family-monospace)' }}
                              >
                                {meta.hasAvailableSeat ? `余 ${meta.totalRemainingSeats} 席` : '已满席'}
                              </Badge>
                            ) : (
                              <Text size="xs" c="dimmed">
                                待检测
                              </Text>
                            )}
                          </Table.Td>
                          <Table.Td>
                            <Text size="xs" c="dimmed">
                              待启动 · 点击右下角按钮立即开始执行
                            </Text>
                          </Table.Td>
                          <Table.Td ta="right">
                            <Text size="xs" c="dimmed">
                              —
                            </Text>
                          </Table.Td>
                          <Table.Td ta="right">
                            <Button
                              size="compact-xs"
                              variant="subtle"
                              onClick={() =>
                                onOpenLogs({ title: `母号 ${m.email}`, motherId: m.id })
                              }
                            >
                              历史日志
                            </Button>
                          </Table.Td>
                        </Table.Tr>
                      );
                    })
                  : pagedItems.map((item) => {
                      const r = item.run;
                      const rem = workspaceRemainingSeats(r);
                      const isExpanded = expandedRuns.has(r.id);
                      const canRetry = ['failed', 'partial', 'paused'].includes(r.status);
                      return (
                        <Fragment key={item.itemId}>
                          <Table.Tr data-expanded={isExpanded || undefined}>
                            {!isDiscover ? (
                              <Table.Td>
                                <ActionIcon
                                  size="xs"
                                  variant="subtle"
                                  color="gray"
                                  onClick={() => toggleExpand(r.id)}
                                  aria-label="展开或收起子号明细"
                                >
                                  <Icon
                                    name={isExpanded ? 'chevron-down' : 'chevron-right'}
                                    size={13}
                                  />
                                </ActionIcon>
                              </Table.Td>
                            ) : null}

                            <Table.Td>
                              <button
                                type="button"
                                className="tsw-email-copy-btn"
                                title={`点击复制 ${r.motherEmail}`}
                                onClick={() => {
                                  void copyToClipboard(r.motherEmail).then((ok) => {
                                    if (ok) {
                                      setCopiedKey(item.itemId);
                                      window.setTimeout(() => setCopiedKey(null), 1200);
                                    }
                                  });
                                }}
                              >
                                <span className="tsw-mono-ellipsis">{r.motherEmail}</span>
                                <Icon name={copiedKey === item.itemId ? 'check' : 'copy'} size={12} />
                              </button>
                            </Table.Td>

                            <Table.Td>
                              {r.workspaceName ? (
                                <div className="tsw-ws-mini-list">
                                  <span className="tsw-ws-mini-name">{r.workspaceName}</span>
                                  <Group gap={4}>
                                    <Badge
                                      size="xs"
                                      variant="light"
                                      color={r.motherRole === 'owner' ? 'teal' : 'gray'}
                                    >
                                      {r.motherRole === 'owner' ? 'Owner' : r.motherRole || '未知'}
                                    </Badge>
                                    {!isDiscover && r.seatLimit != null && r.seatUsed != null ? (
                                      <Text size="xs" ff="monospace" c="dimmed">
                                        {r.seatUsed}/{r.seatLimit}
                                        {rem != null ? ` · 余${rem}` : ''}
                                      </Text>
                                    ) : null}
                                  </Group>
                                </div>
                              ) : (
                                <Text size="xs" c="dimmed">
                                  {r.status === 'running' || r.status === 'queued'
                                    ? '待扫描空间...'
                                    : '未发现 Team 空间'}
                                </Text>
                              )}
                            </Table.Td>

                            <Table.Td>
                              {isDiscover ? (
                                r.seatLimit != null && r.seatUsed != null ? (
                                  <Group gap={4} wrap="wrap">
                                    <Text size="xs" ff="monospace" fw={600}>
                                      {r.seatUsed}/{r.seatLimit}
                                    </Text>
                                    <Badge
                                      size="xs"
                                      variant="light"
                                      color={rem && rem > 0 ? 'blue' : 'gray'}
                                    >
                                      {rem && rem > 0 ? `可用 ${rem}` : '已满'}
                                    </Badge>
                                    {(r.snapshot?.pendingInvitesDefault ?? 0) > 0 ? (
                                      <Badge size="xs" variant="light" color="orange">
                                        暂缓 {r.snapshot?.pendingInvitesDefault}
                                      </Badge>
                                    ) : null}
                                  </Group>
                                ) : (
                                  <Text size="xs" c="dimmed">
                                    —
                                  </Text>
                                )
                              ) : (
                                <button
                                  type="button"
                                  className="tsw-child-summary-btn"
                                  onClick={() => toggleExpand(r.id)}
                                  title="点击展开查看全部子号进度与单号操作"
                                >
                                  <Badge
                                    size="xs"
                                    variant="light"
                                    color={
                                      r.failedCount > 0
                                        ? 'red'
                                        : r.ownerCount > 0 && r.ownerCount === r.children.length
                                          ? 'teal'
                                          : 'blue'
                                    }
                                  >
                                    {r.ownerCount}/{r.children.length || r.targetCount} Owner
                                  </Badge>
                                  {r.failedCount > 0 ? (
                                    <Text size="xs" c="red" fw={600}>
                                      {r.failedCount}失败
                                    </Text>
                                  ) : null}
                                </button>
                              )}
                            </Table.Td>

                            <Table.Td>
                              <ProgressTrailCell run={r} trail={item.trail} />
                            </Table.Td>

                            <Table.Td ta="right">
                              <Text size="xs" ff="monospace" c="dimmed">
                                {formatRunDuration(r.startedAt, r.finishedAt, nowMs)}
                              </Text>
                            </Table.Td>

                            <Table.Td>
                              <Group gap={4} justify="flex-end" wrap="nowrap">
                                {!isDiscover ? (
                                  <Button
                                    size="compact-xs"
                                    variant={isExpanded ? 'filled' : 'subtle'}
                                    color="blue"
                                    onClick={() => toggleExpand(r.id)}
                                  >
                                    明细
                                  </Button>
                                ) : null}
                                <Button
                                  size="compact-xs"
                                  variant="subtle"
                                  color="gray"
                                  onClick={() =>
                                    onOpenLogs({
                                      title: `${r.motherEmail}${r.workspaceName ? ` · ${r.workspaceName}` : ''}`,
                                      runId: r.id,
                                    })
                                  }
                                >
                                  日志
                                </Button>
                                {canRetry ? (
                                  <Tooltip label="仅重试当前这一条，沿用当前参数">
                                    <Button
                                      size="compact-xs"
                                      variant="light"
                                      color="orange"
                                      loading={retryingRunId === r.id}
                                      onClick={() => void handleRetrySingle(r.id)}
                                    >
                                      重试
                                    </Button>
                                  </Tooltip>
                                ) : null}
                              </Group>
                            </Table.Td>
                          </Table.Tr>

                          {!isDiscover && isExpanded ? (
                            <Table.Tr className="tsw-expanded-detail-row">
                              <Table.Td colSpan={7} p={0}>
                                <ChildSeatsPanel
                                  run={r}
                                  onMutated={() => {
                                    if (batchId) void loadBatch(batchId);
                                    onBatchMutated();
                                  }}
                                  onOpenLogs={onOpenLogs}
                                  onEditMaterial={onEditMaterial}
                                />
                              </Table.Td>
                            </Table.Tr>
                          ) : null}
                        </Fragment>
                      );
                    })}

                {totalDisplayRows === 0 ? (
                  <Table.Tr>
                    <Table.Td colSpan={!isDiscover && detail ? 7 : 6}>
                      <Text ta="center" py="lg" size="xs" c="dimmed">
                        当前筛选条件下没有匹配记录，可切换上方 KPI 状态卡或清空邮箱搜索。
                      </Text>
                    </Table.Td>
                  </Table.Tr>
                ) : null}
              </Table.Tbody>
            </Table>
          </div>

          {/* 弹窗内置紧凑分页条 */}
          <div className="tsw-studio-pagination">
            <Text size="xs" c="dimmed">
              显示第 {totalDisplayRows ? (safePage - 1) * pageSize + 1 : 0} -{' '}
              {Math.min(safePage * pageSize, totalDisplayRows)} 条 · 当前筛选 <b>{totalDisplayRows}</b> / 共{' '}
              {stats.total} 条
            </Text>
            <Group gap={6}>
              <select
                className="tsw-page-size-select"
                value={pageSize}
                onChange={(e) => setPageSize(Number(e.currentTarget.value))}
                aria-label="弹窗每页条数"
              >
                {STUDIO_PAGE_SIZES.map((s) => (
                  <option key={s} value={s}>
                    {s} 条/页
                  </option>
                ))}
              </select>
              <button
                type="button"
                className="tsw-page-btn"
                disabled={safePage <= 1}
                onClick={() => setPage(safePage - 1)}
              >
                ‹
              </button>
              <Text size="xs" ff="monospace">
                {safePage} / {totalPages}
              </Text>
              <button
                type="button"
                className="tsw-page-btn"
                disabled={safePage >= totalPages}
                onClick={() => setPage(safePage + 1)}
              >
                ›
              </button>
            </Group>
          </div>
        </div>
      </div>

      {/* 底栏（对标 TokenRefreshStudio Footer） */}
      <div className="tsw-studio-footer">
        <Text size="xs" c="dimmed">
          母号并发 {motherConcurrency}
          {!isDiscover ? ` · 子号并发 ${childConcurrency}` : ''} ·{' '}
          {isRunning ? '关闭窗口后任务继续在后台运行，可从「任务中心」随时重开' : '执行结果已自动持久化至母号表与运行记录'}
        </Text>
        <Group gap={8}>
          {/* 发现空间完成后：一键打开现场导入子号邀请弹窗 */}
          {isDiscover && !isRunning && stats.availableMotherIds.length > 0 ? (
            <Button
              size="xs"
              variant="light"
              color="cyan"
              leftSection={<Icon name="arrow-up-right" size={13} />}
              onClick={() => onHandoffToInvite(stats.availableMotherIds)}
            >
              导入子号去邀请 ({stats.availableMotherIds.length})
            </Button>
          ) : null}

          {detail && !isRunning && stats.retryableCount > 0 ? (
            <Button
              size="xs"
              variant="light"
              color="orange"
              loading={busy}
              leftSection={<Icon name="refresh" size={13} />}
              onClick={() => void handleRetryFailed()}
            >
              重试全部失败 ({stats.retryableCount})
            </Button>
          ) : null}

          <Button size="xs" variant="default" onClick={onClose}>
            {isRunning ? '后台运行' : '关闭'}
          </Button>

          {isRunning ? (
            <Button
              size="xs"
              color="red"
              loading={busy}
              leftSection={<Icon name="stop" size={12} />}
              onClick={() => void handleStopBatch()}
            >
              停止派发
            </Button>
          ) : detail && seatMode === 'explicit' ? null : (
            <Button
              size="xs"
              loading={busy}
              disabled={stats.total === 0}
              leftSection={<Icon name={isDiscover ? 'compass' : 'play'} size={13} />}
              onClick={() => void handleStartBatch()}
            >
              {detail
                ? isDiscover
                  ? '全部重新发现'
                  : '全部重新执行'
                : isDiscover
                  ? `开始发现空间 (${stats.total})`
                  : `开始邀请并设 Owner (${stats.total})`}
            </Button>
          )}
        </Group>
      </div>
    </Modal>
  );
}
