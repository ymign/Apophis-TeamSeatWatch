import {
  Alert,
  Badge,
  Button,
  Checkbox,
  Group,
  Stack,
  Table,
  Text,
  TextInput,
  Tooltip,
  ActionIcon,
} from '@mantine/core';
import { useEffect, useMemo, useState } from 'react';
import { api, downloadFile } from '../api';
import type { EditMaterialTarget } from '../components/EditMaterialModal';
import { Icon } from '../components/Icons';
import type { LogTarget } from '../components/LogDrawer';
import { PaginationFooter } from '../components/PaginationFooter';
import { MotherStepBar } from '../components/StepProgress';
import type { MotherAccountView } from '../types';

const STATUS_META: Record<string, { label: string; colorVar: string }> = {
  pending: { label: '待运行', colorVar: 'var(--tsw-muted)' },
  running: { label: '执行中', colorVar: 'var(--tsw-primary)' },
  discovered: { label: '已发现空间', colorVar: 'var(--tsw-celadon)' },
  completed: { label: '已完成', colorVar: 'var(--tsw-bamboo)' },
  partial: { label: '部分完成', colorVar: 'var(--tsw-amber)' },
  failed: { label: '失败', colorVar: 'var(--tsw-cinnabar)' },
  skipped: { label: '已跳过', colorVar: 'var(--tsw-amber)' },
};

const MOTHER_TABS: { value: string; label: string }[] = [
  { value: '', label: '全部母号' },
  { value: 'pending', label: '待运行' },
  { value: 'running', label: '执行中' },
  { value: 'discovered', label: '已发现' },
  { value: 'completed', label: '已完成' },
  { value: 'partial', label: '部分完成' },
  { value: 'failed', label: '异常失败' },
  { value: 'skipped', label: '已跳过' },
];

