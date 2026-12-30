import {
  ActionIcon,
  Alert,
  Box,
  Button,
  Group,
  MantineProvider,
  Paper,
  PasswordInput,
  Stack,
  Text,
  Title,
  Tooltip,
  useComputedColorScheme,
  useMantineColorScheme,
} from '@mantine/core';
import { lazy, Suspense, useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
  ApiError,
  api,
  setSavedRemotePassword,
  subscribeEvents,
} from './api';
import type { BatchStudioSession } from './components/BatchStudioModal';
import type { EditMaterialTarget } from './components/EditMaterialModal';
import { Icon, type IconName } from './components/Icons';
import type { InviteModalTarget } from './components/InviteChildrenModal';
import type { LogTarget } from './components/LogDrawer';
import { ToastHost, pushToast } from './components/ToastHost';
import { OverviewPage } from './pages/OverviewPage';
import BrandIdentity from './shared/BrandIdentity';
import { computeMotherMeta } from './shared/format';
import { appTheme } from './shared/theme';
import type {
  AppSettings,
  BatchKind,
  BatchTaskSummaryView,
  DashboardResponse,
  ExecutionLogView,
  ImportAccountsResult,
  MotherAccountView,
} from './types';

// 路由级与大型弹窗按需懒加载拆包，缩减冷启动首屏 JS 体积
const MothersPage = lazy(() =>
  import('./pages/MothersPage').then((m) => ({ default: m.MothersPage })),
);
const ChildrenPage = lazy(() =>
  import('./pages/ChildrenPage').then((m) => ({ default: m.ChildrenPage })),
);
const RunsHistoryPage = lazy(() =>
  import('./pages/RunsHistoryPage').then((m) => ({ default: m.RunsHistoryPage })),
);
const ProxySettingsPage = lazy(() =>
  import('./pages/ProxySettingsPage').then((m) => ({ default: m.ProxySettingsPage })),
);
const BatchStudioModal = lazy(() =>
  import('./components/BatchStudioModal').then((m) => ({ default: m.BatchStudioModal })),
);
const InviteChildrenModal = lazy(() =>
  import('./components/InviteChildrenModal').then((m) => ({ default: m.InviteChildrenModal })),
);
const MotherDetailModal = lazy(() =>
  import('./components/MotherDetailModal').then((m) => ({ default: m.MotherDetailModal })),
);
const TaskCenterDrawer = lazy(() =>
  import('./components/TaskCenterDrawer').then((m) => ({ default: m.TaskCenterDrawer })),
);
const TerminalLogModal = lazy(() =>
  import('./components/TerminalLogModal').then((m) => ({ default: m.TerminalLogModal })),
);
const ImportModal = lazy(() =>
  import('./components/ImportModal').then((m) => ({ default: m.ImportModal })),
);
const EditMaterialModal = lazy(() =>
  import('./components/EditMaterialModal').then((m) => ({ default: m.EditMaterialModal })),
);

type PageId = 'overview' | 'mothers' | 'children' | 'history' | 'proxy';

interface NavItem {
  id: PageId;
  label: string;
  groupLabel: string;
  icon: IconName;
}

// 极简 5 项主导航（默认落点为「实时总览」监控首页）
const NAV_ITEMS: NavItem[] = [
  { id: 'overview', label: '实时总览', groupLabel: '工作台', icon: 'activity' },
  { id: 'mothers', label: '母号管理', groupLabel: '账号资产', icon: 'mothers' },
  { id: 'children', label: '子号授权', groupLabel: '账号资产', icon: 'children' },
  { id: 'history', label: '运行记录', groupLabel: '任务审计', icon: 'history' },
  { id: 'proxy', label: '代理与设置', groupLabel: '系统配置', icon: 'proxy' },
];

const DEFAULT_SETTINGS: AppSettings = {
  defaultSeatsPerWorkspace: 4,
  motherConcurrency: 3,
  childConcurrency: 4,
  proxyMaxRetries: 3,
  remoteAuthEnabled: false,
  remotePasswordSet: false,
  autoSub2AfterOwner: false,
  autoRefreshSub2Enabled: false,
  logRetentionDays: 30,
  autoBackupEnabled: true,
  sub2ExportNamePrefix: 'oauth---',
  sub2ExportConcurrency: 10,
  sub2ExportPriority: 1,
  sub2ExportRateMultiplier: 1,
  sub2ExportPrivacyMode: 'training_off',
  sub2ExportProxyUrl: '',
  sub2ExportGroupIds: '',
  sub2ApiBaseUrl: '',
  sub2ApiTokenSet: false,
};

