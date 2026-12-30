import {
  ActionIcon,
  Alert,
  Button,
  Checkbox,
  Group,
  Menu,
  Modal,
  Stack,
  Table,
  Text,
  TextInput,
} from '@mantine/core';
import { useEffect, useMemo, useState } from 'react';
import { api, downloadFile } from '../api';
import type { EditMaterialTarget } from '../components/EditMaterialModal';
import { Icon } from '../components/Icons';
import type { LogTarget } from '../components/LogDrawer';
import { MaterialCopyModal, type MaterialCopyTarget } from '../components/MaterialCopyModal';
import { PaginationFooter } from '../components/PaginationFooter';
import { Sub2StatusCell } from '../components/Sub2StatusCell';
import { copyToClipboard, fuzzyMatchAny } from '../shared/format';
import type { ChildAccountView } from '../types';

type ChildTab = 'all' | 'sub2_ready' | 'sub2_none' | 'sub2_authorizing' | 'sub2_failed' | 'owner';

const CHILD_TABS: { value: ChildTab; label: string }[] = [
  { value: 'all', label: '全部子号' },
  { value: 'sub2_ready', label: '已授权 Sub2' },
  { value: 'sub2_none', label: '未授权' },
  { value: 'sub2_authorizing', label: '授权中' },
  { value: 'sub2_failed', label: '授权失败' },
  { value: 'owner', label: '已成 Owner' },
];

const POOL_STATUS_LABEL: Record<string, { label: string; colorVar: string }> = {
  idle: { label: '独立/空闲', colorVar: 'var(--tsw-muted)' },
  assigned: { label: '空间入群中', colorVar: 'var(--tsw-text)' },
  owner: { label: '已成 Owner', colorVar: 'var(--tsw-bamboo-text)' },
  invalid: { label: '资料异常', colorVar: 'var(--tsw-cinnabar-text)' },
};