export function MothersPage({
  revision,
  onOpenImport,
  onOpenLogs,
  onEditMaterial,
  onJumpWorkbench,
}: {
  revision: number;
  onOpenImport: () => void;
  onOpenLogs: (target: LogTarget) => void;
  onEditMaterial: (target: EditMaterialTarget) => void;
  onJumpWorkbench: () => void;
}) {
  const [allItems, setAllItems] = useState<MotherAccountView[]>([]);
  const [search, setSearch] = useState('');
  const [status, setStatus] = useState('');
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [loading, setLoading] = useState(false);
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<{ tone: 'bamboo' | 'cinnabar'; text: string } | null>(null);
  const [page, setPage] = useState(1);
  const [pageSize, setPageSize] = useState(20);

  async function load() {
    setLoading(true);
    try {
      const data = await api.listMothers({});
      setAllItems(data);
    } catch (err) {
      setNotice({ tone: 'cinnabar', text: err instanceof Error ? err.message : '读取母号失败' });
    } finally {
      setLoading(false);
    }
  }

  useEffect(() => {
    void load();
  }, [revision]);

  useEffect(() => {
    setPage(1);
  }, [search, status]);

  // 统计各状态数量供顶部 Tab 展示
  const counts = useMemo(() => {
    const map: Record<string, number> = { '': allItems.length };
    for (const item of allItems) {
      map[item.status] = (map[item.status] ?? 0) + 1;
    }
    return map;
  }, [allItems]);

  const filtered = useMemo(() => {
    const q = search.trim().toLowerCase();
    return allItems.filter((item) => {
      if (status && item.status !== status) return false;
      if (q) {
        const hitEmail = item.email.toLowerCase().includes(q);
        const hitWs = (item.workspaces ?? []).some((w) => w.name.toLowerCase().includes(q));
        if (!hitEmail && !hitWs) return false;
      }
      return true;
    });
  }, [allItems, search, status]);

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

  async function batchRun(mode: 'full' | 'discover_only') {
    if (!selected.size) return;
    setBusy(true);
    setNotice(null);
    try {
      const res = await api.startPipeline({
        scope: 'selected',
        mode,
        motherIds: [...selected],
      });
      setNotice({
        tone: 'bamboo',
        text: `已将 ${res.queuedCount} 个母号加入${mode === 'full' ? '全自动流水线' : '仅发现空间'}队列`,
      });
      setSelected(new Set());
      onJumpWorkbench();
    } catch (err) {
      setNotice({ tone: 'cinnabar', text: err instanceof Error ? err.message : '启动失败' });
    } finally {
      setBusy(false);
    }
  }

  async function runSingleMother(motherId: string, mode: 'full' | 'discover_only' = 'full') {
    setBusy(true);
    setNotice(null);
    try {
      const res = await api.startPipeline({
        scope: 'selected',
        mode,
        motherIds: [motherId],
      });
      if (res.queuedCount === 0) {
        setNotice({ tone: 'cinnabar', text: '该母号当前已在运行或排队队列中' });
      } else {
        onJumpWorkbench();
      }
    } catch (err) {
      setNotice({ tone: 'cinnabar', text: err instanceof Error ? err.message : '启动失败' });
    } finally {
      setBusy(false);
    }
  }

  async function runAllPending() {
    setBusy(true);
    setNotice(null);
    try {
      const res = await api.startPipeline({ scope: 'all_pending', mode: 'full' });
      if (res.queuedCount === 0) {
        setNotice({ tone: 'cinnabar', text: '当前没有可启动的母号（或均已在运行/已完成）' });
      } else {
        onJumpWorkbench();
      }
    } catch (err) {
      setNotice({ tone: 'cinnabar', text: err instanceof Error ? err.message : '启动失败' });
    } finally {
      setBusy(false);
    }
  }

  async function batchDelete() {
    if (!selected.size) return;
    setBusy(true);
    setNotice(null);
    try {
      const res = await api.deleteMothers([...selected]);
      setNotice({ tone: 'bamboo', text: `已删除 ${res.deleted} 个母号` });
      setSelected(new Set());
      await load();
    } catch (err) {
      setNotice({ tone: 'cinnabar', text: err instanceof Error ? err.message : '删除失败' });
    } finally {
      setBusy(false);
    }
  }

  async function exportSelected() {
    setBusy(true);
    try {
      await downloadFile('/mothers/export', 'mothers.txt', {
        method: 'POST',
        body: JSON.stringify({ ids: [...selected] }),
      });
    } catch (err) {
      setNotice({ tone: 'cinnabar', text: err instanceof Error ? err.message : '导出失败' });
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="tsw-page-fill">
      {/* 顶部状态数字 Tab + 导入导出操作 */}
      <div className="tsw-tab-strip">
        <div className="tsw-status-tabs" role="tablist" aria-label="母号状态筛选">
          {MOTHER_TABS.map((tab) => (
            <button
              key={tab.value || 'all'}
              type="button"
              role="tab"
              className="tsw-status-tab"
              data-active={status === tab.value || undefined}
              onClick={() => setStatus(tab.value)}
            >
              <span>{tab.label}</span>
              <span className="tsw-status-tab-count">{counts[tab.value] ?? 0}</span>
            </button>
          ))}
        </div>

        <Group gap={8}>
          <Button
            variant="default"
            size="xs"
            leftSection={<Icon name="download" size={13} />}
            loading={busy}
            onClick={() => void exportSelected()}
          >
            {selected.size ? `导出已选 (${selected.size})` : '导出母号'}
          </Button>
          <Button variant="default" size="xs" leftSection={<Icon name="upload" size={13} />} onClick={onOpenImport}>
            导入母号
          </Button>
          <Button
            size="xs"
            leftSection={<Icon name="play" size={12} />}
            loading={busy}
            disabled={allItems.length === 0}
            onClick={() => void runAllPending()}
          >
            一键运行全部
          </Button>
        </Group>
      </div>

      {/* 搜索与批量操作条 */}
      <div className="tsw-toolbar-card">
        <Group justify="space-between" align="center" wrap="wrap" gap="sm">
          <Group gap={8} wrap="wrap">
            <TextInput
              placeholder="搜索母号邮箱或空间名称"
              size="xs"
              w={260}
              leftSection={<Icon name="search" size={13} />}
              value={search}
              onChange={(e) => setSearch(e.currentTarget.value)}
            />
            {status || search ? (
              <Button
                variant="subtle"
                size="xs"
                onClick={() => {
                  setStatus('');
                  setSearch('');
                }}
              >
                重置筛选
              </Button>
            ) : null}
          </Group>

          <Group gap={8} wrap="wrap">
            {selected.size > 0 ? (
              <>
                <Button size="xs" loading={busy} leftSection={<Icon name="play" size={12} />} onClick={() => void batchRun('full')}>
                  运行已选 ({selected.size})
                </Button>
                <Button variant="default" size="xs" loading={busy} onClick={() => void batchRun('discover_only')}>
                  仅发现空间
                </Button>
                <Button
                  variant="light"
                  color="cinnabar"
                  size="xs"
                  loading={busy}
                  leftSection={<Icon name="trash" size={12} />}
                  onClick={() => void batchDelete()}
                >
                  删除 ({selected.size})
                </Button>
              </>
            ) : null}
            <Tooltip label="刷新母号池">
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

      {/* 吸顶表格卡片 + 底部固定分页 */}
      <div className="tsw-table-card">
        <div className="tsw-table-scroll">
          {pageItems.length > 0 ? (
            <Table highlightOnHover verticalSpacing={9} horizontalSpacing={14} miw={980}>
              <Table.Thead>
                <Table.Tr>
                  <Table.Th w={42}>
                    <Checkbox
                      checked={pageAllSelected}
                      indeterminate={pageSomeSelected}
                      onChange={togglePageAll}
                      aria-label="全选当前页母号"
                    />
                  </Table.Th>
                  <Table.Th>母号邮箱</Table.Th>
                  <Table.Th w={110}>安全 / 会话</Table.Th>
                  <Table.Th w={96}>状态</Table.Th>
                  <Table.Th miw={220}>已发现空间与席位</Table.Th>
                  <Table.Th>5 步流水线进度</Table.Th>
                  <Table.Th w={210} ta="right">
                    操作
                  </Table.Th>
                </Table.Tr>
              </Table.Thead>
              <Table.Tbody>
                {pageItems.map((m) => {
                  const meta = STATUS_META[m.status] ?? { label: m.status, colorVar: 'var(--tsw-muted)' };
                  return (
                    <Table.Tr key={m.id}>
                      <Table.Td>
                        <Checkbox
                          checked={selected.has(m.id)}
                          onChange={() => {
                            setSelected((prev) => {
                              const next = new Set(prev);
                              if (next.has(m.id)) next.delete(m.id);
                              else next.add(m.id);
                              return next;
                            });
                          }}
                          aria-label={`选择 ${m.email}`}
                        />
                      </Table.Td>
                      <Table.Td>
                        <Stack gap={2}>
                          <Text size="sm" fw={600} ff="monospace">
                            {m.email}
                          </Text>
                          {m.lastErrorMsg ? (
                            <Text size="xs" c="cinnabar">
                              {m.lastErrorMsg}
                            </Text>
                          ) : null}
                        </Stack>
                      </Table.Td>
                      <Table.Td>
                        <Group gap={5} wrap="nowrap">
                          <Badge size="xs" color={m.hasTotp ? 'bamboo' : 'gray'} variant="light">
                            {m.hasTotp ? '2FA' : '无2FA'}
                          </Badge>
                          {m.hasValidSession ? (
                            <Badge size="xs" color="celadon" variant="light">
                              有效会话
                            </Badge>
                          ) : null}
                        </Group>
                      </Table.Td>
                      <Table.Td>
                        <span className="tsw-status-dot" style={{ color: meta.colorVar }}>
                          {meta.label}
                        </span>
                      </Table.Td>
                      <Table.Td>
                        {m.workspaces && m.workspaces.length > 0 ? (
                          <Stack gap={4}>
                            {m.workspaces.map((ws) => {
                              const remaining =
                                ws.seatLimit != null && ws.seatUsed != null
                                  ? Math.max(0, ws.seatLimit - ws.seatUsed)
                                  : null;
                              return (
                                <Group
                                  key={ws.runId}
                                  gap={6}
                                  wrap="wrap"
                                  style={{ cursor: 'pointer' }}
                                  onClick={onJumpWorkbench}
                                  title="点击前往流水线工作台查看该空间子号详情"
                                >
                                  <Text size="xs" fw={600}>
                                    {ws.name}
                                  </Text>
                                  <Badge
                                    size="xs"
                                    color={ws.role === 'owner' ? 'bamboo' : 'gray'}
                                    variant="light"
                                  >
                                    {ws.role === 'owner' ? 'Owner' : ws.role}
                                  </Badge>
                                  {ws.seatLimit != null ? (
                                    <Text size="xs" ff="monospace" c="dimmed">
                                      席位 {ws.seatUsed ?? 0}/{ws.seatLimit}
                                      {remaining !== null ? (
                                        <span
                                          style={{
                                            color: remaining > 0 ? 'var(--tsw-primary)' : 'var(--tsw-cinnabar)',
                                            fontWeight: 600,
                                          }}
                                        >
                                          {` (余 ${remaining})`}
                                        </span>
                                      ) : null}
                                    </Text>
                                  ) : null}
                                  {ws.ownerCount > 0 ? (
                                    <Badge size="xs" color="azure" variant="light">
                                      已设 {ws.ownerCount} Owner
                                    </Badge>
                                  ) : null}
                                </Group>
                              );
                            })}
                          </Stack>
                        ) : (
                          <Text size="xs" c="dimmed">
                            未发现空间（点击「发现」或「运行」）
                          </Text>
                        )}
                      </Table.Td>
                      <Table.Td>
                        <MotherStepBar step={m.currentStep} status={m.status} compact />
                      </Table.Td>
                      <Table.Td>
                        <Group gap={4} justify="flex-end" wrap="nowrap">
                          {m.status !== 'running' ? (
                            <>
                              <Button
                                variant="default"
                                size="compact-xs"
                                loading={busy}
                                onClick={() => void runSingleMother(m.id, 'discover_only')}
                              >
                                发现
                              </Button>
                              <Button
                                variant="light"
                                size="compact-xs"
                                loading={busy}
                                onClick={() => void runSingleMother(m.id, 'full')}
                              >
                                {m.status === 'pending' ? '运行' : '续跑'}
                              </Button>
                            </>
                          ) : null}
                          <Button
                            variant="subtle"
                            size="compact-xs"
                            onClick={() => onOpenLogs({ title: `母号 ${m.email}`, motherId: m.id })}
                          >
                            日志
                          </Button>
                          <Button
                            variant="subtle"
                            size="compact-xs"
                            onClick={() =>
                              onEditMaterial({
                                kind: 'mother',
                                id: m.id,
                                email: m.email,
                                hasTotp: m.hasTotp,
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
                {loading ? '正在加载母号列表...' : '暂无符合条件的母号，点击右上角「导入母号」添加'}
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
