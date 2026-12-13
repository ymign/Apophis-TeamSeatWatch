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
import { useCallback, useEffect, useRef, useState } from 'react';
import {
  ApiError,
  api,
  getSavedRemotePassword,
  setSavedRemotePassword,
  subscribeEvents,
} from './api';
import { EditMaterialModal, type EditMaterialTarget } from './components/EditMaterialModal';
import { Icon, type IconName } from './components/Icons';
import { ImportModal } from './components/ImportModal';
import { LogDrawer, type LogTarget } from './components/LogDrawer';
import { ChildrenPage } from './pages/ChildrenPage';
import { MothersPage } from './pages/MothersPage';
import { PipelineWorkbenchPage } from './pages/PipelineWorkbenchPage';
import { ProxySettingsPage } from './pages/ProxySettingsPage';
import BrandIdentity from './shared/BrandIdentity';
import { appTheme } from './shared/theme';
import type { DashboardResponse, ExecutionLogView, ImportAccountsResult } from './types';

type PageId = 'workbench' | 'mothers' | 'children' | 'proxy';

interface NavGroup {
  groupLabel: string;
  items: { id: PageId; label: string; icon: IconName }[];
}

// 参考主流工作台左侧分组结构，清爽直观
const NAV_GROUPS: NavGroup[] = [
  {
    groupLabel: '流水线',
    items: [{ id: 'workbench', label: '流水线工作台', icon: 'workflow' }],
  },
  {
    groupLabel: '账号池',
    items: [
      { id: 'mothers', label: '母号管理', icon: 'mothers' },
      { id: 'children', label: '子号管理', icon: 'children' },
    ],
  },
  {
    groupLabel: '配置',
    items: [{ id: 'proxy', label: '代理与设置', icon: 'proxy' }],
  },
];

const ALL_NAV_ITEMS = NAV_GROUPS.flatMap((g) =>
  g.items.map((item) => ({ ...item, groupLabel: g.groupLabel })),
);

