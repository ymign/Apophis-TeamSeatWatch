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
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
  ApiError,
  api,
  setSavedRemotePassword,
  subscribeEvents,
} from './api';
import { BatchStudioModal, type BatchStudioSession } from './components/BatchStudioModal';
import { EditMaterialModal, type EditMaterialTarget } from './components/EditMaterialModal';
import { Icon, type IconName } from './components/Icons';
import { ImportModal } from './components/ImportModal';
import { InviteChildrenModal, type InviteModalTarget } from './components/InviteChildrenModal';
import type { LogTarget } from './components/LogDrawer';
import { MotherDetailModal } from './components/MotherDetailModal';
import { TaskCenterDrawer } from './components/TaskCenterDrawer';
import { TerminalLogModal } from './components/TerminalLogModal';
import { MothersPage } from './pages/MothersPage';
import { ProxySettingsPage } from './pages/ProxySettingsPage';
import { RunsHistoryPage } from './pages/RunsHistoryPage';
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

type PageId = 'mothers' | 'history' | 'proxy';

interface NavGroup {
  groupLabel: string;
  items: { id: PageId; label: string; icon: IconName }[];
}

// 精简 3 项分组菜单（已移除独立的子号管理页，所有子号在点击母号「邀请」弹窗现场导入并在空间成员明细中查看导出）
const NAV_GROUPS: NavGroup[] = [
  {
    groupLabel: '账号资产',
    items: [{ id: 'mothers', label: '母号管理', icon: 'mothers' }],
  },
  {
    groupLabel: '任务审计',
    items: [{ id: 'history', label: '运行记录', icon: 'history' }],
  },
  {
    groupLabel: '系统配置',
    items: [{ id: 'proxy', label: '代理与设置', icon: 'proxy' }],
  },
];

const ALL_NAV_ITEMS = NAV_GROUPS.flatMap((g) =>
  g.items.map((item) => ({ ...item, groupLabel: g.groupLabel })),
);

const DEFAULT_SETTINGS: AppSettings = {
  defaultSeatsPerWorkspace: 4,
  motherConcurrency: 3,
  childConcurrency: 4,
  proxyMaxRetries: 3,
  remoteAuthEnabled: false,
  remotePasswordSet: false,
};

