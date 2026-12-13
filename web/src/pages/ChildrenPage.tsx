import {
  ActionIcon,
  Alert,
  Badge,
  Button,
  Checkbox,
  Group,
  Menu,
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
import type { ChildAccountView } from '../types';

const POOL_META: Record<string, { label: string; colorVar: string }> = {
  idle: { label: '空闲可用', colorVar: 'var(--tsw-primary)' },
  assigned: { label: '已分配执行中', colorVar: 'var(--tsw-celadon)' },
  owner: { label: '已成所有者', colorVar: 'var(--tsw-bamboo)' },
  invalid: { label: '资料异常', colorVar: 'var(--tsw-cinnabar)' },
};

const CHILD_TABS: { value: string; label: string }[] = [
  { value: '', label: '全部子号' },
  { value: 'idle', label: '空闲可用' },
  { value: 'assigned', label: '执行中' },
  { value: 'owner', label: '已成所有者' },
  { value: 'invalid', label: '资料异常' },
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
  const [search, setSearch] = useState('');
  const [poolStatus, setPoolStatus] = useState('');
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [loading, setLoading] = useState(false);
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<{ tone: 'bamboo' | 'cinnabar'; text: string } | null>(null);
  const [page, setPage] = useState(1);
  const [pageSize, setPageSize] = useState(20);

  async function load() {
    setLoading(true);
    try {
      const data = await api.listChildren({});
      setAllItems(data);
    } catch (err) {
      setNotice({ tone: 'cinnabar', text: err instanceof Error ? err.message : '读取子号失败' });
    } finally {
      setLoading(false);
    }
  }

  useEffect(() => {
    void load();
  }, [revision]);

  useEffect(() => {
    setPage(1);
  }, [search, poolStatus]);

  const counts = useMemo(() => {
    const map: Record<string, number> = { '': allItems.length };
    for (const item of allItems) {
      map[item.poolStatus] = (map[item.poolStatus] ?? 0) + 1;
    }
    return map;
  }, [allItems]);

  const filtered = useMemo(() => {
    const q = search.trim().toLowerCase();
    return allItems.filter((item) => {
      if (poolStatus && item.poolStatus !== poolStatus) return false;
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
  }, [allItems, search, poolStatus]);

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

  async function batchDelete() {
    if (!selected.size) return;
    setBusy(true);
    setNotice(null);
    try {
      const res = await api.deleteChildren([...selected]);
      setNotice({ tone: 'bamboo', text: `已删除 ${res.deleted} 个子号` });
      setSelected(new Set());
      await load();
    } catch (err) {
      setNotice({ tone: 'cinnabar', text: err instanceof Error ? err.message : '删除失败' });
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="tsw-page-fill">
      {/* 顶部池状态数字 Tab + 导入导出操作 */}
      <div className="tsw-tab-strip">
        <div className="tsw-status-tabs" role="tablist" aria-label="子号池状态筛选">
          {CHILD_TABS.map((tab) => (
            <button
              key={tab.value || 'all'}
              type="button"
              role="tab"
              className="tsw-status-tab"
              data-active={poolStatus === tab.value || undefined}
              onClick={() => setPoolStatus(tab.value)}
            >
              <span>{tab.label}</span>
              <span className="tsw-status-tab-count">{counts[tab.value] ?? 0}</span>
            </button>
          ))}
        </div>

        <Group gap={8}>
          <Menu shadow="md" width={220}>
            <Menu.Target>
              <Button variant="default" size="xs" leftSection={<Icon name="download" size={13} />}>
                导出子号
              </Button>
            </Menu.Target>
            <Menu.Dropdown>
              <Menu.Item
                onClick={() => void downloadFile('/exports/owner-children.txt', 'owner-children.txt')}
              >
                仅导出已成所有者子号 (TXT)
              </Menu.Item>
              <Menu.Item
                onClick={() => void downloadFile('/exports/all-children.txt', 'all-children.txt')}
              >
                导出全部子号资料 (TXT)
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

      {/* 紧凑搜索与批量操作条 */}
      <div className="tsw-toolbar-card">
        <Group justify="space-between" align="center" wrap="wrap" gap="sm">
          <Group gap={8} wrap="wrap">
            <TextInput
              placeholder="搜索子号 / 归属母号 / 空间名称"
              size="xs"
              w={260}
              leftSection={<Icon name="search" size={13} />}
              value={search}
              onChange={(e) => setSearch(e.currentTarget.value)}
            />
            {poolStatus || search ? (
              <Button
                variant="subtle"
                size="xs"
                onClick={() => {
                  setPoolStatus('');
                  setSearch('');
                }}
              >
                重置筛选
              </Button>
            ) : null}
          </Group>

          <Group gap={8}>
            {selected.size > 0 ? (
              <Button
                variant="light"
                color="cinnabar"
                size="xs"
                loading={busy}
                leftSection={<Icon name="trash" size={12} />}
                onClick={() => void batchDelete()}
              >
                删除已选 ({selected.size})
              </Button>
            ) : null}
            <Tooltip label="刷新子号池">
              <ActionIcon variant="default" size={30} loading={loading} onClick={() => void load()}>
                <Icon name="refresh" size={14} />
              </ActionIcon>
            </Tooltip>
          </Group>
        </Group>
      </div>

      {notice ? (
        <Alert
          color={notice.tone}
          variant="light"
          py={6}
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
            <Table highlightOnHover verticalSpacing={9} horizontalSpacing={14} miw={860}>
              <Table.Thead>
                <Table.Tr>
                  <Table.Th w={42}>
                    <Checkbox
                      checked={pageAllSelected}
                      indeterminate={pageSomeSelected}
                      onChange={togglePageAll}
                      aria-label="全选当前页子号"
                    />
                  </Table.Th>
                  <Table.Th>子号邮箱</Table.Th>
                  <Table.Th w={116}>池状态</Table.Th>
                  <Table.Th>归属母号 / 空间</Table.Th>
                  <Table.Th>子号 4 步进度</Table.Th>
                  <Table.Th w={120} ta="right">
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
                        <Group gap={6} wrap="nowrap">
                          <Text size="sm" fw={600} ff="monospace">
                            {c.email}
                          </Text>
                          <Badge size="xs" color={c.hasTotp ? 'bamboo' : 'gray'} variant="light">
                            {c.hasTotp ? '2FA' : '无2FA'}
                          </Badge>
                        </Group>
                        {c.errorMsg ? (
                          <Text size="xs" c="cinnabar" mt={2}>
                            {c.errorMsg}
                          </Text>
                        ) : null}
                      </Table.Td>
                      <Table.Td>
                        <span className="tsw-status-dot" style={{ color: meta.colorVar }}>
                          {meta.label}
                        </span>
                      </Table.Td>
                      <Table.Td>
                        {c.motherEmail ? (
                          <div>
                            <Text size="xs" ff="monospace">
                              {c.motherEmail}
                            </Text>
                            {c.workspaceName ? (
                              <Text size="xs" c="dimmed">
                                空间：{c.workspaceName}
                              </Text>
                            ) : null}
                          </div>
                        ) : (
                          <Text size="xs" c="dimmed">
                            未分配（等待自动领取）
                          </Text>
                        )}
                      </Table.Td>
                      <Table.Td>
                        {c.childStep ? (
                          <ChildStepBar step={c.childStep} status={c.childRunStatus ?? 'pending'} />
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
                            size="compact-xs"
                            onClick={() => onOpenLogs({ title: `子号 ${c.email}`, childId: c.id })}
                          >
                            日志
                          </Button>
                          <Button
                            variant="subtle"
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
              <Text size="sm" c="dimmed">
                {loading ? '正在加载子号池...' : '暂无符合条件的子号，点击右上角「导入子号」添加'}
              </Text>
            </div>
          )}
        </div>

        {/* 底部永久固定分页栏 */}
        <PaginationFooter
          total={filtered.length}
          page={safePage}
          pageSize={pageSize}
          currentPageCount={pageItems.length}
          selectedCount={selected.size}
          onPageChange={setPage}
          onPageSizeChange={(nextSize) => {
            setPageSize(nextSize);
            setPage(1);
          }}
          onSelectAllFiltered={() => setSelected(new Set(filtered.map((i) => i.id)))}
          onClearSelection={() => setSelected(new Set())}
        />
      </div>
    </div>
  );
}