function readPageFromHash(): PageId {
  const id = window.location.hash.replace(/^#\/?/, '');
  return NAV_ITEMS.find((item) => item.id === id)?.id ?? 'overview';
}

function ThemeToggle() {
  const { setColorScheme } = useMantineColorScheme();
  const scheme = useComputedColorScheme('light', { getInitialValueInEffect: true });
  return (
    <ActionIcon
      variant="subtle"
      color="gray"
      size={28}
      title={scheme === 'dark' ? '切换浅色模式' : '切换深色模式'}
      onClick={() => setColorScheme(scheme === 'dark' ? 'light' : 'dark')}
      aria-label="切换明暗主题"
    >
      <Icon name={scheme === 'dark' ? 'sun' : 'moon'} size={15} />
    </ActionIcon>
  );
}

function RemotePasswordGate({ onUnlocked }: { onUnlocked: () => void }) {
  const [pw, setPw] = useState('');
  const [err, setErr] = useState('');
  const [loading, setLoading] = useState(false);

  async function unlock() {
    if (!pw.trim()) return;
    setLoading(true);
    setErr('');
    setSavedRemotePassword(pw);
    try {
      await api.dashboard();
      onUnlocked();
    } catch (e) {
      setSavedRemotePassword('');
      setErr(e instanceof Error ? e.message : '访问密码不正确');
    } finally {
      setLoading(false);
    }
  }

  return (
    <Box className="tsw-gate">
      <Paper withBorder p="xl" radius={12} w={368}>
        <Stack gap="md">
          <BrandIdentity />
          <div>
            <Title order={3}>输入远程访问密码</Title>
            <Text size="xs" c="dimmed" mt={4}>
              当前工作台已启用远程访问密码保护
            </Text>
          </div>
          {err ? (
            <Alert color="red" variant="light">
              {err}
            </Alert>
          ) : null}
          <PasswordInput
            label="访问密码"
            placeholder="请输入密码"
            value={pw}
            onChange={(e) => setPw(e.currentTarget.value)}
            onKeyDown={(e) => {
              if (e.key === 'Enter') void unlock();
            }}
          />
          <Button size="sm" loading={loading} fullWidth onClick={() => void unlock()}>
            解锁进入工作台
          </Button>
        </Stack>
      </Paper>
    </Box>
  );
}

function WorkbenchShell() {
  const [page, setPage] = useState<PageId>(readPageFromHash);
  const [collapsed, setCollapsed] = useState(false);
  const [locked, setLocked] = useState(false);

  const [dashboard, setDashboard] = useState<DashboardResponse | null>(null);
  const [mothers, setMothers] = useState<MotherAccountView[]>([]);
  const [batches, setBatches] = useState<BatchTaskSummaryView[]>([]);
  const [loadingCore, setLoadingCore] = useState(false);

  const [dataRevision, setDataRevision] = useState(0);
  const [proxyRevision, setProxyRevision] = useState(0);
  const [liveLogs, setLiveLogs] = useState<ExecutionLogView[]>([]);

  // 全局弹窗与抽屉状态
  const [studioSession, setStudioSession] = useState<BatchStudioSession | null>(null);
  const [inviteTarget, setInviteTarget] = useState<InviteModalTarget | null>(null);
  const [taskCenterOpen, setTaskCenterOpen] = useState(false);
  const [detailMotherId, setDetailMotherId] = useState<string | null>(null);
  const [logTarget, setLogTarget] = useState<LogTarget | null>(null);
  const [importKind, setImportKind] = useState<'mother' | 'child' | null>(null);
  const [editTarget, setEditTarget] = useState<EditMaterialTarget | null>(null);
  const [mothersPresetJump, setMothersPresetJump] = useState<{ tab: string; seq: number } | null>(
    null,
  );
  const [childrenTabJump, setChildrenTabJump] = useState<{ tab: string; seq: number } | null>(
    null,
  );

  const refreshTimer = useRef<number | null>(null);

  const loadCoreData = useCallback(async () => {
    setLoadingCore(true);
    try {
      const [dash, motherList, batchList] = await Promise.all([
        api.dashboard(),
        api.listMothers({}),
        api.listBatches(80),
      ]);
      setDashboard(dash);
      setMothers(motherList);
      setBatches(batchList);
      setLocked(false);
    } catch (err) {
      if (err instanceof ApiError && err.status === 401) {
        setSavedRemotePassword('');
        setLocked(true);
      }
    } finally {
      setLoadingCore(false);
    }
  }, []);

  const scheduleRefresh = useCallback(() => {
    if (refreshTimer.current !== null) return;
    refreshTimer.current = window.setTimeout(() => {
      refreshTimer.current = null;
      void loadCoreData();
      setDataRevision((v) => v + 1);
    }, 180);
  }, [loadCoreData]);

  useEffect(() => {
    void loadCoreData();
  }, [loadCoreData]);

  useEffect(() => {
    const onHash = () => setPage(readPageFromHash());
    window.addEventListener('hashchange', onHash);
    return () => window.removeEventListener('hashchange', onHash);
  }, []);

  // SSE 实时监听后端步骤推进、日志追加与代理变动
  useEffect(() => {
    if (locked) return;
    const unsubscribe = subscribeEvents((event) => {
      if (event.type === 'log_appended') {
        setLiveLogs((prev) => [event.payload, ...prev].slice(0, 500));
        setDataRevision((v) => v + 1);
      } else if (event.type === 'proxy_changed') {
        setProxyRevision((v) => v + 1);
        scheduleRefresh();
      } else {
        scheduleRefresh();
      }
    });
    return () => {
      unsubscribe();
      if (refreshTimer.current !== null) {
        window.clearTimeout(refreshTimer.current);
        refreshTimer.current = null;
      }
    };
  }, [locked, scheduleRefresh]);

  function navigate(next: PageId) {
    setPage(next);
    window.location.hash = next;
  }

  function jumpToMothers(preset?: string) {
    if (preset) {
      setMothersPresetJump((prev) => ({ tab: preset, seq: (prev?.seq ?? 0) + 1 }));
    }
    navigate('mothers');
  }

  function jumpToChildren(tab?: string) {
    if (tab) {
      setChildrenTabJump((prev) => ({ tab, seq: (prev?.seq ?? 0) + 1 }));
    }
    navigate('children');
  }

  function openNewStudio(kind: BatchKind, motherIds: string[]) {
    setStudioSession({ kind, motherIds, batchId: null });
  }

  function openExistingBatch(batch: BatchTaskSummaryView) {
    setStudioSession({ kind: batch.kind, motherIds: [], batchId: batch.id });
  }

  function handleImportedAccounts(
    kind: 'mother' | 'child',
    res: ImportAccountsResult,
    openDiscoverAfter?: boolean,
  ) {
    const label = kind === 'mother' ? '母号' : '子号';
    const updatedPart = res.updated ? ` · 覆盖更新 ${res.updated}` : '';
    pushToast(
      'ok',
      `已导入 ${res.imported} 个${label}${updatedPart}（重复 ${res.duplicate} · 无效 ${res.invalid}${res.withPickupUrl ? ` · 含取件 URL ${res.withPickupUrl}` : ''}${res.withoutTotp ? ` · 无 2FA ${res.withoutTotp}` : ''}）`,
    );
    void loadCoreData();
    setDataRevision((v) => v + 1);
    if (kind === 'mother' && openDiscoverAfter && res.importedIds.length > 0) {
      openNewStudio('discover', res.importedIds);
    }
  }

  const detailMother = useMemo(
    () => (detailMotherId ? mothers.find((m) => m.id === detailMotherId) ?? null : null),
    [detailMotherId, mothers],
  );

  // 左侧栏「活跃空间速览」排序：运行中 → 有可用席位 → 有暂缓席位 → 已发现 → 其余，最多展示 8 个
  const quickSpaces = useMemo(() => {
    const score = (m: MotherAccountView, meta: ReturnType<typeof computeMotherMeta>) => {
      if (m.status === 'running') return 500;
      if (meta.totalRemainingSeats > 0) return 400 + meta.totalRemainingSeats;
      if (meta.totalPendingSeats > 0) return 300 + meta.totalPendingSeats;
      if (m.workspaces.length > 0) return 200;
      if (m.status === 'failed') return 100;
      return 0;
    };

    return mothers
      .map((m) => {
        const meta = computeMotherMeta(m);
        const ws = m.workspaces[0] ?? null;
        const occupied = ws?.memberCount ?? ws?.seatUsed ?? meta.totalSeatUsed;
        const limit = ws?.seatLimit ?? meta.totalSeatLimit;
        let tone: 'ok' | 'warn' | 'err' | 'muted' | 'live' = 'muted';
        if (m.status === 'running') tone = 'live';
        else if (m.status === 'failed') tone = 'err';
        else if (meta.totalRemainingSeats > 0) tone = 'ok';
        else if (meta.totalPendingSeats > 0) tone = 'warn';
        else if (ws) tone = 'muted';

        const displayName = m.remark.trim() || m.email.split('@')[0] || m.email;
        const metric = limit > 0 ? `${occupied}/${limit}` : m.status === 'running' ? '运行' : '待发现';
        return { mother: m, displayName, metric, tone, weight: score(m, meta) };
      })
      .sort((a, b) => b.weight - a.weight)
      .slice(0, 8);
  }, [mothers]);

  if (locked) {
    return <RemotePasswordGate onUnlocked={() => void loadCoreData()} />;
  }

  const activeNav = NAV_ITEMS.find((i) => i.id === page) ?? NAV_ITEMS[0]!;
  const stats = dashboard?.stats ?? null;
  const settings = dashboard?.settings ?? DEFAULT_SETTINGS;
  const runningBatchCount = batches.filter((b) => b.status === 'running').length;

  return (
    <div className="tsw-shell" data-collapsed={collapsed || undefined}>
      {/* 左侧微灰极简侧栏（复刻参考图：主导航 + 活跃空间速览 + 底部本机通道与收起） */}
      <aside className="tsw-sidebar">
        <div className="tsw-sidebar-header">
          <BrandIdentity compact={collapsed} />
        </div>

        <nav className="tsw-sidebar-nav" aria-label="主导航">
          <div className="tsw-nav-group">
            {NAV_ITEMS.map((item) => {
              const isActive = page === item.id;
              const badge =
                item.id === 'history' && runningBatchCount > 0 ? runningBatchCount : null;
              return (
                <Tooltip
                  key={item.id}
                  label={item.label}
                  position="right"
                  disabled={!collapsed}
                  withArrow
                >
                  <button
                    type="button"
                    className="tsw-nav-item"
                    data-active={isActive || undefined}
                    onClick={() => navigate(item.id)}
                  >
                    <Icon name={item.icon} size={15} />
                    {!collapsed ? <span>{item.label}</span> : null}
                    {!collapsed && badge !== null ? (
                      <span className="tsw-nav-badge">{badge}</span>
                    ) : null}
                  </button>
                </Tooltip>
              );
            })}
          </div>

          {/* 活跃空间速览（参考图「可选站点」同款微圆点 + 右对齐席位比） */}
          <div className="tsw-sidebar-quick-wrap">
            <div className="tsw-sidebar-section-head">
              <span>活跃空间</span>
              <span style={{ fontFamily: 'var(--tsw-font-mono)' }}>{mothers.length}</span>
            </div>

            {quickSpaces.length === 0 ? (
              <div style={{ padding: '4px 10px', fontSize: 11.5, color: 'var(--tsw-muted)' }}>
                暂无母号空间
              </div>
            ) : (
              quickSpaces.map((qs) => (
                <Tooltip
                  key={qs.mother.id}
                  label={`${qs.mother.remark ? `${qs.mother.remark} · ` : ''}${qs.mother.email}（点击查看成员）`}
                  position="right"
                  openDelay={320}
                  withArrow
                >
                  <button
                    type="button"
                    className="tsw-quick-space-item"
                    onClick={() => setDetailMotherId(qs.mother.id)}
                  >
                    <span className="tsw-quick-space-left">
                      <span className="tsw-micro-dot" data-tone={qs.tone} />
                      <span className="tsw-quick-space-name">{qs.displayName}</span>
                    </span>
                    <span className="tsw-quick-space-metric">{qs.metric}</span>
                  </button>
                </Tooltip>
              ))
            )}
          </div>
        </nav>

        <div className="tsw-sidebar-footer">
          <div className="tsw-sidebar-meta">
            <span style={{ display: 'inline-flex', alignItems: 'center', gap: 6 }}>
              <span className="tsw-micro-dot" data-tone="ok" />
              <span>本机工作台</span>
            </span>
            <span style={{ fontFamily: 'var(--tsw-font-mono)' }}>
              代理 {stats?.activeProxyCount ?? 0}
            </span>
          </div>
          <button
            type="button"
            className="tsw-collapse-btn"
            onClick={() => setCollapsed((v) => !v)}
            title={collapsed ? '展开侧栏' : '收起侧栏'}
          >
            <Icon name="sidebar" size={14} />
            {!collapsed ? <span>收起侧栏</span> : null}
          </button>
        </div>
      </aside>

      {/* 右侧纯白极简工作区 */}
      <div className="tsw-workspace">
        <header className="tsw-topbar">
          <div className="tsw-breadcrumb">
            <ActionIcon
              variant="subtle"
              color="gray"
              size={26}
              onClick={() => setCollapsed((v) => !v)}
              aria-label="切换左侧边栏"
            >
              <Icon name="sidebar" size={14} />
            </ActionIcon>
            <span className="tsw-breadcrumb-root">{activeNav.groupLabel}</span>
            <span className="tsw-breadcrumb-sep">/</span>
            <span className="tsw-breadcrumb-current">{activeNav.label}</span>
          </div>

          <Group gap={4} wrap="nowrap">
            <span className="tsw-topbar-status" title="服务端事件流保持实时连接">
              <span className="tsw-micro-dot" data-tone="live" />
              <span>SSE 实时</span>
            </span>

            <button
              type="button"
              className="tsw-topbar-ghost"
              onClick={() => setTaskCenterOpen(true)}
            >
              {runningBatchCount > 0 ? (
                <span className="tsw-live-dot" />
              ) : (
                <Icon name="layers" size={13} />
              )}
              <span>任务中心</span>
              {runningBatchCount > 0 ? (
                <span className="tsw-inline-running-badge">{runningBatchCount}</span>
              ) : null}
            </button>

            <ThemeToggle />
          </Group>
        </header>

        <main className="tsw-main">
          {page === 'overview' ? (
            <OverviewPage
              mothers={mothers}
              stats={stats}
              runningBatchCount={runningBatchCount}
              revision={dataRevision}
              onOpenImport={() => setImportKind('mother')}
              onOpenStudio={openNewStudio}
              onOpenInviteModal={(mother, runId) => setInviteTarget({ mother, runId })}
              onOpenDetail={(m) => setDetailMotherId(m.id)}
              onGoMothers={jumpToMothers}
              onGoChildren={jumpToChildren}
            />
          ) : null}

          <Suspense fallback={null}>
            {page === 'mothers' ? (
              <MothersPage
                mothers={mothers}
                loading={loadingCore}
                runningBatchCount={runningBatchCount}
                initialPreset={mothersPresetJump?.tab}
                initialPresetSeq={mothersPresetJump?.seq}
                onReload={() => void loadCoreData()}
                onOpenImport={() => setImportKind('mother')}
                onOpenStudio={openNewStudio}
                onOpenInviteModal={(mother, runId) => setInviteTarget({ mother, runId })}
                onOpenTaskCenter={() => setTaskCenterOpen(true)}
                onOpenDetail={(m) => setDetailMotherId(m.id)}
                onOpenLogs={setLogTarget}
                onEditMaterial={setEditTarget}
              />
            ) : null}

            {page === 'children' ? (
              <ChildrenPage
                revision={dataRevision}
                initialTab={childrenTabJump?.tab}
                initialTabSeq={childrenTabJump?.seq}
                onOpenImport={() => setImportKind('child')}
                onOpenLogs={setLogTarget}
                onEditMaterial={setEditTarget}
              />
            ) : null}

            {page === 'history' ? (
              <RunsHistoryPage
                batches={batches}
                loadingBatches={loadingCore}
                revision={dataRevision}
                onReloadBatches={() => void loadCoreData()}
                onOpenBatch={openExistingBatch}
              />
            ) : null}

            {page === 'proxy' ? (
              <ProxySettingsPage
                proxyRevision={proxyRevision}
                onChanged={() => {
                  void loadCoreData();
                  setDataRevision((v) => v + 1);
                }}
              />
            ) : null}
          </Suspense>
        </main>
      </div>

      <Suspense fallback={null}>
        {/* 宽屏实时执行 Studio 弹窗 */}
        {studioSession ? (
          <BatchStudioModal
            session={studioSession}
            mothers={mothers}
            settings={settings}
            idleChildrenCount={stats?.idleChildren ?? 0}
            proxyMode={stats?.proxyMode ?? 'direct'}
            revision={dataRevision}
            onClose={() => setStudioSession(null)}
            onBatchMutated={() => {
              void loadCoreData();
              setDataRevision((v) => v + 1);
            }}
            onHandoffToInvite={(motherIds) => {
              const first = mothers.find((m) => motherIds.includes(m.id));
              setStudioSession(null);
              if (first) {
                setInviteTarget({ mother: first });
              }
            }}
            onOpenLogs={setLogTarget}
            onEditMaterial={setEditTarget}
          />
        ) : null}

        {/* 定向邀请子号现场导入弹窗 */}
        {inviteTarget ? (
          <InviteChildrenModal
            target={inviteTarget}
            settings={settings}
            onClose={() => setInviteTarget(null)}
            onStarted={(batch, importedCount) => {
              pushToast(
                'ok',
                `已导入 ${importedCount} 个子号并启动「邀请 → 邮箱验证码入群 → 授予所有者」流水线`,
              );
              void loadCoreData();
              setDataRevision((v) => v + 1);
              setStudioSession({
                kind: 'invite_owner',
                motherIds: [],
                batchId: batch.summary.id,
              });
            }}
          />
        ) : null}

        {/* 后台任务中心抽屉 */}
        {taskCenterOpen ? (
          <TaskCenterDrawer
            opened={taskCenterOpen}
            batches={batches}
            loading={loadingCore}
            onClose={() => setTaskCenterOpen(false)}
            onRefresh={() => void loadCoreData()}
            onOpenBatch={openExistingBatch}
          />
        ) : null}

        {/* 母号空间状态、席位与成员管理弹窗 */}
        {detailMother ? (
          <MotherDetailModal
            mother={detailMother}
            runs={dashboard?.runs ?? []}
            onClose={() => setDetailMotherId(null)}
            onMutated={() => {
              void loadCoreData();
              setDataRevision((v) => v + 1);
            }}
            onLaunchDiscover={(id) => openNewStudio('discover', [id])}
            onLaunchInvite={(mother, runId) => setInviteTarget({ mother, runId })}
            onOpenLogs={setLogTarget}
            onEditMaterial={setEditTarget}
          />
        ) : null}

        {/* macOS 风格高对比暗色实时终端日志弹窗 */}
        {logTarget ? (
          <TerminalLogModal
            target={logTarget}
            liveLogs={liveLogs}
            onClose={() => setLogTarget(null)}
          />
        ) : null}

        {/* 导入母号 / 子号弹窗 */}
        {importKind !== null ? (
          <ImportModal
            kind={importKind}
            opened
            onClose={() => setImportKind(null)}
            onImported={(res, openDiscover) =>
              handleImportedAccounts(importKind, res, openDiscover)
            }
          />
        ) : null}

        {/* 凭据修正弹窗 */}
        {editTarget ? (
          <EditMaterialModal
            target={editTarget}
            onClose={() => setEditTarget(null)}
            onSaved={() => {
              void loadCoreData();
              setDataRevision((v) => v + 1);
            }}
          />
        ) : null}
      </Suspense>

      {/* 右上角非侵入式极简黑白浮层 Toast */}
      <ToastHost />
    </div>
  );
}

export default function App() {
  return (
    <MantineProvider theme={appTheme} defaultColorScheme="light">
      <WorkbenchShell />
    </MantineProvider>
  );
}
