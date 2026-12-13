import {
  ActionIcon,
  Alert,
  Badge,
  Box,
  Button,
  Group,
  MantineProvider,
  NavLink,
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

const NAV_ITEMS: { id: PageId; label: string; icon: IconName }[] = [
  { id: 'workbench', label: '流水线工作台', icon: 'workflow' },
  { id: 'mothers', label: '母号管理', icon: 'mothers' },
  { id: 'children', label: '子号管理', icon: 'children' },
  { id: 'proxy', label: '代理与设置', icon: 'proxy' },
];

function readPageFromHash(): PageId {
  const id = window.location.hash.replace(/^#\/?/, '');
  return NAV_ITEMS.find((item) => item.id === id)?.id ?? 'workbench';
}

function ThemeToggle() {
  const { toggleColorScheme } = useMantineColorScheme();
  const scheme = useComputedColorScheme('light');
  return (
    <Tooltip label={scheme === 'dark' ? '切换浅色模式' : '切换深色模式'}>
      <ActionIcon
        variant="subtle"
        color="gray"
        size={34}
        onClick={() => toggleColorScheme()}
        aria-label="切换主题"
      >
        <Icon name={scheme === 'dark' ? 'sun' : 'moon'} size={17} />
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
      <Paper withBorder p="xl" radius={14} w={360}>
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
          <Button loading={loading} fullWidth onClick={() => void unlock()}>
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

  const activeTitle = NAV_ITEMS.find((i) => i.id === page)?.label ?? '流水线工作台';
  const runningCount = dashboard?.stats.runningRuns ?? 0;

  return (
    <div className="tsw-shell" data-collapsed={collapsed || undefined}>
      {/* 精简 4 项左侧边栏 */}
      <aside className="tsw-sidebar">
        <div className="tsw-sidebar-brand">
          <BrandIdentity />
          {!collapsed ? (
            <Badge size="xs" color="indigo" variant="light" style={{ flexShrink: 0 }}>
              v2.0
            </Badge>
          ) : null}
        </div>

        <nav className="tsw-nav" aria-label="主导航">
          {NAV_ITEMS.map((item) => (
            <NavLink
              key={item.id}
              active={page === item.id}
              label={collapsed ? undefined : item.label}
              leftSection={<Icon name={item.icon} size={17} />}
              rightSection={
                !collapsed && item.id === 'workbench' && runningCount > 0 ? (
                  <Badge size="xs" color="indigo" variant="filled">
                    {runningCount}
                  </Badge>
                ) : undefined
              }
              onClick={() => navigate(item.id)}
            />
          ))}
        </nav>

        <div className="tsw-sidebar-footer">
          {!collapsed ? (
            <Text size="xs" c="dimmed">
              纯协议零浏览器 · 本地 SQLite
            </Text>
          ) : null}
        </div>
      </aside>

      {/* 主内容区 */}
      <div className="tsw-workspace">
        <header className="tsw-topbar">
          <Group gap={10}>
            <ActionIcon
              variant="subtle"
              color="gray"
              size={34}
              aria-label="切换侧边栏"
              onClick={() => setCollapsed((v) => !v)}
            >
              <Icon name="sidebar" size={17} />
            </ActionIcon>
            <Text size="sm" fw={600}>
              {activeTitle}
            </Text>
            {runningCount > 0 ? (
              <Badge size="xs" color="indigo" variant="dot">
                {runningCount} 条空间流水线运行中
              </Badge>
            ) : null}
          </Group>

          <Group gap={8}>
            <Button
              variant="subtle"
              color="gray"
              size="xs"
              leftSection={<Icon name="logs" size={15} />}
              onClick={() => setLogTarget({ title: '全局实时执行日志' })}
            >
              全局日志
            </Button>
            <ThemeToggle />
          </Group>
        </header>

        <main className="tsw-main">
          <div className="tsw-content">
            {importToast ? (
              <Alert
                color="green"
                variant="light"
                withCloseButton
                mb="md"
                onClose={() => setImportToast(null)}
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
          </div>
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
    <MantineProvider theme={appTheme} defaultColorScheme="auto">
      <WorkbenchShell />
    </MantineProvider>
  );
}