/**
 * 子号与 Sub2API 授权管理页（Obsidian / Zinc 极简黑白灰风格 + 100vh 固定底部分页）：
 * - 集中查看全部子号的归属母号/空间、入群角色、2FA/取件 URL 与 Sub2API OAuth 实时授权进度；
 * - 支持单号/批量发起纯协议 Codex OAuth 授权并加密存入 SQLite，也支持随时「重获 JSON」；
 * - 支持单号下载 Sub2 JSON、批量打包合并导出 `sub2api-data` v1 JSON，以及按导入原格式复制/导出账密。
 */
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
  const [items, setItems] = useState<ChildAccountView[]>([]);
  const [tab, setTab] = useState<ChildTab>('all');
  const [search, setSearch] = useState('');
  const [selected, setSelected] = useState<Set<string>>(new Set());

  const [loading, setLoading] = useState(false);
  const [busy, setBusy] = useState(false);
  const [stopping, setStopping] = useState(false);
  const [notice, setNotice] = useState<{ tone: 'teal' | 'red' | 'gray'; text: string } | null>(null);
  const [copiedKey, setCopiedKey] = useState<string | null>(null);
  const [confirmBatchIds, setConfirmBatchIds] = useState<string[] | null>(null);
  const [copyModalTarget, setCopyModalTarget] = useState<MaterialCopyTarget | null>(null);

  const [page, setPage] = useState(1);
  const [pageSize, setPageSize] = useState(20);

  async function load() {
    setLoading(true);
    try {
      const data = await api.listChildren({});
      setItems(data);
    } catch (err) {
      setNotice({ tone: 'red', text: err instanceof Error ? err.message : '读取子号列表失败' });
    } finally {
      setLoading(false);
    }
  }

  useEffect(() => {
    void load();
  }, [revision]);

  useEffect(() => {
    const valid = new Set(items.map((i) => i.id));
    setSelected((prev) => {
      if (!prev.size) return prev;
      const next = new Set<string>();
      for (const id of prev) {
        if (valid.has(id)) next.add(id);
      }
      return next.size === prev.size ? prev : next;
    });
  }, [items]);

  useEffect(() => {
    setPage(1);
  }, [tab, search]);

  function matchesTab(c: ChildAccountView, t: ChildTab): boolean {
    switch (t) {
      case 'all':
        return true;
      case 'sub2_ready':
        return c.hasSub2Json || c.sub2Status === 'ready';
      case 'sub2_none':
        return !c.hasSub2Json && c.sub2Status === 'none';
      case 'sub2_authorizing':
        return c.sub2Status === 'authorizing';
      case 'sub2_failed':
        return c.sub2Status === 'failed';
      case 'owner':
        return c.poolStatus === 'owner';
      default:
        return true;
    }
  }

  const tabCounts = useMemo(() => {
    const counts: Record<ChildTab, number> = {
      all: items.length,
      sub2_ready: 0,
      sub2_none: 0,
      sub2_authorizing: 0,
      sub2_failed: 0,
      owner: 0,
    };
    for (const c of items) {
      for (const t of CHILD_TABS) {
        if (t.value !== 'all' && matchesTab(c, t.value)) {
          counts[t.value] += 1;
        }
      }
    }
    return counts;
  }, [items]);

  const filtered = useMemo(() => {
    const q = search.trim();
    return items.filter((c) => {
      if (!matchesTab(c, tab)) return false;
      if (!q) return true;
      return fuzzyMatchAny(q, [c.email, c.motherEmail, c.workspaceName, c.sub2WorkspaceId]);
    });
  }, [items, tab, search]);

  const totalPages = Math.max(1, Math.ceil(filtered.length / pageSize));
  const safePage = Math.min(page, totalPages);
  const pageItems = useMemo(() => {
    const start = (safePage - 1) * pageSize;
    return filtered.slice(start, start + pageSize);
  }, [filtered, safePage, pageSize]);

  const pageAllSelected = pageItems.length > 0 && pageItems.every((c) => selected.has(c.id));
  const pageSomeSelected = pageItems.some((c) => selected.has(c.id)) && !pageAllSelected;

  const readySelectedOrFilteredIds = useMemo(() => {
    const pool = selected.size > 0 ? items.filter((c) => selected.has(c.id)) : filtered;
    return pool.filter((c) => c.hasSub2Json).map((c) => c.id);
  }, [items, filtered, selected]);

  function togglePageAll() {
    setSelected((prev) => {
      const next = new Set(prev);
      if (pageAllSelected) {
        for (const c of pageItems) next.delete(c.id);
      } else {
        for (const c of pageItems) next.add(c.id);
      }
      return next;
    });
  }

  function requestBatchAuthorize() {
    const targetIds =
      selected.size > 0
        ? Array.from(selected).filter((id) => {
            const found = items.find((item) => item.id === id);
            return found ? found.sub2Status !== 'authorizing' : true;
          })
        : filtered.filter((c) => c.sub2Status !== 'authorizing').map((c) => c.id);
    if (!targetIds.length) {
      setNotice({ tone: 'gray', text: '当前没有可发起 Sub2 授权的子号' });
      return;
    }
    // 未主动勾选且目标超过 1 个时，先弹确认窗防止误点触发全池批量授权
    if (selected.size === 0 && targetIds.length > 1) {
      setConfirmBatchIds(targetIds);
      return;
    }
    void handleBatchAuthorize(targetIds);
  }

  async function handleBatchAuthorize(explicitIds: string[]) {
    if (!explicitIds.length) {
      setNotice({ tone: 'gray', text: '当前没有可发起 Sub2 授权的子号' });
      return;
    }
    setBusy(true);
    setNotice(null);
    try {
      const res = await api.authorizeChildrenSub2({ childIds: explicitIds });
      setNotice({
        tone: 'teal',
        text: `已启动 ${res.startedIds.length} 个子号的纯协议 Sub2API OAuth 授权（并发执行中，进度与日志实时推送）${res.skippedIds.length ? ` · 已跳过 ${res.skippedIds.length} 个正在授权中的子号` : ''}`,
      });
      await load();
    } catch (err) {
      setNotice({ tone: 'red', text: err instanceof Error ? err.message : '启动 Sub2 授权失败' });
    } finally {
      setBusy(false);
    }
  }

  async function handleStopSub2() {
    setStopping(true);
    setNotice(null);
    try {
      const res = await api.stopChildrenSub2();
      setNotice({
        tone: 'gray',
        text: `已停止 Sub2 授权任务（已释放 ${res.stopped} 个进行中/排队中的子号状态）`,
      });
      await load();
    } catch (err) {
      setNotice({ tone: 'red', text: err instanceof Error ? err.message : '停止 Sub2 授权失败' });
    } finally {
      setStopping(false);
    }
  }

  async function handleDownloadSingleSub2(c: ChildAccountView) {
    setNotice(null);
    try {
      const safeEmail = c.email.replace(/[^a-zA-Z0-9@._+-]/g, '_');
      await downloadFile(
        `/children/${encodeURIComponent(c.id)}/sub2.json`,
        `${safeEmail}-sub2api-import-oauth.json`,
      );
    } catch (err) {
      setNotice({ tone: 'red', text: err instanceof Error ? err.message : '导出 Sub2 JSON 失败' });
    }
  }

  async function handleExportBatchSub2() {
    if (!readySelectedOrFilteredIds.length) {
      setNotice({ tone: 'gray', text: '请先对子号完成 Sub2 授权后再打包导出 JSON' });
      return;
    }
    setBusy(true);
    setNotice(null);
    try {
      await downloadFile(
        '/children/sub2/export',
        `sub2api-import-oauth-${readySelectedOrFilteredIds.length}-accounts.json`,
        {
          method: 'POST',
          body: JSON.stringify({ childIds: readySelectedOrFilteredIds }),
        },
      );
    } catch (err) {
      setNotice({ tone: 'red', text: err instanceof Error ? err.message : '批量导出 Sub2 JSON 失败' });
    } finally {
      setBusy(false);
    }
  }

  async function handleExportMaterials(format: 'txt' | 'emails', onlySelected: boolean) {
    const ids = onlySelected ? Array.from(selected) : filtered.map((c) => c.id);
    if (!ids.length) {
      setNotice({ tone: 'gray', text: '当前没有可导出的子号' });
      return;
    }
    setBusy(true);
    setNotice(null);
    try {
      await downloadFile(
        '/children/export',
        format === 'emails' ? 'children-emails.txt' : 'children-accounts.txt',
        {
          method: 'POST',
          body: JSON.stringify({ ids, format }),
        },
      );
    } catch (err) {
      setNotice({ tone: 'red', text: err instanceof Error ? err.message : '导出账密失败' });
    } finally {
      setBusy(false);
    }
  }

  async function handleCopySingleMaterial(c: ChildAccountView) {
    setNotice(null);
    try {
      const res = await api.getChildMaterialLine(c.id);
      const ok = await copyToClipboard(res.line);
      if (ok) {
        setCopiedKey(`mat-${c.id}`);
        setNotice({ tone: 'teal', text: `已复制 ${res.email} 的导入原格式账密到剪贴板` });
        window.setTimeout(() => setCopiedKey(null), 1600);
      } else {
        // 异步拉取后若浏览器拒绝静默写入剪贴板，弹出原格式账密一键复制窗口
        setCopyModalTarget({ childId: c.id, email: res.email, line: res.line });
      }
    } catch (err) {
      setNotice({ tone: 'red', text: err instanceof Error ? err.message : '读取原格式账密失败' });
    }
  }

  async function handleDownloadSingleMaterial(c: ChildAccountView) {
    setNotice(null);
    try {
      const safeEmail = c.email.replace(/[^a-zA-Z0-9@._+-]/g, '_');
      await downloadFile(
        `/children/${encodeURIComponent(c.id)}/material.txt`,
        `${safeEmail}-account.txt`,
      );
    } catch (err) {
      setNotice({ tone: 'red', text: err instanceof Error ? err.message : '下载原格式账密失败' });
    }
  }

  async function handleBatchDelete() {
    if (!selected.size) return;
    if (!window.confirm(`确定删除已勾选的 ${selected.size} 个子号及其已保存的 Sub2 JSON？`)) {
      return;
    }
    setBusy(true);
    setNotice(null);
    try {
      await api.deleteChildren(Array.from(selected));
      setSelected(new Set());
      await load();
    } catch (err) {
      setNotice({ tone: 'red', text: err instanceof Error ? err.message : '删除子号失败' });
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="tsw-page-fill">
      {/* 统一建筑页眉 */}
      <div className="tsw-page-header">
        <div>
          <h1 className="tsw-page-title">子号与 Sub2 授权</h1>
          <p className="tsw-page-subtitle">
            纯协议 Codex OAuth 授权入库 · 支持实时进度与日志追踪、单号/批量导出 Sub2API JSON 与原格式账密
          </p>
        </div>

        <Group gap={6}>
          <Menu shadow="md" width={230} position="bottom-end">
            <Menu.Target>
              <button
                type="button"
                className="tsw-ghost-action"
                style={{ height: 29, padding: '0 10px' }}
                disabled={busy}
              >
                <Icon name="download" size={13} />
                <span>导出账密</span>
                <Icon name="chevron-down" size={12} />
              </button>
            </Menu.Target>
            <Menu.Dropdown>
              <Menu.Label>按导入原格式导出 (账号----密码----2FA----取件URL)</Menu.Label>
              <Menu.Item onClick={() => void handleExportMaterials('txt', false)}>
                导出当前筛选子号账密 ({filtered.length})
              </Menu.Item>
              {selected.size > 0 ? (
                <Menu.Item onClick={() => void handleExportMaterials('txt', true)}>
                  仅导出已选子号账密 ({selected.size})
                </Menu.Item>
              ) : null}
              <Menu.Divider />
              <Menu.Item onClick={() => void handleExportMaterials('emails', false)}>
                仅导出筛选邮箱列表 (TXT)
              </Menu.Item>
            </Menu.Dropdown>
          </Menu>

          <button
            type="button"
            className="tsw-soft-action"
            style={{ height: 29, padding: '0 10px' }}
            disabled={readySelectedOrFilteredIds.length === 0 || busy}
            onClick={() => void handleExportBatchSub2()}
          >
            <Icon name="download" size={13} />
            <span>打包导出 Sub2 JSON ({readySelectedOrFilteredIds.length})</span>
          </button>

          {tabCounts.sub2_authorizing > 0 ? (
            <Button
              size="xs"
              color="red"
              variant="light"
              leftSection={<Icon name="stop" size={12} />}
              loading={stopping}
              onClick={() => void handleStopSub2()}
            >
              停止授权 ({tabCounts.sub2_authorizing})
            </Button>
          ) : null}

          <Button
            size="xs"
            leftSection={<Icon name="spark" size={13} />}
            loading={busy}
            disabled={filtered.length === 0}
            onClick={requestBatchAuthorize}
          >
            {selected.size > 0 ? `批量授权 Sub2 (${selected.size})` : '批量授权 Sub2'}
          </Button>
        </Group>
      </div>

      {/* 极简下划线状态标签条 */}
      <div className="tsw-tab-strip">
        <div className="tsw-status-tabs" role="tablist" aria-label="子号 Sub2 授权筛选">
          {CHILD_TABS.map((t) => (
            <button
              key={t.value}
              type="button"
              role="tab"
              className="tsw-status-tab"
              data-active={tab === t.value || undefined}
              onClick={() => setTab(t.value)}
            >
              <span>{t.label}</span>
              <span className="tsw-status-tab-count">{tabCounts[t.value] ?? 0}</span>
            </button>
          ))}
        </div>
      </div>

      {/* 极简无框工具行 */}
      <div className="tsw-toolbar-row">
        <Group gap={8} wrap="wrap">
          <TextInput
            placeholder="模糊搜索子号邮箱 / 归属母号 / 空间名称..."
            size="xs"
            w={300}
            leftSection={<Icon name="search" size={13} />}
            rightSection={
              search ? (
                <ActionIcon
                  size="xs"
                  variant="subtle"
                  color="gray"
                  aria-label="清空搜索"
                  onClick={() => setSearch('')}
                >
                  <Icon name="x" size={12} />
                </ActionIcon>
              ) : null
            }
            value={search}
            onChange={(e) => setSearch(e.currentTarget.value)}
          />
          <ActionIcon
            variant="default"
            size={29}
            loading={loading}
            title="刷新子号与授权状态"
            aria-label="刷新子号与授权状态"
            onClick={() => void load()}
          >
            <Icon name="refresh" size={13} />
          </ActionIcon>
        </Group>

        <Group gap={6} wrap="wrap">
          <button
            type="button"
            className="tsw-ghost-action"
            style={{ height: 29, padding: '0 10px' }}
            onClick={onOpenImport}
          >
            <Icon name="upload" size={13} />
            <span>导入子号</span>
          </button>
          {selected.size > 0 ? (
            <button
              type="button"
              className="tsw-ghost-action"
              style={{ height: 29, padding: '0 10px', color: 'var(--tsw-cinnabar-text)' }}
              disabled={busy}
              onClick={() => void handleBatchDelete()}
            >
              <Icon name="trash" size={13} />
              <span>删除已选 ({selected.size})</span>
            </button>
          ) : null}
        </Group>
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

      {/* 主表格卡片 + 底部永久固定分页 */}
      <div className="tsw-table-card">
        <div className="tsw-table-scroll">
          {pageItems.length > 0 ? (
            <Table highlightOnHover verticalSpacing={10} horizontalSpacing={12}>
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
                  <Table.Th>子号邮箱 / 凭据</Table.Th>
                  <Table.Th>归属母号 / 空间</Table.Th>
                  <Table.Th w={110}>入群状态</Table.Th>
                  <Table.Th w={210}>Sub2 JSON 授权与实时进度</Table.Th>
                  <Table.Th ta="right">操作</Table.Th>
                </Table.Tr>
              </Table.Thead>
              <Table.Tbody>
                {pageItems.map((c) => {
                  const poolMeta = POOL_STATUS_LABEL[c.poolStatus] ?? {
                    label: c.poolStatus,
                    colorVar: 'var(--tsw-muted)',
                  };
                  const isAuthorizing = c.sub2Status === 'authorizing';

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
                        <Stack gap={2}>
                          <button
                            type="button"
                            className="tsw-email-copy-btn"
                            style={{ justifyContent: 'flex-start' }}
                            title={`点击复制 ${c.email}`}
                            onClick={() => {
                              void copyToClipboard(c.email).then((ok) => {
                                if (ok) {
                                  setCopiedKey(`email-${c.id}`);
                                  window.setTimeout(() => setCopiedKey(null), 1200);
                                }
                              });
                            }}
                          >
                            <span className="tsw-email-full">{c.email}</span>
                            <Icon name={copiedKey === `email-${c.id}` ? 'check' : 'copy'} size={12} />
                          </button>
                          <span className="tsw-meta-line" style={{ justifyContent: 'flex-start' }}>
                            <span>{c.hasTotp ? '2FA' : '无 2FA'}</span>
                            <span className="tsw-meta-sep">·</span>
                            <span>{c.hasPickupUrl ? '取件 URL (邮箱OTP)' : '密码登录'}</span>
                            <span className="tsw-meta-sep">·</span>
                            {c.hasValidSession ? (
                              <span
                                style={{
                                  display: 'inline-flex',
                                  alignItems: 'center',
                                  gap: 4,
                                  color: 'var(--tsw-bamboo-text)',
                                }}
                              >
                                <span className="tsw-micro-dot" data-tone="ok" />
                                会话有效
                              </span>
                            ) : (
                              <span>待登录</span>
                            )}
                          </span>
                        </Stack>
                      </Table.Td>

                      <Table.Td>
                        {c.workspaceName || c.motherEmail ? (
                          <Stack gap={2}>
                            <Text size="xs" fw={500}>
                              {c.workspaceName || '未命名空间'}
                            </Text>
                            {c.motherEmail ? (
                              <Text size="xs" c="dimmed" ff="monospace">
                                {c.motherEmail}
                              </Text>
                            ) : null}
                          </Stack>
                        ) : (
                          <Text size="xs" c="dimmed">
                            独立账号（未绑定母号）
                          </Text>
                        )}
                      </Table.Td>

                      <Table.Td>
                        <span className="tsw-status-dot" style={{ color: poolMeta.colorVar }}>
                          {poolMeta.label}
                        </span>
                      </Table.Td>

                      <Table.Td>
                        <Sub2StatusCell
                          status={c.sub2Status}
                          step={c.sub2Step}
                          hasJson={c.hasSub2Json}
                          expiresAt={c.sub2ExpiresAt}
                          updatedAt={c.sub2UpdatedAt}
                          workspaceId={c.sub2WorkspaceId}
                          error={c.sub2Error}
                        />
                      </Table.Td>

                      <Table.Td>
                        <Group gap={3} justify="flex-end" wrap="nowrap">
                          <button
                            type="button"
                            className={c.hasSub2Json ? 'tsw-ghost-action' : 'tsw-soft-action'}
                            disabled={isAuthorizing || busy}
                            title={
                              c.hasSub2Json
                                ? '重新执行 Codex OAuth 授权并刷新数据库中的 Sub2API JSON'
                                : '执行纯协议 Codex OAuth 授权获取 Sub2API JSON 并存入数据库'
                            }
                            onClick={() => void handleBatchAuthorize([c.id])}
                          >
                            {isAuthorizing ? '授权中...' : c.hasSub2Json ? '重获 JSON' : '授权 Sub2'}
                          </button>

                          {c.hasSub2Json ? (
                            <button
                              type="button"
                              className="tsw-soft-action"
                              title="下载该子号 Sub2API JSON 文件"
                              onClick={() => void handleDownloadSingleSub2(c)}
                            >
                              导出 JSON
                            </button>
                          ) : null}

                          <button
                            type="button"
                            className="tsw-ghost-action"
                            title="复制导入原格式：账号----密码----2FA----取件URL"
                            onClick={() => void handleCopySingleMaterial(c)}
                          >
                            {copiedKey === `mat-${c.id}` ? '已复制' : '复制账密'}
                          </button>

                          <button
                            type="button"
                            className="tsw-ghost-action"
                            title="下载导入原格式 TXT 文件"
                            onClick={() => void handleDownloadSingleMaterial(c)}
                          >
                            下载账密
                          </button>

                          <button
                            type="button"
                            className="tsw-ghost-action"
                            title="查看该子号实时终端日志（含入群与 Sub2 授权步骤）"
                            onClick={() =>
                              onOpenLogs(
                                c.runId
                                  ? { title: `子号 ${c.email}`, runId: c.runId, childId: c.id }
                                  : { title: `子号 ${c.email}`, childId: c.id },
                              )
                            }
                          >
                            日志
                          </button>

                          <button
                            type="button"
                            className="tsw-ghost-action"
                            title="修正该子号密码、2FA 或取件 URL"
                            onClick={() =>
                              onEditMaterial({
                                kind: 'child',
                                id: c.id,
                                email: c.email,
                                hasTotp: c.hasTotp,
                                hasPickupUrl: c.hasPickupUrl,
                              })
                            }
                          >
                            修正
                          </button>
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
                <Icon name="children" size={20} />
              </div>
              <Text fw={500} size="sm">
                {items.length === 0 ? '暂无子号记录' : '当前筛选条件下暂无匹配子号'}
              </Text>
              <Text size="xs" c="dimmed">
                在母号管理页点击「邀请」导入的子号会自动归档于此，也可直接点击「导入子号」单独授权导出 Sub2API JSON。
              </Text>
              {items.length === 0 ? (
                <Button size="xs" mt={4} leftSection={<Icon name="upload" size={13} />} onClick={onOpenImport}>
                  导入子号
                </Button>
              ) : null}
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
          onPageSizeChange={(n) => {
            setPageSize(n);
            setPage(1);
          }}
        />
      </div>

      {/* 未勾选时全量批量授权防误触确认弹窗 */}
      <Modal
        opened={confirmBatchIds !== null}
        onClose={() => setConfirmBatchIds(null)}
        title="确认批量发起 Sub2API OAuth 授权"
        size="sm"
        centered
      >
        <Stack gap="sm">
          <Text size="sm">
            您未勾选特定子号，即将对当前筛选范围内的{' '}
            <Text component="span" fw={600} ff="monospace">
              {confirmBatchIds?.length ?? 0}
            </Text>{' '}
            个子号依次并发执行纯协议 Codex OAuth 授权。
          </Text>
          <Text size="xs" c="dimmed">
            每个子号会分配独立动态代理，进度与日志实时推送；执行期间可随时点击顶部「停止授权」中断剩余队列。如只需授权部分子号，请先勾选对应行或点击单行「授权 Sub2」。
          </Text>
          <Group justify="flex-end" gap={8} mt={4}>
            <Button size="xs" variant="default" onClick={() => setConfirmBatchIds(null)}>
              取消
            </Button>
            <Button
              size="xs"
              leftSection={<Icon name="spark" size={13} />}
              onClick={() => {
                const ids = confirmBatchIds ?? [];
                setConfirmBatchIds(null);
                void handleBatchAuthorize(ids);
              }}
            >
              确认启动 ({confirmBatchIds?.length ?? 0} 个)
            </Button>
          </Group>
        </Stack>
      </Modal>

      {/* 原格式账密兜底复制/下载弹窗 */}
      <MaterialCopyModal target={copyModalTarget} onClose={() => setCopyModalTarget(null)} />
    </div>
  );
}