function readPageFromHash(): PageId {
  const id = window.location.hash.replace(/^#\/?/, '');
  return ALL_NAV_ITEMS.find((item) => item.id === id)?.id ?? 'workbench';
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
  const [dashLoading, setDashLoading] = useState(false);
  const [runStatusFilter, setRunStatusFilter] = useState('');
  const [runSearch, setRunSearch] = useState('');

  const [dataRevision, setDataRevision] = useState(0);
  const [proxyRevision, setProxyRevision] = useState(0);
  const [liveLogs, setLiveLogs] = useState<ExecutionLogView[]>([]);
  const [logTarget, setLogTarget] = useState<LogTarget | null>(null);
  const [importKind, setImportKind] = useState<'mother' | 'child' | null>(null);
  const [editTarget, setEditTarget] = useState<EditMaterialTarget | null>(null);
  const [importToast, setImportToast] = useState<string | null>(null);

  const refreshTimer = useRef<number | null>(null);

  const loadDashboard = useCallback(async () => {
    setDashLoading(true);
    try {
      const data = await api.dashboard({
        status: runStatusFilter || undefined,
        search: runSearch.trim() || undefined,
      });
      setDashboard(data);
      setLocked(false);
    } catch (err) {
      if (err instanceof ApiError && err.status === 401) {
        setLocked(true);
      }
    } finally {
      setDashLoading(false);
    }
  }, [runStatusFilter, runSearch]);

  const scheduleRefresh = useCallback(() => {
    if (refreshTimer.current !== null) return;
    refreshTimer.current = window.setTimeout(() => {
      refreshTimer.current = null;
      void loadDashboard();
      setDataRevision((v) => v + 1);
    }, 180);
  }, [loadDashboard]);

  useEffect(() => {
    void loadDashboard();
  }, [loadDashboard]);

  useEffect(() => {
    const onHash = () => setPage(readPageFromHash());
    window.addEventListener('hashchange', onHash);
    return () => window.removeEventListener('hashchange', onHash);
  }, []);

  // SSE 实时监听后端流水线步骤变更、日志追加与代理链路变动
  useEffect(() => {
    if (locked) return;
    const unsubscribe = subscribeEvents((event) => {
      if (event.type === 'log_appended') {
        setLiveLogs((prev) => [event.payload, ...prev].slice(0, 400));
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

  function handleImported(kind: 'mother' | 'child', res: ImportAccountsResult) {
    const label = kind === 'mother' ? '母号' : '子号';
    setImportToast(
      `已导入 ${res.imported} 个${label}（重复 ${res.duplicate} · 无效 ${res.invalid}${res.withoutTotp ? ` · 无 2FA ${res.withoutTotp}` : ''}）`,
    );
    void loadDashboard();
    setDataRevision((v) => v + 1);
  }

  if (locked && !getSavedRemotePassword()) {
    return <RemotePasswordGate onUnlocked={() => void loadDashboard()} />;
  }

  const activeNav = ALL_NAV_ITEMS.find((i) => i.id === page) ?? ALL_NAV_ITEMS[0]!;
  const stats = dashboard?.stats;
  const runningCount = stats?.runningRuns ?? 0;

  return (
    <div className="tsw-shell" data-collapsed={collapsed || undefined}>
      {/* 左侧分组菜单栏（完全对标参考图结构，底部支持一键收起） */}
      <aside className="tsw-sidebar">
        <div className="tsw-sidebar-header">
          <BrandIdentity compact={collapsed} />
        </div>

        <nav className="tsw-sidebar-nav" aria-label="主导航">
          {NAV_GROUPS.map((group) => (
            <div key={group.groupLabel} className="tsw-nav-group">
              <div className="tsw-nav-group-label">{group.groupLabel}</div>
              {group.items.map((item) => {
                const active = page === item.id;
                const btn = (
                  <button
                    key={item.id}
                    type="button"
                    className="tsw-nav-item"
                    data-active={active || undefined}
                    aria-current={active ? 'page' : undefined}
                    onClick={() => navigate(item.id)}
                  >
                    <Icon name={item.icon} size={16} />
                    {!collapsed ? <span>{item.label}</span> : null}
                    {!collapsed && item.id === 'workbench' && runningCount > 0 ? (
                      <span className="tsw-nav-badge">{runningCount}</span>
                    ) : null}
                  </button>
                );
                return collapsed ? (
                  <Tooltip key={item.id} label={item.label} position="right" withArrow>
                    {btn}
                  </Tooltip>
                ) : (
                  btn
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

      {/* 右侧视口锁高主工作区 */}
      <div className="tsw-workspace">
        <header className="tsw-topbar">
          <Group gap={10} wrap="nowrap">
            <ActionIcon
              variant="subtle"
              color="gray"
              size={28}
              aria-label="切换侧边栏"
              onClick={() => setCollapsed((v) => !v)}
            >
              <Icon name="sidebar" size={15} />
            </ActionIcon>
            <div className="tsw-breadcrumb">
              <span className="tsw-breadcrumb-root">{activeNav.groupLabel}</span>
              <span className="tsw-breadcrumb-sep">/</span>
              <span className="tsw-breadcrumb-current">{activeNav.label}</span>
            </div>
          </Group>

          <Group gap={8} wrap="nowrap">
            <span className="tsw-stat-pill" title="母号总数 / 待处理数">
              母号 <strong>{stats?.totalMothers ?? 0}</strong>
            </span>
            <span className="tsw-stat-pill" title="空闲可用子号 / 已成所有者">
              空闲子号 <strong style={{ color: 'var(--tsw-primary)' }}>{stats?.idleChildren ?? 0}</strong>
              <span style={{ color: 'var(--tsw-border-strong)' }}>|</span>
              Owner <strong style={{ color: 'var(--tsw-bamboo)' }}>{stats?.ownerChildren ?? 0}</strong>
            </span>
            <span
              className="tsw-stat-pill"
              style={{ cursor: 'pointer' }}
              onClick={() => navigate('proxy')}
              title="点击配置按需代理"
            >
              活跃代理 <strong>{stats?.activeProxyCount ?? 0}</strong>
            </span>
            <Button
              variant="default"
              size="xs"
              leftSection={<Icon name="logs" size={13} />}
              onClick={() => setLogTarget({ title: '全局实时执行日志' })}
            >
              运行日志
            </Button>
            <ThemeToggle />
          </Group>
        </header>

        {/* 主内容区（flex: 1 + overflow: hidden，内部表格自滚，分页永久固定底部） */}
        <main className="tsw-main">
          {importToast ? (
            <Alert
              color="bamboo"
              variant="light"
              py={6}
              withCloseButton
              onClose={() => setImportToast(null)}
              style={{ flexShrink: 0 }}
            >
              {importToast}
            </Alert>
          ) : null}

          {page === 'workbench' ? (
            <PipelineWorkbenchPage
              dashboard={dashboard}
              loading={dashLoading}
              statusFilter={runStatusFilter}
              search={runSearch}
              onStatusFilterChange={setRunStatusFilter}
              onSearchChange={setRunSearch}
              onRefresh={() => void loadDashboard()}
              onOpenLogs={setLogTarget}
              onEditMaterial={setEditTarget}
              onOpenImport={setImportKind}
              onNavigateProxy={() => navigate('proxy')}
            />
          ) : null}

          {page === 'mothers' ? (
            <MothersPage
              revision={dataRevision}
              onOpenImport={() => setImportKind('mother')}
              onOpenLogs={setLogTarget}
              onEditMaterial={setEditTarget}
              onJumpWorkbench={() => navigate('workbench')}
            />
          ) : null}

          {page === 'children' ? (
            <ChildrenPage
              revision={dataRevision}
              onOpenImport={() => setImportKind('child')}
              onOpenLogs={setLogTarget}
              onEditMaterial={setEditTarget}
            />
          ) : null}

          {page === 'proxy' ? (
            <ProxySettingsPage
              proxyRevision={proxyRevision}
              onChanged={() => void loadDashboard()}
            />
          ) : null}
        </main>
      </div>

      {/* 全局共享模态框与右侧实时日志抽屉 */}
      <ImportModal
        kind={importKind ?? 'mother'}
        opened={importKind !== null}
        onClose={() => setImportKind(null)}
        onImported={(res) => handleImported(importKind ?? 'mother', res)}
      />

      <EditMaterialModal
        target={editTarget}
        onClose={() => setEditTarget(null)}
        onSaved={() => {
          void loadDashboard();
          setDataRevision((v) => v + 1);
        }}
      />

      <LogDrawer
        target={logTarget}
        liveLogs={liveLogs}
        onClose={() => setLogTarget(null)}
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
