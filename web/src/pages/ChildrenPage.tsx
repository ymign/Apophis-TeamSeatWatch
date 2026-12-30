import {
  ActionIcon,
  Alert,
  Button,
  Checkbox,
  Group,
  Menu,
  Modal,
  Select,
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
import { Sub2JsonPreviewModal } from '../components/Sub2JsonPreviewModal';
import { Sub2StatusCell } from '../components/Sub2StatusCell';
import { pushToast } from '../components/ToastHost';
import {
  copyToClipboard,
  formatShortTime,
  fuzzyMatchAny,
  getSub2ExpiryState,
  HEALTH_STATUS_META,
  isRecoverableSub2Error,
  SUB2_ERROR_CATEGORY_META,
} from '../shared/format';
import type { ChildAccountView, Sub2AuthMode } from '../types';

type ChildTab =
  | 'all'
  | 'sub2_ready'
  | 'sub2_expiring'
  | 'sub2_none'
  | 'sub2_authorizing'
  | 'sub2_failed'
  | 'health_warn'
  | 'owner';

const CHILD_TABS: { value: ChildTab; label: string }[] = [
  { value: 'all', label: '全部子号' },
  { value: 'sub2_ready', label: '已授权 Sub2' },
  { value: 'sub2_expiring', label: '临期/过期' },
  { value: 'sub2_none', label: '未授权' },
  { value: 'sub2_authorizing', label: '授权中' },
  { value: 'sub2_failed', label: '授权失败' },
  { value: 'health_warn', label: '存活异常' },
  { value: 'owner', label: '已成 Owner' },
];

const POOL_STATUS_LABEL: Record<string, { label: string; colorVar: string }> = {
  idle: { label: '独立/空闲', colorVar: 'var(--tsw-muted)' },
  assigned: { label: '空间入群中', colorVar: 'var(--tsw-text)' },
  owner: { label: '已成 Owner', colorVar: 'var(--tsw-bamboo-text)' },
  invalid: { label: '资料异常', colorVar: 'var(--tsw-cinnabar-text)' },
};

const ERROR_CATEGORY_OPTIONS = [
  { value: 'all', label: '全部失败原因' },
  { value: 'recoverable', label: '仅可恢复失败 (网络/接码/OAuth)' },
  { value: 'proxy_network', label: '网络 / 代理超时' },
  { value: 'email_otp', label: '邮箱接码超时' },
  { value: 'oauth_failed', label: 'OAuth 流程异常' },
  { value: 'phone_required', label: '需手机验证 (不可自动恢复)' },
  { value: 'invalid_credentials', label: '凭据 / 2FA 错误' },
  { value: 'account_banned', label: '账号封禁 / 受限' },
];

/**
 * 子号与 Sub2API 授权运维工作台（Obsidian / Zinc 极简黑白灰风格 + 100vh 固定底部分页）：
 * - 支持纯协议 Codex OAuth 首次授权、refresh_token 秒级轻量续期与临期一键批量续期；
 * - 支持按归属母号/空间下拉筛选、按失败诊断原因归类筛选与「仅重试可恢复失败」；
 * - 支持子号批量存活性/封号/掉车体检、行内备注、一键直推 Sub2API 与原格式账密导出。
 */
export function ChildrenPage({
  revision,
  initialTab,
  initialTabSeq,
  onOpenImport,
  onOpenLogs,
  onEditMaterial,
}: {
  revision: number;
  initialTab?: string | undefined;
  initialTabSeq?: number | undefined;
  onOpenImport: () => void;
  onOpenLogs: (target: LogTarget) => void;
  onEditMaterial: (target: EditMaterialTarget) => void;
}) {
  const [items, setItems] = useState<ChildAccountView[]>([]);
  const [tab, setTab] = useState<ChildTab>('all');
  const [search, setSearch] = useState('');
  const [workspaceFilter, setWorkspaceFilter] = useState<string>('all');
  const [errorCategoryFilter, setErrorCategoryFilter] = useState<string>('all');
  const [selected, setSelected] = useState<Set<string>>(new Set());

  const [loading, setLoading] = useState(false);
  const [busy, setBusy] = useState(false);
  const [stopping, setStopping] = useState(false);
  const [pushing, setPushing] = useState(false);
  const [healthActiveCount, setHealthActiveCount] = useState(0);
  const [stoppingHealth, setStoppingHealth] = useState(false);

  const [errorBanner, setErrorBanner] = useState<string | null>(null);
  const [copiedKey, setCopiedKey] = useState<string | null>(null);
  const [confirmBatch, setConfirmBatch] = useState<{
    kind: 'sub2' | 'health';
    ids: string[];
    mode?: Sub2AuthMode;
  } | null>(null);
  const [copyModalTarget, setCopyModalTarget] = useState<MaterialCopyTarget | null>(null);
  const [previewChildId, setPreviewChildId] = useState<string | null>(null);
  const [evictTarget, setEvictTarget] = useState<ChildAccountView | null>(null);
  const [evictingId, setEvictingId] = useState<string | null>(null);

  const [editingRemarkId, setEditingRemarkId] = useState<string | null>(null);
  const [remarkDraft, setRemarkDraft] = useState('');
  const [savingRemarkId, setSavingRemarkId] = useState<string | null>(null);

  const [page, setPage] = useState(1);
  const [pageSize, setPageSize] = useState(20);

  useEffect(() => {
    if (!initialTab) return;
    if (CHILD_TABS.some((t) => t.value === initialTab)) {
      setTab(initialTab as ChildTab);
      setPage(1);
    }
  }, [initialTab, initialTabSeq]);

  async function load() {
    setLoading(true);
    try {
      const [data, healthSt] = await Promise.all([
        api.listChildren({}),
        api.getChildrenHealthStatus().catch(() => ({ activeCount: 0 })),
      ]);
      setItems(data);
      setHealthActiveCount(healthSt.activeCount);
    } catch (err) {
      setErrorBanner(err instanceof Error ? err.message : '读取子号列表失败');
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
  }, [tab, search, workspaceFilter, errorCategoryFilter]);

  function matchesTab(c: ChildAccountView, t: ChildTab): boolean {
    switch (t) {
      case 'all':
        return true;
      case 'sub2_ready':
        return c.hasSub2Json || c.sub2Status === 'ready';
      case 'sub2_expiring': {
        if (!c.hasSub2Json) return false;
        const exp = getSub2ExpiryState(c.sub2ExpiresAt, 48);
        return exp === 'expiring' || exp === 'expired';
      }
      case 'sub2_none':
        return !c.hasSub2Json && c.sub2Status === 'none';
      case 'sub2_authorizing':
        return c.sub2Status === 'authorizing';
      case 'sub2_failed':
        return c.sub2Status === 'failed';
      case 'health_warn':
        return ['dropped_free', 'banned', 'phone_required', 'invalid_cred'].includes(
          c.healthStatus,
        );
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
      sub2_expiring: 0,
      sub2_none: 0,
      sub2_authorizing: 0,
      sub2_failed: 0,
      health_warn: 0,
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

  // 按归属母号/空间自动构建筛选下拉选项
  const workspaceOptions = useMemo(() => {
    const map = new Map<string, { label: string; count: number }>();
    let unattached = 0;
    for (const c of items) {
      if (!c.motherEmail && !c.workspaceName) {
        unattached += 1;
        continue;
      }
      const key = `${c.motherEmail ?? ''}||${c.workspaceName ?? ''}`;
      const existing = map.get(key);
      if (existing) {
        existing.count += 1;
      } else {
        const ws = c.workspaceName || '未命名空间';
        const mom = c.motherEmail ? c.motherEmail.split('@')[0] : '';
        map.set(key, { label: mom ? `${ws} · ${mom}` : ws, count: 1 });
      }
    }
    const opts = [{ value: 'all', label: '全部归属母号/空间' }];
    if (unattached > 0) {
      opts.push({ value: '__none__', label: `独立账号 (${unattached})` });
    }
    for (const [key, val] of map.entries()) {
      opts.push({ value: key, label: `${val.label} (${val.count})` });
    }
    return opts;
  }, [items]);

  const filtered = useMemo(() => {
    const q = search.trim();
    return items.filter((c) => {
      if (!matchesTab(c, tab)) return false;
      if (workspaceFilter !== 'all') {
        if (workspaceFilter === '__none__') {
          if (c.motherEmail || c.workspaceName) return false;
        } else {
          const key = `${c.motherEmail ?? ''}||${c.workspaceName ?? ''}`;
          if (key !== workspaceFilter) return false;
        }
      }
      if (errorCategoryFilter !== 'all') {
        if (c.sub2Status !== 'failed') return false;
        if (errorCategoryFilter === 'recoverable') {
          if (!isRecoverableSub2Error(c.sub2ErrorCode)) return false;
        } else if ((c.sub2ErrorCode || 'oauth_failed') !== errorCategoryFilter) {
          return false;
        }
      }
      if (!q) return true;
      return fuzzyMatchAny(q, [
        c.email,
        c.remark,
        c.motherEmail,
        c.workspaceName,
        c.sub2WorkspaceId,
      ]);
    });
  }, [items, tab, workspaceFilter, errorCategoryFilter, search]);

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

  const recoverableFailedIds = useMemo(
    () =>
      filtered
        .filter((c) => c.sub2Status === 'failed' && isRecoverableSub2Error(c.sub2ErrorCode))
        .map((c) => c.id),
    [filtered],
  );

  const expiringIds = useMemo(
    () =>
      items
        .filter((c) => {
          if (!c.hasSub2Json || c.sub2Status === 'authorizing') return false;
          const st = getSub2ExpiryState(c.sub2ExpiresAt, 48);
          return st === 'expiring' || st === 'expired';
        })
        .map((c) => c.id),
    [items],
  );

  const abnormalIds = useMemo(
    () =>
      items
        .filter((c) =>
          ['dropped_free', 'banned', 'phone_required', 'invalid_cred'].includes(c.healthStatus),
        )
        .map((c) => c.id),
    [items],
  );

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

  function requestBatchAuthorize(mode: Sub2AuthMode = 'auto') {
    const targetIds =
      selected.size > 0
        ? Array.from(selected).filter((id) => {
            const found = items.find((item) => item.id === id);
            return found ? found.sub2Status !== 'authorizing' : true;
          })
        : filtered.filter((c) => c.sub2Status !== 'authorizing').map((c) => c.id);
    if (!targetIds.length) {
      pushToast('info', '当前没有可发起 Sub2 授权的子号');
      return;
    }
    if (selected.size === 0 && targetIds.length > 1) {
      setConfirmBatch({ kind: 'sub2', ids: targetIds, mode });
      return;
    }
    void handleBatchAuthorize(targetIds, mode);
  }

  async function handleBatchAuthorize(explicitIds: string[], mode: Sub2AuthMode = 'auto') {
    if (!explicitIds.length) {
      pushToast('info', '当前没有可发起 Sub2 授权的子号');
      return;
    }
    setBusy(true);
    setErrorBanner(null);
    try {
      const res = await api.authorizeChildrenSub2({ childIds: explicitIds, mode });
      const modeTip =
        mode === 'full'
          ? '完整重登 + PKCE'
          : mode === 'refresh_only'
            ? '仅轻量续期'
            : '优先 refresh_token 秒级续期，失效自动回退 PKCE';
      pushToast(
        'ok',
        `已启动 ${res.startedIds.length} 个子号的纯协议 Sub2API 授权（${modeTip}）${res.skippedIds.length ? ` · 跳过 ${res.skippedIds.length} 个进行中` : ''}`,
      );
      await load();
    } catch (err) {
      setErrorBanner(err instanceof Error ? err.message : '启动 Sub2 授权失败');
    } finally {
      setBusy(false);
    }
  }

  async function handleStopSub2() {
    setStopping(true);
    setErrorBanner(null);
    try {
      const res = await api.stopChildrenSub2();
      pushToast('info', `已停止 Sub2 授权任务（已释放 ${res.stopped} 个进行中/排队中的子号）`);
      await load();
    } catch (err) {
      setErrorBanner(err instanceof Error ? err.message : '停止 Sub2 授权失败');
    } finally {
      setStopping(false);
    }
  }

  function requestBatchHealthCheck() {
    const targetIds = selected.size > 0 ? Array.from(selected) : filtered.map((c) => c.id);
    if (!targetIds.length) {
      pushToast('info', '当前没有可体检的子号');
      return;
    }
    if (selected.size === 0 && targetIds.length > 1) {
      setConfirmBatch({ kind: 'health', ids: targetIds });
      return;
    }
    void handleHealthCheck(targetIds);
  }

  async function handleHealthCheck(targetIds: string[]) {
    if (!targetIds.length) return;
    setBusy(true);
    setErrorBanner(null);
    try {
      const res = await api.checkChildrenHealth(targetIds);
      pushToast('ok', `已启动 ${res.startedIds.length} 个子号的存活性 / Team 在岗 / 封号状态体检`);
      await load();
    } catch (err) {
      setErrorBanner(err instanceof Error ? err.message : '启动批量体检失败');
    } finally {
      setBusy(false);
    }
  }

  async function handleStopHealth() {
    setStoppingHealth(true);
    setErrorBanner(null);
    try {
      await api.stopChildrenHealth();
      pushToast('info', '已停止剩余子号存活性体检队列');
      await load();
    } catch (err) {
      setErrorBanner(err instanceof Error ? err.message : '停止体检失败');
    } finally {
      setStoppingHealth(false);
    }
  }

  async function handleDownloadSingleSub2(c: ChildAccountView) {
    setErrorBanner(null);
    try {
      const safeEmail = c.email.replace(/[^a-zA-Z0-9@._+-]/g, '_');
      await downloadFile(
        `/children/${encodeURIComponent(c.id)}/sub2.json`,
        `${safeEmail}-sub2api-import-oauth.json`,
      );
      pushToast('ok', `已开始下载 ${c.email} 的 Sub2API JSON`);
    } catch (err) {
      setErrorBanner(err instanceof Error ? err.message : '导出 Sub2 JSON 失败');
    }
  }

  async function handleExportBatchSub2() {
    if (!readySelectedOrFilteredIds.length) {
      pushToast('info', '请先对子号完成 Sub2 授权后再打包导出 JSON');
      return;
    }
    setBusy(true);
    setErrorBanner(null);
    try {
      await downloadFile(
        '/children/sub2/export',
        `sub2api-import-oauth-${readySelectedOrFilteredIds.length}-accounts.json`,
        {
          method: 'POST',
          body: JSON.stringify({ childIds: readySelectedOrFilteredIds }),
        },
      );
      pushToast('ok', `已打包导出 ${readySelectedOrFilteredIds.length} 个子号的 Sub2API JSON`);
    } catch (err) {
      setErrorBanner(err instanceof Error ? err.message : '批量导出 Sub2 JSON 失败');
    } finally {
      setBusy(false);
    }
  }

  async function handlePushSub2() {
    if (!readySelectedOrFilteredIds.length) {
      pushToast('info', '没有已授权就绪的 Sub2 JSON 可直推');
      return;
    }
    setPushing(true);
    setErrorBanner(null);
    try {
      const res = await api.pushChildrenSub2({ childIds: readySelectedOrFilteredIds });
      pushToast('ok', `已一键直推 ${res.pushedCount} 个 Sub2 账号至 Sub2API（${res.message}）`);
      await load();
    } catch (err) {
      setErrorBanner(err instanceof Error ? err.message : '一键直推 Sub2API 失败');
    } finally {
      setPushing(false);
    }
  }

  async function handleExportMaterials(
    format: 'txt' | 'emails',
    onlySelected: boolean,
    sub2Only = false,
    explicitIds?: string[],
    customFilename?: string,
  ) {
    const ids = explicitIds ?? (onlySelected ? Array.from(selected) : filtered.map((c) => c.id));
    if (!ids.length) {
      pushToast('info', '当前没有可导出的子号');
      return;
    }
    setBusy(true);
    setErrorBanner(null);
    try {
      const filename =
        customFilename ??
        (format === 'emails'
          ? sub2Only
            ? 'children-sub2-emails.txt'
            : 'children-emails.txt'
          : sub2Only
            ? 'children-sub2-accounts.txt'
            : 'children-accounts.txt');
      await downloadFile('/children/export', filename, {
        method: 'POST',
        body: JSON.stringify({ ids, format, sub2Only }),
      });
      pushToast('ok', `已导出 ${ids.length} 条子号记录（${filename}）`);
    } catch (err) {
      setErrorBanner(err instanceof Error ? err.message : '导出账密失败');
    } finally {
      setBusy(false);
    }
  }

  async function handleCopySingleMaterial(c: ChildAccountView) {
    setErrorBanner(null);
    try {
      const res = await api.getChildMaterialLine(c.id);
      const ok = await copyToClipboard(res.line);
      if (ok) {
        setCopiedKey(`mat-${c.id}`);
        pushToast('ok', `已复制 ${res.email} 的导入原格式账密到剪贴板`);
        window.setTimeout(() => setCopiedKey(null), 1600);
      } else {
        setCopyModalTarget({ childId: c.id, email: res.email, line: res.line });
      }
    } catch (err) {
      setErrorBanner(err instanceof Error ? err.message : '读取原格式账密失败');
    }
  }

  async function handleDownloadSingleMaterial(c: ChildAccountView) {
    setErrorBanner(null);
    try {
      const safeEmail = c.email.replace(/[^a-zA-Z0-9@._+-]/g, '_');
      await downloadFile(
        `/children/${encodeURIComponent(c.id)}/material.txt`,
        `${safeEmail}-account.txt`,
      );
      pushToast('ok', `已下载 ${c.email} 的原格式账密文件`);
    } catch (err) {
      setErrorBanner(err instanceof Error ? err.message : '下载原格式账密失败');
    }
  }

  async function saveChildRemark(c: ChildAccountView) {
    setSavingRemarkId(c.id);
    setErrorBanner(null);
    try {
      await api.updateChild(c.id, { remark: remarkDraft.trim() });
      setEditingRemarkId(null);
      pushToast('ok', `已更新 ${c.email} 的备注标签`);
      await load();
    } catch (err) {
      setErrorBanner(err instanceof Error ? err.message : '保存子号备注失败');
    } finally {
      setSavingRemarkId(null);
    }
  }

  async function handleEvictFromWorkspace() {
    if (!evictTarget) return;
    const target = evictTarget;
    setEvictTarget(null);
    setEvictingId(target.id);
    setErrorBanner(null);
    try {
      await api.evictChildFromWorkspace(target.id);
      pushToast(
        'ok',
        `已从空间「${target.workspaceName || target.motherEmail || '所属母号'}」移除 ${target.email}，席位已释放`,
      );
      await load();
    } catch (err) {
      setErrorBanner(err instanceof Error ? err.message : '从母号空间移除成员失败');
    } finally {
      setEvictingId(null);
    }
  }

  async function handleSingleDelete(c: ChildAccountView) {
    if (!window.confirm(`确定删除子号 ${c.email} 及其已保存的 Sub2 JSON？`)) return;
    setBusy(true);
    setErrorBanner(null);
    try {
      await api.deleteChildren([c.id]);
      pushToast('ok', `已删除子号 ${c.email}`);
      await load();
    } catch (err) {
      setErrorBanner(err instanceof Error ? err.message : '删除子号失败');
    } finally {
      setBusy(false);
    }
  }

  async function handleBatchDelete() {
    if (!selected.size) return;
    if (!window.confirm(`确定删除已勾选的 ${selected.size} 个子号及其已保存的 Sub2 JSON？`)) {
      return;
    }
    setBusy(true);
    setErrorBanner(null);
    try {
      const count = selected.size;
      await api.deleteChildren(Array.from(selected));
      setSelected(new Set());
      pushToast('ok', `已删除 ${count} 个子号`);
      await load();
    } catch (err) {
      setErrorBanner(err instanceof Error ? err.message : '删除子号失败');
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
            纯协议 Codex OAuth 授权入库 · 秒级 refresh_token 续期 · 存活性体检 · 一键直推 Sub2API 与原格式账密导出
          </p>
        </div>

        <Group gap={6} wrap="wrap">
          <Menu shadow="md" width={250} position="bottom-end">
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
              <Menu.Item onClick={() => void handleExportMaterials('txt', false, false)}>
                导出当前筛选子号账密 ({filtered.length})
              </Menu.Item>
              <Menu.Item onClick={() => void handleExportMaterials('txt', false, true)}>
                仅导出已授权 Sub2 的原格式账密 ({readySelectedOrFilteredIds.length})
              </Menu.Item>
              {selected.size > 0 ? (
                <Menu.Item onClick={() => void handleExportMaterials('txt', true, false)}>
                  仅导出已选子号账密 ({selected.size})
                </Menu.Item>
              ) : null}
              {abnormalIds.length > 0 ? (
                <Menu.Item
                  color="red"
                  onClick={() =>
                    void handleExportMaterials(
                      'txt',
                      false,
                      false,
                      abnormalIds,
                      'children-abnormal-accounts.txt',
                    )
                  }
                >
                  导出异常号清单 ({abnormalIds.length} · 掉车/封禁/手机盾)
                </Menu.Item>
              ) : null}
              <Menu.Divider />
              <Menu.Item onClick={() => void handleExportMaterials('emails', false, false)}>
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
            <span>打包导出 JSON ({readySelectedOrFilteredIds.length})</span>
          </button>

          <button
            type="button"
            className="tsw-ghost-action"
            style={{ height: 29, padding: '0 10px' }}
            title="使用「代理与设置 → Sub2 模板与直推」中配置的 Sub2API 站点与管理员 Token 一键导入"
            disabled={readySelectedOrFilteredIds.length === 0 || pushing}
            onClick={() => void handlePushSub2()}
          >
            <Icon name="upload" size={13} />
            <span>
              {pushing ? '直推中...' : `直推 Sub2API (${readySelectedOrFilteredIds.length})`}
            </span>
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
            onClick={() => requestBatchAuthorize('auto')}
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

      {/* 极简无框工具行（模糊搜 + 按空间筛选 + 按失败原因归类 + 一键续期/重试可恢复/批量体检） */}
      <div className="tsw-toolbar-row">
        <Group gap={6} wrap="wrap">
          <TextInput
            placeholder="模糊搜索邮箱 / 备注 / 归属母号 / 空间..."
            size="xs"
            w={240}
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
          <Select
            size="xs"
            w={190}
            searchable
            allowDeselect={false}
            data={workspaceOptions}
            value={workspaceFilter}
            onChange={(v) => setWorkspaceFilter(v ?? 'all')}
          />
          <Select
            size="xs"
            w={190}
            allowDeselect={false}
            data={ERROR_CATEGORY_OPTIONS}
            value={errorCategoryFilter}
            onChange={(v) => setErrorCategoryFilter(v ?? 'all')}
          />
          <ActionIcon
            variant="default"
            size={29}
            loading={loading}
            title="刷新子号、体检与授权状态"
            aria-label="刷新子号与授权状态"
            onClick={() => void load()}
          >
            <Icon name="refresh" size={13} />
          </ActionIcon>
        </Group>

        <Group gap={6} wrap="wrap">
          {tab === 'health_warn' && abnormalIds.length > 0 ? (
            <button
              type="button"
              className="tsw-soft-action"
              style={{ height: 29, padding: '0 10px', color: 'var(--tsw-cinnabar-text)' }}
              disabled={busy}
              onClick={() =>
                void handleExportMaterials(
                  'txt',
                  false,
                  false,
                  abnormalIds,
                  'children-abnormal-accounts.txt',
                )
              }
            >
              <Icon name="download" size={12} />
              <span>导出异常号清单 ({abnormalIds.length})</span>
            </button>
          ) : null}

          {expiringIds.length > 0 ? (
            <button
              type="button"
              className="tsw-soft-action"
              style={{ height: 29, padding: '0 10px', color: 'var(--tsw-amber-text)' }}
              disabled={busy}
              title="对 48 小时内到期或已过期的子号执行轻量 refresh_token 秒级续期"
              onClick={() => void handleBatchAuthorize(expiringIds, 'auto')}
            >
              <Icon name="refresh" size={12} />
              <span>续期临期 ({expiringIds.length})</span>
            </button>
          ) : null}

          {recoverableFailedIds.length > 0 ? (
            <button
              type="button"
              className="tsw-soft-action"
              style={{ height: 29, padding: '0 10px' }}
              disabled={busy}
              title="仅重跑网络超时、代理瞬断、邮箱接码超时等可自动恢复类失败，跳过封禁与手机盾账号"
              onClick={() => void handleBatchAuthorize(recoverableFailedIds, 'auto')}
            >
              <Icon name="refresh" size={12} />
              <span>重试可恢复失败 ({recoverableFailedIds.length})</span>
            </button>
          ) : null}

          {healthActiveCount > 0 ? (
            <button
              type="button"
              className="tsw-ghost-action"
              style={{ height: 29, padding: '0 10px', color: 'var(--tsw-cinnabar-text)' }}
              disabled={stoppingHealth}
              onClick={() => void handleStopHealth()}
            >
              <Icon name="stop" size={12} />
              <span>停止体检 ({healthActiveCount})</span>
            </button>
          ) : (
            <button
              type="button"
              className="tsw-ghost-action"
              style={{ height: 29, padding: '0 10px' }}
              disabled={busy || filtered.length === 0}
              title="批量检查子号是否仍正常在 Team 空间在岗、掉车降级 Free 或已封禁"
              onClick={requestBatchHealthCheck}
            >
              <Icon name="shield" size={13} />
              <span>{selected.size > 0 ? `体检已选 (${selected.size})` : '批量体检'}</span>
            </button>
          )}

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
              <span>删除 ({selected.size})</span>
            </button>
          ) : null}
        </Group>
      </div>

      {errorBanner ? (
        <Alert
          color="red"
          variant="light"
          py={5}
          withCloseButton
          onClose={() => setErrorBanner(null)}
          style={{ flexShrink: 0 }}
        >
          {errorBanner}
        </Alert>
      ) : null}

      {/* 主表格卡片 + 底部永久固定分页 */}
      <div className="tsw-table-card">
        <div className="tsw-table-scroll">
          {pageItems.length > 0 ? (
            <Table highlightOnHover verticalSpacing={9} horizontalSpacing={10}>
              <Table.Thead>
                <Table.Tr>
                  <Table.Th w={38}>
                    <Checkbox
                      checked={pageAllSelected}
                      indeterminate={pageSomeSelected}
                      onChange={togglePageAll}
                      aria-label="全选当前页子号"
                    />
                  </Table.Th>
                  <Table.Th>子号邮箱 / 凭据</Table.Th>
                  <Table.Th w={132}>备注 / 标签</Table.Th>
                  <Table.Th>归属母号 / 空间</Table.Th>
                  <Table.Th w={128}>入群 / 存活性</Table.Th>
                  <Table.Th w={215}>Sub2 JSON 授权与实时进度</Table.Th>
                  <Table.Th ta="right">操作</Table.Th>
                </Table.Tr>
              </Table.Thead>
              <Table.Tbody>
                {pageItems.map((c) => {
                  const poolMeta = POOL_STATUS_LABEL[c.poolStatus] ?? {
                    label: c.poolStatus,
                    colorVar: 'var(--tsw-muted)',
                  };
                  const healthMeta = HEALTH_STATUS_META[c.healthStatus] ?? {
                    label: c.healthStatus,
                    tone: 'muted' as const,
                  };
                  const errCat = c.sub2ErrorCode
                    ? SUB2_ERROR_CATEGORY_META[c.sub2ErrorCode]
                    : null;
                  const expState = c.hasSub2Json ? getSub2ExpiryState(c.sub2ExpiresAt, 48) : 'none';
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
                            <span>{c.hasPickupUrl ? '取件 URL' : '密码登录'}</span>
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

                      {/* 子号备注 / 分组标签（行内悬停即改） */}
                      <Table.Td>
                        {editingRemarkId === c.id ? (
                          <div className="tsw-remark-editor">
                            <TextInput
                              size="xs"
                              w={104}
                              autoFocus
                              placeholder="如 客户A/主池"
                              value={remarkDraft}
                              onChange={(e) => setRemarkDraft(e.currentTarget.value)}
                              onKeyDown={(e) => {
                                if (e.key === 'Enter') void saveChildRemark(c);
                                if (e.key === 'Escape') setEditingRemarkId(null);
                              }}
                            />
                            <ActionIcon
                              size="xs"
                              variant="light"
                              color="teal"
                              loading={savingRemarkId === c.id}
                              aria-label="保存备注"
                              onClick={() => void saveChildRemark(c)}
                            >
                              <Icon name="check" size={12} />
                            </ActionIcon>
                          </div>
                        ) : c.remark ? (
                          <button
                            type="button"
                            className="tsw-remark-pill"
                            title="点击修改子号备注/标签"
                            onClick={() => {
                              setEditingRemarkId(c.id);
                              setRemarkDraft(c.remark);
                            }}
                          >
                            <span>{c.remark}</span>
                            <span className="tsw-remark-edit-icon">
                              <Icon name="edit" size={11} />
                            </span>
                          </button>
                        ) : (
                          <button
                            type="button"
                            className="tsw-remark-empty-btn"
                            title="添加分组或交付备注"
                            onClick={() => {
                              setEditingRemarkId(c.id);
                              setRemarkDraft('');
                            }}
                          >
                            <Icon name="edit" size={11} />
                            <span>添加备注</span>
                          </button>
                        )}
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
                            独立账号
                          </Text>
                        )}
                      </Table.Td>

                      <Table.Td>
                        <Stack gap={3}>
                          <span className="tsw-status-dot" style={{ color: poolMeta.colorVar }}>
                            {poolMeta.label}
                          </span>
                          {c.healthStatus !== 'unknown' ? (
                            <span
                              className="tsw-subtle-tag"
                              data-tone={
                                healthMeta.tone === 'ok'
                                  ? 'ok'
                                  : healthMeta.tone === 'warn' || healthMeta.tone === 'err'
                                    ? 'warn'
                                    : undefined
                              }
                              style={{
                                width: 'fit-content',
                                color:
                                  healthMeta.tone === 'err'
                                    ? 'var(--tsw-cinnabar-text)'
                                    : undefined,
                              }}
                              title={
                                c.healthError
                                  ? `${c.healthError}${c.healthCheckedAt ? ` (${formatShortTime(c.healthCheckedAt)})` : ''}`
                                  : `体检于 ${formatShortTime(c.healthCheckedAt)}${c.healthPlanType ? ` · 套餐 ${c.healthPlanType}` : ''}`
                              }
                            >
                              {healthMeta.label}
                            </span>
                          ) : null}
                        </Stack>
                      </Table.Td>

                      <Table.Td>
                        <Stack gap={3}>
                          <Sub2StatusCell
                            status={c.sub2Status}
                            step={c.sub2Step}
                            hasJson={c.hasSub2Json}
                            expiresAt={c.sub2ExpiresAt}
                            updatedAt={c.sub2UpdatedAt}
                            workspaceId={c.sub2WorkspaceId}
                            error={c.sub2Error}
                          />
                          <Group gap={4} wrap="wrap">
                            {expState === 'expired' ? (
                              <span
                                className="tsw-subtle-tag"
                                style={{ color: 'var(--tsw-cinnabar-text)' }}
                              >
                                已过期
                              </span>
                            ) : expState === 'expiring' ? (
                              <span className="tsw-subtle-tag" data-tone="warn">
                                48h 内临期
                              </span>
                            ) : null}
                            {c.sub2PushedAt ? (
                              <span
                                className="tsw-subtle-tag"
                                data-tone="ok"
                                title={`已直推 Sub2API 于 ${formatShortTime(c.sub2PushedAt)}`}
                              >
                                已推送
                              </span>
                            ) : null}
                            {c.sub2Status === 'failed' && errCat ? (
                              <span
                                className="tsw-subtle-tag"
                                data-tone={errCat.recoverable ? 'warn' : undefined}
                                style={{
                                  color: !errCat.recoverable
                                    ? 'var(--tsw-cinnabar-text)'
                                    : undefined,
                                }}
                              >
                                {errCat.label}
                              </span>
                            ) : null}
                          </Group>
                        </Stack>
                      </Table.Td>

                      <Table.Td>
                        <Group gap={3} justify="flex-end" wrap="nowrap">
                          <button
                            type="button"
                            className={c.hasSub2Json ? 'tsw-ghost-action' : 'tsw-soft-action'}
                            disabled={isAuthorizing || busy || evictingId === c.id}
                            title={
                              c.hasSub2Json
                                ? '优先用 refresh_token 1~2 秒轻量续期；若失效则自动完整重登刷新 Sub2 JSON'
                                : '执行纯协议 Codex OAuth 授权获取 Sub2API JSON 并加密存入数据库'
                            }
                            onClick={() => void handleBatchAuthorize([c.id], 'auto')}
                          >
                            {isAuthorizing ? '授权中...' : c.hasSub2Json ? '续期' : '授权 Sub2'}
                          </button>

                          {c.hasSub2Json ? (
                            <button
                              type="button"
                              className="tsw-soft-action"
                              title="下载该子号 Sub2API JSON 文件（自动套用最新导出模板参数）"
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

                          <Menu shadow="md" width={224} position="bottom-end" zIndex={260}>
                            <Menu.Target>
                              <button
                                type="button"
                                className="tsw-ghost-action"
                                style={{ padding: '0 7px', letterSpacing: 1 }}
                                title="更多操作（预览 JSON、强制重登、体检、日志、踢出空间等）"
                                aria-label={`更多操作 ${c.email}`}
                              >
                                ···
                              </button>
                            </Menu.Target>
                            <Menu.Dropdown>
                              {c.hasSub2Json ? (
                                <>
                                  <Menu.Label>Sub2 JSON</Menu.Label>
                                  <Menu.Item
                                    leftSection={<Icon name="terminal" size={13} />}
                                    onClick={() => setPreviewChildId(c.id)}
                                  >
                                    预览 / 复制 JSON 文本
                                  </Menu.Item>
                                  <Menu.Item
                                    leftSection={<Icon name="refresh" size={13} />}
                                    disabled={isAuthorizing || busy}
                                    onClick={() => void handleBatchAuthorize([c.id], 'full')}
                                  >
                                    强制完整重登重获 JSON
                                  </Menu.Item>
                                  <Menu.Divider />
                                </>
                              ) : null}
                              <Menu.Label>运维与凭据</Menu.Label>
                              <Menu.Item
                                leftSection={<Icon name="download" size={13} />}
                                onClick={() => void handleDownloadSingleMaterial(c)}
                              >
                                下载原格式账密 (TXT)
                              </Menu.Item>
                              <Menu.Item
                                leftSection={<Icon name="shield" size={13} />}
                                disabled={busy}
                                onClick={() => void handleHealthCheck([c.id])}
                              >
                                单号存活性体检
                              </Menu.Item>
                              <Menu.Item
                                leftSection={<Icon name="logs" size={13} />}
                                onClick={() =>
                                  onOpenLogs(
                                    c.runId
                                      ? { title: `子号 ${c.email}`, runId: c.runId, childId: c.id }
                                      : { title: `子号 ${c.email}`, childId: c.id },
                                  )
                                }
                              >
                                查看实时终端日志
                              </Menu.Item>
                              <Menu.Item
                                leftSection={<Icon name="edit" size={13} />}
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
                                修正凭据 (密码 / 2FA / 取件 URL)
                              </Menu.Item>
                              {c.runId ? (
                                <>
                                  <Menu.Divider />
                                  <Menu.Item
                                    color="orange"
                                    disabled={evictingId === c.id}
                                    leftSection={<Icon name="x" size={13} />}
                                    onClick={() => setEvictTarget(c)}
                                  >
                                    {evictingId === c.id
                                      ? '正在移除空间成员...'
                                      : '从母号空间移除 (释放席位)'}
                                  </Menu.Item>
                                </>
                              ) : null}
                              <Menu.Divider />
                              <Menu.Item
                                color="red"
                                leftSection={<Icon name="trash" size={13} />}
                                onClick={() => void handleSingleDelete(c)}
                              >
                                删除该子号
                              </Menu.Item>
                            </Menu.Dropdown>
                          </Menu>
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
                <Button
                  size="xs"
                  mt={4}
                  leftSection={<Icon name="upload" size={13} />}
                  onClick={onOpenImport}
                >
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

      {/* 未勾选时全量批量操作防误触确认弹窗 */}
      <Modal
        opened={confirmBatch !== null}
        onClose={() => setConfirmBatch(null)}
        title={
          confirmBatch?.kind === 'health'
            ? '确认批量发起子号存活性体检'
            : '确认批量发起 Sub2API OAuth 授权'
        }
        size="sm"
        centered
      >
        <Stack gap="sm">
          <Text size="sm">
            您未勾选特定子号，即将对当前筛选范围内的{' '}
            <Text component="span" fw={600} ff="monospace">
              {confirmBatch?.ids.length ?? 0}
            </Text>{' '}
            个子号依次并发执行
            {confirmBatch?.kind === 'health'
              ? '存活性 / Team 在岗 / 封号状态体检。'
              : '纯协议 Codex OAuth 授权（已有 refresh_token 优先秒级续期）。'}
          </Text>
          <Text size="xs" c="dimmed">
            每个子号会分配独立动态代理，执行期间可随时点击顶部「停止」中断剩余队列。如只需操作少量账号，请先勾选对应行或点击单行按钮。
          </Text>
          <Group justify="flex-end" gap={8} mt={4}>
            <Button size="xs" variant="default" onClick={() => setConfirmBatch(null)}>
              取消
            </Button>
            <Button
              size="xs"
              leftSection={<Icon name={confirmBatch?.kind === 'health' ? 'shield' : 'spark'} size={13} />}
              onClick={() => {
                const payload = confirmBatch;
                setConfirmBatch(null);
                if (!payload) return;
                if (payload.kind === 'health') {
                  void handleHealthCheck(payload.ids);
                } else {
                  void handleBatchAuthorize(payload.ids, payload.mode ?? 'auto');
                }
              }}
            >
              确认启动 ({confirmBatch?.ids.length ?? 0} 个)
            </Button>
          </Group>
        </Stack>
      </Modal>

      {/* 原格式账密兜底复制/下载弹窗 */}
      <MaterialCopyModal target={copyModalTarget} onClose={() => setCopyModalTarget(null)} />

      {/* 单号 Sub2 JSON 实时预览与一键复制弹窗 */}
      <Sub2JsonPreviewModal
        childId={previewChildId}
        onClose={() => setPreviewChildId(null)}
      />

      {/* 从所属母号空间移除该异常/过期子号并释放席位二次确认弹窗 */}
      <Modal
        opened={evictTarget !== null}
        onClose={() => setEvictTarget(null)}
        title="确认从所属母号空间移除成员"
        size="sm"
        centered
      >
        <Stack gap="sm">
          <Text size="sm" style={{ lineHeight: 1.6 }}>
            即将通过所属母号{' '}
            <Text component="span" fw={600} ff="monospace">
              {evictTarget?.motherEmail || '所属空间'}
            </Text>{' '}
            执行官方移出接口，从空间{' '}
            <Text component="span" fw={600}>
              「{evictTarget?.workspaceName || 'Team 空间'}」
            </Text>{' '}
            移除成员{' '}
            <Text component="span" fw={600} ff="monospace">
              {evictTarget?.email}
            </Text>
            ，立即释放该席位并刷新空间快照。
          </Text>
          <Text size="xs" c="dimmed">
            该操作仅将其移出 Team 空间，不会删除本系统已归档的子号记录（仍可随时查看历史日志或重新导出）。
          </Text>
          <Group justify="flex-end" gap={8} mt={4}>
            <Button size="xs" variant="default" onClick={() => setEvictTarget(null)}>
              取消
            </Button>
            <Button
              size="xs"
              color="red"
              onClick={() => void handleEvictFromWorkspace()}
            >
              确认移出空间并释放席位
            </Button>
          </Group>
        </Stack>
      </Modal>
    </div>
  );
}