function readPageFromHash(): PageId {
  const id = window.location.hash.replace(/^#\/?/, '');
  return ALL_NAV_ITEMS.find((item) => item.id === id)?.id ?? 'mothers';
}

function ThemeToggle() {
  const { toggleColorScheme } = useMantineColorScheme();
  const scheme = useComputedColorScheme('light');
  return (
    <Tooltip label={scheme === 'dark' ? '切换浅色模式' : '切换深色模式'} withArrow>
      <ActionIcon
        variant="subtle"
        color="gray"
        size={30}
        onClick={() => toggleColorScheme()}
        aria-label="切换明暗主题"
      >
        <Icon name={scheme === 'dark' ? 'sun' : 'moon'} size={15} />
      </ActionIcon>
    </Tooltip>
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

  // 各类全局弹窗与抽屉状态
  const [studioSession, setStudioSession] = useState<BatchStudioSession | null>(null);
  const [inviteTarget, setInviteTarget] = useState<InviteModalTarget | null>(null);
  const [taskCenterOpen, setTaskCenterOpen] = useState(false);
  const [detailMotherId, setDetailMotherId] = useState<string | null>(null);
  const [logTarget, setLogTarget] = useState<LogTarget | null>(null);
  const [importOpen, setImportOpen] = useState(false);
  const [editTarget, setEditTarget] = useState<EditMaterialTarget | null>(null);
  const [importToast, setImportToast] = useState<string | null>(null);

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
    setImportToast(null);
    window.location.hash = next;
  }

  function openNewStudio(kind: BatchKind, motherIds: string[]) {
    setStudioSession({ kind, motherIds, batchId: null });
  }

  function openExistingBatch(batch: BatchTaskSummaryView) {
    setStudioSession({ kind: batch.kind, motherIds: [], batchId: batch.id });
  }

  function handleImportedMothers(res: ImportAccountsResult, openDiscoverAfter?: boolean) {
    setImportToast(
      `已导入 ${res.imported} 个母号（重复 ${res.duplicate} · 无效 ${res.invalid}${res.withPickupUrl ? ` · 含取件 URL ${res.withPickupUrl}` : ''}${res.withoutTotp ? ` · 无 2FA ${res.withoutTotp}` : ''}）`,
    );
    void loadCoreData();
    setDataRevision((v) => v + 1);
    if (openDiscoverAfter && res.importedIds.length > 0) {
      openNewStudio('discover', res.importedIds);
    }
  }

  const detailMother = useMemo(
    () => (detailMotherId ? mothers.find((m) => m.id === detailMotherId) ?? null : null),
    [detailMotherId, mothers],
  );

  // 顶部全局席位汇总（可用席位 & 暂缓席位）
  const seatAggregate = useMemo(() => {
    let available = 0;
    let pending = 0;
    for (const m of mothers) {
      const meta = computeMotherMeta(m);
      available += meta.totalRemainingSeats;
      pending += meta.totalPendingSeats;
    }
    return { available, pending };
  }, [mothers]);

  if (locked) {
    return <RemotePasswordGate onUnlocked={() => void loadCoreData()} />;
  }

  const activeNav = ALL_NAV_ITEMS.find((i) => i.id === page) ?? ALL_NAV_ITEMS[0]!;
  const stats = dashboard?.stats;
  const settings = dashboard?.settings ?? DEFAULT_SETTINGS;
  const runningBatchCount = batches.filter((b) => b.status === 'running').length;

  return (
    <div className="tsw-shell" data-collapsed={collapsed || undefined}>
      {/* 左侧 3 项分组菜单栏（100vh 锁高 + 底部收起按钮） */}
      <aside className="tsw-sidebar">
        <div className="tsw-sidebar-header">
          <BrandIdentity compact={collapsed} />
        </div>

        <nav className="tsw-sidebar-nav" aria-label="主导航">
          {NAV_GROUPS.map((group) => (
            <div key={group.groupLabel} className="tsw-nav-group">
              <div className="tsw-nav-group-label">{group.groupLabel}</div>
              {group.items.map((item) => {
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
                      <Icon name={item.icon} size={16} />
                      {!collapsed ? <span>{item.label}</span> : null}
                      {!collapsed && badge !== null ? (
                        <span className="tsw-nav-badge">{badge}</span>
                      ) : null}
                    </button>
                  </Tooltip>
                );
              })}
            </div>
          ))}
        </nav>

        <div className="tsw-sidebar-footer">
          <button
            type="button"
            className="tsw-collapse-btn"
            onClick={() => setCollapsed((v) => !v)}
            title={collapsed ? '展开侧栏' : '收起侧栏'}
          >
            <Icon name="sidebar" size={15} />
            {!collapsed ? <span>收起侧栏</span> : null}
          </button>
        </div>
      </aside>

      {/* 右侧弹性锁高工作区 */}
      <div className="tsw-workspace">
        <header className="tsw-topbar">
          <div className="tsw-breadcrumb">
            <Icon name="sidebar" size={14} style={{ color: 'var(--tsw-muted)' }} />
            <span className="tsw-breadcrumb-root">{activeNav.groupLabel}</span>
            <span className="tsw-breadcrumb-sep">/</span>
            <span className="tsw-breadcrumb-current">{activeNav.label}</span>
          </div>

          <Group gap={8} wrap="nowrap">
            {stats ? (
              <>
                <span className="tsw-stat-pill" title="已导入母号总数">
                  母号 <strong>{stats.totalMothers}</strong>
                </span>
                <span className="tsw-stat-pill" title="已发现空间可用席位 / 暂缓席位">
                  可用席位{' '}
                  <strong style={{ color: 'var(--tsw-primary)' }}>{seatAggregate.available}</strong>
                  <span style={{ opacity: 0.35 }}>|</span>
                  暂缓{' '}
                  <strong
                    style={{
                      color: seatAggregate.pending > 0 ? 'var(--tsw-amber)' : 'var(--tsw-muted)',
                    }}
                  >
                    {seatAggregate.pending}
                  </strong>
                </span>
                <span className="tsw-stat-pill" title="我方已成功设为所有者的子号总数">
                  已设 Owner <strong style={{ color: 'var(--tsw-bamboo)' }}>{stats.ownerChildren}</strong>
                </span>
                <span className="tsw-stat-pill" title="当前活跃按需 Sticky 代理链路数">
                  活跃代理 <strong>{stats.activeProxyCount}</strong>
                </span>
              </>
            ) : null}

            <Button
              size="xs"
              variant={runningBatchCount > 0 ? 'light' : 'default'}
              color={runningBatchCount > 0 ? 'blue' : 'gray'}
              leftSection={
                runningBatchCount > 0 ? (
                  <span className="tsw-live-dot" />
                ) : (
                  <Icon name="layers" size={13} />
                )
              }
              onClick={() => setTaskCenterOpen(true)}
            >
              任务中心{runningBatchCount > 0 ? ` (${runningBatchCount})` : ''}
            </Button>

            <ThemeToggle />
          </Group>
        </header>

        <main className="tsw-main">
          {importToast ? (
            <Alert
              color="teal"
              variant="light"
              py={6}
              withCloseButton
              onClose={() => setImportToast(null)}
              style={{ flexShrink: 0 }}
            >
              {importToast}
            </Alert>
          ) : null}

          {page === 'mothers' ? (
            <MothersPage
              mothers={mothers}
              loading={loadingCore}
              runningBatchCount={runningBatchCount}
              onReload={() => void loadCoreData()}
              onOpenImport={() => setImportOpen(true)}
              onOpenStudio={openNewStudio}
              onOpenInviteModal={(mother, runId) => setInviteTarget({ mother, runId })}
              onOpenTaskCenter={() => setTaskCenterOpen(true)}
              onOpenDetail={(m) => setDetailMotherId(m.id)}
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
        </main>
      </div>

      {/* 宽屏实时执行 Studio 弹窗（批量发现空间 / 定向邀请设 Owner 实时监控） */}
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

      {/* 定向邀请子号现场导入弹窗 */}
      <InviteChildrenModal
        target={inviteTarget}
        settings={settings}
        onClose={() => setInviteTarget(null)}
        onStarted={(batch, importedCount) => {
          setImportToast(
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

      {/* 后台任务中心抽屉 */}
      <TaskCenterDrawer
        opened={taskCenterOpen}
        batches={batches}
        loading={loadingCore}
        onClose={() => setTaskCenterOpen(false)}
        onRefresh={() => void loadCoreData()}
        onOpenBatch={openExistingBatch}
      />

      {/* 母号空间状态、席位与成员管理弹窗 */}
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

      {/* macOS 风格实时终端日志弹窗 */}
      <TerminalLogModal
        target={logTarget}
        liveLogs={liveLogs}
        onClose={() => setLogTarget(null)}
      />

      {/* 导入母号弹窗 */}
      <ImportModal
        kind="mother"
        opened={importOpen}
        onClose={() => setImportOpen(false)}
        onImported={(res, openDiscover) => handleImportedMothers(res, openDiscover)}
      />

      {/* 凭据修正弹窗 */}
      <EditMaterialModal
        target={editTarget}
        onClose={() => setEditTarget(null)}
        onSaved={() => {
          void loadCoreData();
          setDataRevision((v) => v + 1);
        }}
      />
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
