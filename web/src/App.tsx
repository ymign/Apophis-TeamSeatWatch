import {
  ActionIcon,
  Alert,
  Box,
  Button,
  Group,
  MantineProvider,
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
    <Tooltip label={scheme === 'dark' ? '切换宣纸昼间模式' : '切换松烟墨玉夜间模式'} withArrow>
      <ActionIcon
        variant="subtle"
        color="gray"
        size={34}
        onClick={() => toggleColorScheme()}
        aria-label="切换昼夜模式"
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
    <>
      <div className="tsw-atmosphere" aria-hidden="true" />
      <div className="tsw-paper-grain" aria-hidden="true" />
      <Box className="tsw-gate">
        <div className="tsw-bezel" style={{ width: '100%', maxWidth: 396 }}>
          <div className="tsw-bezel-core" style={{ padding: 28 }}>
            <Stack gap="md">
              <BrandIdentity />
              <div>
                <Title order={3} className="tsw-serif-title">
                  远程访问验证
                </Title>
                <Text size="xs" c="dimmed" mt={4}>
                  当前工作台已启用远程访问密码保护，请输入密码解锁
                </Text>
              </div>
              {err ? (
                <Alert color="red" variant="light">
                  {err}
                </Alert>
              ) : null}
              <PasswordInput
                label="访问密码"
                placeholder="请输入访问密码"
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
          </div>
        </div>
      </Box>
    </>
  );
}

function WorkbenchShell() {
  const [page, setPage] = useState<PageId>(readPageFromHash);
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

  const runningCount = dashboard?.stats.runningRuns ?? 0;

  return (
    <>
      {/* 宣纸青岚晨雾 + 细颗粒纸感背景层 */}
      <div className="tsw-atmosphere" aria-hidden="true" />
      <div className="tsw-paper-grain" aria-hidden="true" />

      <div className="tsw-app-frame">
        {/* 顶部悬浮云廊浮岛导航：释放 100% 横向视野，四页一眼直达 */}
        <header className="tsw-header-wrap">
          <div className="tsw-floating-nav">
            <div className="tsw-floating-nav-core">
              <Group gap={10} wrap="nowrap">
                <BrandIdentity />
                <span className="tsw-version-seal">v2.0</span>
              </Group>

              <nav className="tsw-nav-pills" aria-label="主导航">
                {NAV_ITEMS.map((item) => {
                  const active = page === item.id;
                  return (
                    <button
                      key={item.id}
                      type="button"
                      className="tsw-nav-pill"
                      data-active={active || undefined}
                      aria-current={active ? 'page' : undefined}
                      onClick={() => navigate(item.id)}
                    >
                      <Icon name={item.icon} size={15} />
                      <span>{item.label}</span>
                      {item.id === 'workbench' && runningCount > 0 ? (
                        <span className="tsw-nav-dot" title={`${runningCount} 条空间流水线运行中`}>
                          {runningCount}
                        </span>
                      ) : null}
                    </button>
                  );
                })}
              </nav>

              <div className="tsw-header-tools">
                <Button
                  variant="subtle"
                  color="gray"
                  size="xs"
                  leftSection={<Icon name="logs" size={14} />}
                  onClick={() => setLogTarget({ title: '全局实时执行日志' })}
                >
                  执行日志
                </Button>
                <ThemeToggle />
              </div>
            </div>
          </div>
        </header>

        {/* 疏朗宽幅主画卷 */}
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

            <div key={page} className="tsw-page-enter">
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
          </div>
        </main>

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
    </>
  );
}

export default function App() {
  return (
    <MantineProvider theme={appTheme} defaultColorScheme="light">
      <WorkbenchShell />
    </MantineProvider>
  );
}
