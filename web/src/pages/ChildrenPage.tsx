import {
  ActionIcon,
  Alert,
  Badge,
  Button,
  Checkbox,
  Group,
  Menu,
  Select,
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
import { ChildStepBar } from '../components/StepProgress';
import { copyToClipboard } from '../shared/format';
import type { ChildAccountView } from '../types';

type ChildTab = 'all' | 'idle' | 'assigned' | 'owner' | 'failed' | 'invalid';

const POOL_META: Record<string, { label: string; colorVar: string }> = {
  idle: { label: '空闲可用', colorVar: 'var(--tsw-primary)' },
  assigned: { label: '执行中', colorVar: 'var(--tsw-celadon)' },
  owner: { label: '已成所有者', colorVar: 'var(--tsw-bamboo)' },
  invalid: { label: '资料异常', colorVar: 'var(--tsw-cinnabar)' },
};

const CHILD_TABS: { value: ChildTab; label: string }[] = [
  { value: 'all', label: '全部子号' },
  { value: 'idle', label: '空闲可用' },
  { value: 'assigned', label: '执行中' },
  { value: 'owner', label: '已成Owner' },
  { value: 'failed', label: '入群异常' },
  { value: 'invalid', label: '资料异常' },
];

const POOL_OPTIONS = [
  { value: 'all', label: '全部池状态' },
  { value: 'idle', label: '空闲可用' },
  { value: 'assigned', label: '已分配执行中' },
  { value: 'owner', label: '已成所有者' },
  { value: 'invalid', label: '资料异常' },
];

const TOTP_OPTIONS = [
  { value: 'all', label: '全部 2FA 配置' },
  { value: 'has_2fa', label: '已配置 2FA' },
  { value: 'no_2fa', label: '未配置 2FA' },
];

const SESSION_OPTIONS = [
  { value: 'all', label: '全部会话状态' },
  { value: 'valid', label: '会话有效' },
  { value: 'need_login', label: '需重新登录' },
];

const BIND_OPTIONS = [
  { value: 'all', label: '全部归属状态' },
  { value: 'bound', label: '已绑定母号/空间' },
  { value: 'unbound', label: '尚未绑定空间' },
];

export function ChildrenPage({
  revision,
  onOpenImport,
  onOpenLogs,
  onEditMaterial,
}: {
  revision: number;
  onOpenImport: () => void;
  onOpenLogs: (target: LogTarget) => void;
  onEditMaterial: (target: EditMaterialTarget) => void;
}) {
  const [allItems, setAllItems] = useState<ChildAccountView[]>([]);
  const [tab, setTab] = useState<ChildTab>('all');
  const [search, setSearch] = useState('');
  const [filterOpen, setFilterOpen] = useState(false);

  const [filterPool, setFilterPool] = useState('all');
  const [filterTotp, setFilterTotp] = useState('all');
  const [filterSession, setFilterSession] = useState('all');
  const [filterBind, setFilterBind] = useState('all');

  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [loading, setLoading] = useState(false);
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<{ tone: 'teal' | 'red'; text: string } | null>(null);
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [page, setPage] = useState(1);
  const [pageSize, setPageSize] = useState(20);

  async function load() {
    setLoading(true);
    try {
      const data = await api.listChildren({});
      setAllItems(data);
    } catch (err) {
      setNotice({ tone: 'red', text: err instanceof Error ? err.message : '读取子号失败' });
    } finally {
      setLoading(false);
    }
  }

  useEffect(() => {
    void load();
  }, [revision]);

  useEffect(() => {
    setPage(1);
  }, [tab, search, filterPool, filterTotp, filterSession, filterBind]);

  function matchesTab(c: ChildAccountView, t: ChildTab): boolean {
    switch (t) {
      case 'all':
        return true;
      case 'failed':
        return c.childRunStatus === 'failed';
      default:
        return c.poolStatus === t;
    }
  }

  const counts = useMemo(() => {
    const map: Record<ChildTab, number> = {
      all: allItems.length,
      idle: 0,
      assigned: 0,
      owner: 0,
      failed: 0,
      invalid: 0,
    };
    for (const c of allItems) {
      if (c.poolStatus in map) map[c.poolStatus as ChildTab] += 1;
      if (c.childRunStatus === 'failed') map.failed += 1;
    }
    return map;
  }, [allItems]);

  const filtered = useMemo(() => {
    const q = search.trim().toLowerCase();
    return allItems.filter((item) => {
      if (!matchesTab(item, tab)) return false;
      if (filterPool !== 'all' && item.poolStatus !== filterPool) return false;
      if (filterTotp === 'has_2fa' && !item.hasTotp) return false;
      if (filterTotp === 'no_2fa' && item.hasTotp) return false;
      if (filterSession === 'valid' && !item.hasValidSession) return false;
      if (filterSession === 'need_login' && item.hasValidSession) return false;
      if (filterBind === 'bound' && !item.motherEmail) return false;
      if (filterBind === 'unbound' && item.motherEmail) return false;
      if (
        q &&
        !item.email.toLowerCase().includes(q) &&
        !(item.motherEmail ?? '').toLowerCase().includes(q) &&
        !(item.workspaceName ?? '').toLowerCase().includes(q)
      ) {
        return false;
      }
      return true;
    });
  }, [allItems, tab, search, filterPool, filterTotp, filterSession, filterBind]);

  const activeChips = useMemo(() => {
    const chips: { key: string; label: string; clear: () => void }[] = [];
    if (filterPool !== 'all') {
      chips.push({
        key: 'pool',
        label: `池状态：${POOL_OPTIONS.find((o) => o.value === filterPool)?.label ?? filterPool}`,
        clear: () => setFilterPool('all'),
      });
    }
    if (filterTotp !== 'all') {
      chips.push({
        key: 'totp',
        label: `安全：${TOTP_OPTIONS.find((o) => o.value === filterTotp)?.label ?? filterTotp}`,
        clear: () => setFilterTotp('all'),
      });
    }
    if (filterSession !== 'all') {
      chips.push({
        key: 'session',
        label: `会话：${SESSION_OPTIONS.find((o) => o.value === filterSession)?.label ?? filterSession}`,
        clear: () => setFilterSession('all'),
      });
    }
    if (filterBind !== 'all') {
      chips.push({
        key: 'bind',
        label: `归属：${BIND_OPTIONS.find((o) => o.value === filterBind)?.label ?? filterBind}`,
        clear: () => setFilterBind('all'),
      });
    }
    return chips;
  }, [filterPool, filterTotp, filterSession, filterBind]);

  function resetAllFilters() {
    setTab('all');
    setSearch('');
    setFilterPool('all');
    setFilterTotp('all');
    setFilterSession('all');
    setFilterBind('all');
  }

  const totalPages = Math.max(1, Math.ceil(filtered.length / pageSize));
  const safePage = Math.min(page, totalPages);
  const pageItems = useMemo(() => {
    const start = (safePage - 1) * pageSize;
    return filtered.slice(start, start + pageSize);
  }, [filtered, safePage, pageSize]);

  const pageAllSelected = pageItems.length > 0 && pageItems.every((i) => selected.has(i.id));
  const pageSomeSelected = pageItems.some((i) => selected.has(i.id)) && !pageAllSelected;

  function togglePageAll() {
    setSelected((prev) => {
      const next = new Set(prev);
      if (pageAllSelected) {
        for (const i of pageItems) next.delete(i.id);
      } else {
        for (const i of pageItems) next.add(i.id);
      }
      return next;
    });
  }

  async function handleExportFiltered(format: 'txt' | 'emails', selectedOnly: boolean) {
    const ids = selectedOnly ? [...selected] : filtered.map((c) => c.id);
    if (!ids.length) {
      setNotice({ tone: 'red', text: '没有可导出的子号记录' });
      return;
    }
    setBusy(true);
    try {
      await downloadFile(
        '/children/export',
        format === 'emails' ? 'children-emails.txt' : 'children.txt',
        {
          method: 'POST',
          body: JSON.stringify({ ids, format }),
        },
      );
    } catch (err) {
      setNotice({ tone: 'red', text: err instanceof Error ? err.message : '导出失败' });
    } finally {
      setBusy(false);
    }
  }

  async function handleCopyEmails() {
    const list = selected.size
      ? allItems.filter((c) => selected.has(c.id)).map((c) => c.email)
      : filtered.map((c) => c.email);
    if (!list.length) return;
    const ok = await copyToClipboard(list.join('\n'));
    if (ok) {
      setNotice({ tone: 'teal', text: `已复制 ${list.length} 个子号邮箱到剪贴板` });
    }
  }

  async function batchDelete() {
    if (!selected.size) return;
    setBusy(true);
    setNotice(null);
    try {
      const res = await api.deleteChildren([...selected]);
      setNotice({ tone: 'teal', text: `已删除 ${res.deleted} 个子号` });
      setSelected(new Set());
      await load();
    } catch (err) {
      setNotice({ tone: 'red', text: err instanceof Error ? err.message : '删除失败' });
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="tsw-page-fill">
      {/* 顶部池状态数字 Tab + 导入导出操作 */}
      <div className="tsw-tab-strip">
        <div className="tsw-status-tabs" role="tablist" aria-label="子号池状态筛选">
          {CHILD_TABS.map((item) => (
            <button
              key={item.value}
              type="button"
              role="tab"
              className="tsw-status-tab"
              data-active={tab === item.value || undefined}
              onClick={() => setTab(item.value)}
            >
              <span>{item.label}</span>
              <span className="tsw-status-tab-count">{counts[item.value] ?? 0}</span>
            </button>
          ))}
        </div>

        <Group gap={8}>
          <Menu shadow="md" width={236} position="bottom-end">
            <Menu.Target>
              <Button
                variant="default"
                size="xs"
                loading={busy}
                leftSection={<Icon name="download" size={13} />}
                rightSection={<Icon name="chevron-down" size={12} />}
              >
                导出子号
              </Button>
            </Menu.Target>
            <Menu.Dropdown>
              <Menu.Label>按当前筛选导出 ({filtered.length})</Menu.Label>
              <Menu.Item onClick={() => void handleExportFiltered('txt', false)}>
                导出当前筛选凭据 (TXT)
              </Menu.Item>
              <Menu.Item onClick={() => void handleExportFiltered('emails', false)}>
                导出当前筛选纯邮箱 (TXT)
              </Menu.Item>
              {selected.size > 0 ? (
                <Menu.Item onClick={() => void handleExportFiltered('txt', true)}>
                  仅导出已勾选凭据 ({selected.size})
                </Menu.Item>
              ) : null}
              <Menu.Divider />
              <Menu.Label>全局常用预设</Menu.Label>
              <Menu.Item
                onClick={() => void downloadFile('/exports/owner-children.txt', 'owner-children.txt')}
              >
                仅导出已成所有者子号 (TXT)
              </Menu.Item>
              <Menu.Item
                onClick={() =>
                  void downloadFile('/exports/workspace-summary.csv', 'workspace-summary.csv')
                }
              >
                导出母子号空间归属表 (CSV)
              </Menu.Item>
              <Menu.Item
                onClick={() => void downloadFile('/exports/failed-accounts.txt', 'failed-accounts.txt')}
              >
                导出异常失败清单 (TXT)
              </Menu.Item>
            </Menu.Dropdown>
          </Menu>
          <Button size="xs" leftSection={<Icon name="upload" size={13} />} onClick={onOpenImport}>
            导入子号
          </Button>
        </Group>
      </div>

      {/* 可折叠多维筛选卡 */}
      {filterOpen ? (
        <div className="tsw-filter-panel">
          <div className="tsw-filter-grid">
            <Select
              label="子号池状态"
              size="xs"
              data={POOL_OPTIONS}
              value={filterPool}
              onChange={(v) => setFilterPool(v ?? 'all')}
            />
            <Select
              label="2FA 安全配置"
              size="xs"
              data={TOTP_OPTIONS}
              value={filterTotp}
              onChange={(v) => setFilterTotp(v ?? 'all')}
            />
            <Select
              label="登录会话"
              size="xs"
              data={SESSION_OPTIONS}
              value={filterSession}
              onChange={(v) => setFilterSession(v ?? 'all')}
            />
            <Select
              label="归属母号/空间"
              size="xs"
              data={BIND_OPTIONS}
              value={filterBind}
              onChange={(v) => setFilterBind(v ?? 'all')}
            />
          </div>
          <Group justify="flex-end" mt={8}>
            <Button
              size="compact-xs"
              variant="subtle"
              color="gray"
              leftSection={<Icon name="x" size={12} />}
              onClick={resetAllFilters}
            >
              重置全部筛选
            </Button>
          </Group>
        </div>
      ) : null}

      {/* 工具栏 */}
      <div className="tsw-toolbar-card">
        <Group justify="space-between" align="center" wrap="wrap" gap="sm">
          <Group gap={8} wrap="wrap">
            <TextInput
              placeholder="搜索子号邮箱 / 归属母号 / 空间名称..."
              size="xs"
              w={260}
              leftSection={<Icon name="search" size={13} />}
              value={search}
              onChange={(e) => setSearch(e.currentTarget.value)}
            />
            <Button
              size="xs"
              variant={filterOpen || activeChips.length > 0 ? 'light' : 'default'}
              color={activeChips.length > 0 ? 'blue' : 'gray'}
              leftSection={<Icon name="filter" size={13} />}
              onClick={() => setFilterOpen((v) => !v)}
            >
              筛选{activeChips.length ? ` (${activeChips.length})` : ''}
            </Button>
            <Tooltip label="刷新子号池">
              <ActionIcon variant="default" size={30} loading={loading} onClick={() => void load()}>
                <Icon name="refresh" size={14} />
              </ActionIcon>
            </Tooltip>
          </Group>

          <Group gap={8}>
            <Button
              size="xs"
              variant="default"
              disabled={filtered.length === 0 && selected.size === 0}
              leftSection={<Icon name="copy" size={13} />}
              onClick={() => void handleCopyEmails()}
            >
              {selected.size > 0 ? `复制已选邮箱 (${selected.size})` : `复制筛选邮箱 (${filtered.length})`}
            </Button>
            {selected.size > 0 ? (
              <Button
                variant="light"
                color="red"
                size="xs"
                loading={busy}
                leftSection={<Icon name="trash" size={12} />}
                onClick={() => void batchDelete()}
              >
                删除已选 ({selected.size})
              </Button>
            ) : null}
          </Group>
        </Group>

        {activeChips.length > 0 ? (
          <div className="tsw-active-chips">
            <span className="tsw-chips-prefix">当前筛选 {activeChips.length}</span>
            {activeChips.map((chip) => (
              <span key={chip.key} className="tsw-filter-chip">
                <span>{chip.label}</span>
                <button
                  type="button"
                  className="tsw-chip-close"
                  onClick={chip.clear}
                  aria-label={`移除 ${chip.label}`}
                >
                  ×
                </button>
              </span>
            ))}
            <button type="button" className="tsw-chips-clear" onClick={resetAllFilters}>
              清空筛选
            </button>
          </div>
        ) : null}
      </div>

      {notice ? (
        <Alert
          color={notice.tone}
          variant="light"
          py={5}
          withCloseButton
          onClose={() => setNotice(null)}
          style={{ flexShrink: 0 }}
        >
          {notice.text}
        </Alert>
      ) : null}

      {/* 吸顶表格卡片 + 底部永久固定分页 */}
      <div className="tsw-table-card">
        <div className="tsw-table-scroll">
          {pageItems.length > 0 ? (
            <Table highlightOnHover verticalSpacing={8} horizontalSpacing={12} miw={880}>
              <Table.Thead>
                <Table.Tr>
                  <Table.Th w={40}>
                    <Checkbox
                      checked={pageAllSelected}
                      indeterminate={pageSomeSelected}
                      onChange={togglePageAll}
                      aria-label="全选当前页子号"
                    />
                  </Table.Th>
                  <Table.Th w={250}>子号邮箱 / 安全</Table.Th>
                  <Table.Th w={110}>池状态</Table.Th>
                  <Table.Th w={230}>归属母号 / 空间</Table.Th>
                  <Table.Th>子号 4 步进度</Table.Th>
                  <Table.Th w={116} ta="right">
                    操作
                  </Table.Th>
                </Table.Tr>
              </Table.Thead>
              <Table.Tbody>
                {pageItems.map((c) => {
                  const meta = POOL_META[c.poolStatus] ?? { label: c.poolStatus, colorVar: 'var(--tsw-muted)' };
                  return (
                    <Table.Tr key={c.id}>
                      <Table.Td>
                        <Checkbox
                          checked={selected.has(c.id)}
                          onChange={() => {
                            setSelected((prev) => {
                              const next = new Set(prev);
                              if (next.has(c.id)) next.delete(c.id);
                              else next.add(c.id);
                              return next;
                            });
                          }}
                          aria-label={`选择 ${c.email}`}
                        />
                      </Table.Td>
                      <Table.Td>
                        <Stack gap={3}>
                          <button
                            type="button"
                            className="tsw-email-copy-btn"
                            title={`点击复制 ${c.email}`}
                            onClick={() => {
                              void copyToClipboard(c.email).then((ok) => {
                                if (ok) {
                                  setCopiedId(c.id);
                                  window.setTimeout(() => setCopiedId(null), 1200);
                                }
                              });
                            }}
                          >
                            <span className="tsw-mono-ellipsis">{c.email}</span>
                            <Icon name={copiedId === c.id ? 'check' : 'copy'} size={12} />
                          </button>
                          <Group gap={5}>
                            <Badge size="xs" variant="light" color={c.hasTotp ? 'teal' : 'gray'}>
                              {c.hasTotp ? '2FA' : '无 2FA'}
                            </Badge>
                            {c.hasValidSession ? (
                              <Badge size="xs" variant="light" color="blue">
                                会话有效
                              </Badge>
                            ) : null}
                          </Group>
                        </Stack>
                      </Table.Td>
                      <Table.Td>
                        <span className="tsw-status-dot" style={{ color: meta.colorVar }}>
                          {meta.label}
                        </span>
                      </Table.Td>
                      <Table.Td>
                        {c.motherEmail ? (
                          <div>
                            <Text size="xs" ff="monospace" fw={500} lineClamp={1}>
                              {c.motherEmail}
                            </Text>
                            <Text size="xs" c="dimmed" lineClamp={1}>
                              {c.workspaceName || '待确认空间'}
                            </Text>
                          </div>
                        ) : (
                          <Text size="xs" c="dimmed">
                            待自动锁定分配
                          </Text>
                        )}
                      </Table.Td>
                      <Table.Td>
                        {c.childStep && c.childRunStatus ? (
                          <div>
                            <ChildStepBar step={c.childStep} status={c.childRunStatus} />
                            {c.errorMsg ? (
                              <Tooltip label={c.errorMsg} multiline maw={340} withArrow>
                                <Text size="xs" c="red" mt={2} lineClamp={1} style={{ maxWidth: 240 }}>
                                  {c.errorMsg}
                                </Text>
                              </Tooltip>
                            ) : null}
                          </div>
                        ) : (
                          <Text size="xs" c="dimmed">
                            空闲待命
                          </Text>
                        )}
                      </Table.Td>
                      <Table.Td>
                        <Group gap={4} justify="flex-end" wrap="nowrap">
                          <Button
                            variant="subtle"
                            color="gray"
                            size="compact-xs"
                            onClick={() => onOpenLogs({ title: `子号 ${c.email}`, childId: c.id })}
                          >
                            日志
                          </Button>
                          <Button
                            variant="subtle"
                            color="gray"
                            size="compact-xs"
                            onClick={() =>
                              onEditMaterial({
                                kind: 'child',
                                id: c.id,
                                email: c.email,
                                hasTotp: c.hasTotp,
                              })
                            }
                          >
                            修正
                          </Button>
                        </Group>
                      </Table.Td>
                    </Table.Tr>
                  );
                })}
              </Table.Tbody>
            </Table>
          ) : (
            <div className="tsw-empty-box">
              <div className="tsw-empty-icon">
                <Icon name="children" size={22} />
              </div>
              <Text fw={600} size="sm">
                {allItems.length === 0 ? '空闲子号池为空' : '当前筛选条件下暂无子号'}
              </Text>
              <Text size="xs" c="dimmed">
                导入子号后，在「母号管理」执行批量邀请并设 Owner 时系统会自动按剩余空位原子锁定分配。
              </Text>
              {allItems.length === 0 ? (
                <Button size="xs" leftSection={<Icon name="upload" size={13} />} onClick={onOpenImport}>
                  批量导入子号
                </Button>
              ) : (
                <Button size="xs" variant="default" onClick={resetAllFilters}>
                  重置筛选
                </Button>
              )}
            </div>
          )}
        </div>

        <PaginationFooter
          total={filtered.length}
          page={safePage}
          pageSize={pageSize}
          currentPageCount={pageItems.length}
          selectedCount={selected.size}
          onSelectAllFiltered={() => setSelected(new Set(filtered.map((c) => c.id)))}
          onClearSelection={() => setSelected(new Set())}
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
