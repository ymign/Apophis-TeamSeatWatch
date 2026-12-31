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
  Tooltip,
} from '@mantine/core';
import { useEffect, useMemo, useState } from 'react';
import { api, downloadFile } from '../api';
import type { EditMaterialTarget } from '../components/EditMaterialModal';
import { Icon } from '../components/Icons';
import type { LogTarget } from '../components/LogDrawer';
import { PaginationFooter } from '../components/PaginationFooter';
import { SeatProgressBar } from '../components/SeatProgressBar';
import { pushToast } from '../components/ToastHost';
import {
  computeMotherMeta,
  copyToClipboard,
  daysUntilIso,
  formatDateOnly,
  formatDateTimeMinute,
  formatFullDateTime,
  formatRelativeTime,
  formatWorkspaceRole,
  fuzzyMatchAny,
  RUN_STATUS_META,
  workspaceRemainingSeats,
  type MotherComputedMeta,
} from '../shared/format';
import type { BatchKind, MotherAccountView } from '../types';

type PresetTab =
  | 'all'
  | 'undiscovered'
  | 'available'
  | 'pending_seats'
  | 'full'
  | 'expiring'
  | 'running'
  | 'completed'
  | 'unusable'
  | 'failed';

const PRESET_TABS: { value: PresetTab; label: string }[] = [
  { value: 'all', label: '全部母号' },
  { value: 'undiscovered', label: '未发现' },
  { value: 'available', label: '有可用席位' },
  { value: 'pending_seats', label: '有暂缓席位' },
  { value: 'full', label: '已满席' },
  { value: 'expiring', label: '临期/过期' },
  { value: 'running', label: '执行中' },
  { value: 'completed', label: '已成Owner' },
  { value: 'unusable', label: '无可用空间' },
  { value: 'failed', label: '异常失败' },
];

const DISCOVERY_OPTIONS = [
  { value: 'all', label: '全部空间状态' },
  { value: 'undiscovered', label: '尚未发现空间' },
  { value: 'available', label: '已发现 · 有可用席位' },
  { value: 'full', label: '已发现 · 已满席' },
  { value: 'no_workspace', label: '无 Team 空间' },
  { value: 'not_owner', label: '非空间所有者' },
  { value: 'inactive', label: '空间订阅异常' },
  { value: 'failed', label: '发现/登录失败' },
];

const SEAT_OPTIONS = [
  { value: 'all', label: '全部席位情况' },
  { value: 'has_seat', label: '有可用席位 (≥ 1)' },
  { value: 'ge_4', label: '可用席位充足 (≥ 4)' },
  { value: 'has_pending', label: '存在暂缓席位' },
  { value: 'full', label: '已满席 (可用 0)' },
];

const OWNER_OPTIONS = [
  { value: 'all', label: '全部 Owner 进度' },
  { value: 'none', label: '尚未设置 Owner' },
  { value: 'partial', label: '部分完成' },
  { value: 'completed', label: '全部已成 Owner' },
];

const TOTP_OPTIONS = [
  { value: 'all', label: '全部凭据配置' },
  { value: 'has_2fa', label: '已配置 2FA' },
  { value: 'no_2fa', label: '未配置 2FA' },
  { value: 'has_pickup', label: '已配置取件 URL' },
];

const SESSION_OPTIONS = [
  { value: 'all', label: '全部会话状态' },
  { value: 'valid', label: '网页会话有效' },
  { value: 'need_login', label: '需要重新登录' },
];

function optionLabel(options: { value: string; label: string }[], value: string): string {
  return options.find((o) => o.value === value)?.label ?? value;
}

/**
 * 母号管理与空间席位工作台（唯一主控台）：
 * - 平时只需导入母号（支持 3 段 2FA 或 4 段含取件 URL）；
 * - 一行直显：空间状态（名称/角色/订阅/有效期）、空间成员数、可用席位、暂缓席位；
 * - 点击「空间成员」秒开查看所有席位账号并支持直接移除成员/撤回暂缓邀请；
 * - 点击「邀请」弹出窗口现场粘贴/上传本次要邀请的子号（4 段含取件 URL 优先走邮箱验证码登录）。
 */
export function MothersPage({
  mothers,
  loading,
  runningBatchCount,
  initialPreset,
  initialPresetSeq,
  onReload,
  onOpenImport,
  onOpenStudio,
  onOpenInviteModal,
  onOpenTaskCenter,
  onOpenDetail,
  onOpenLogs,
  onEditMaterial,
}: {
  mothers: MotherAccountView[];
  loading: boolean;
  runningBatchCount: number;
  initialPreset?: string | undefined;
  initialPresetSeq?: number | undefined;
  onReload: () => void;
  onOpenImport: () => void;
  onOpenStudio: (kind: BatchKind, motherIds: string[]) => void;
  onOpenInviteModal: (mother: MotherAccountView, runId?: string) => void;
  onOpenTaskCenter: () => void;
  onOpenDetail: (mother: MotherAccountView) => void;
  onOpenLogs: (target: LogTarget) => void;
  onEditMaterial: (target: EditMaterialTarget) => void;
}) {
  const [preset, setPreset] = useState<PresetTab>('all');
  const [search, setSearch] = useState('');
  const [filterOpen, setFilterOpen] = useState(false);

  const [filterDiscovery, setFilterDiscovery] = useState('all');
  const [filterSeat, setFilterSeat] = useState('all');
  const [filterOwner, setFilterOwner] = useState('all');
  const [filterTotp, setFilterTotp] = useState('all');
  const [filterSession, setFilterSession] = useState('all');

  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [busy, setBusy] = useState(false);
  const [errorBanner, setErrorBanner] = useState<string | null>(null);
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [confirmDiscoverIds, setConfirmDiscoverIds] = useState<string[] | null>(null);
  const [editingRemarkId, setEditingRemarkId] = useState<string | null>(null);
  const [remarkDraft, setRemarkDraft] = useState('');
  const [savingRemarkId, setSavingRemarkId] = useState<string | null>(null);

  const [page, setPage] = useState(1);
  const [pageSize, setPageSize] = useState(20);
  // 按母号导入时间排序：默认 desc（最新导入在最前），点击列头可切换 asc/desc
  const [importSort, setImportSort] = useState<'desc' | 'asc'>('desc');

  useEffect(() => {
    if (!initialPreset) return;
    if (PRESET_TABS.some((t) => t.value === initialPreset)) {
      setPreset(initialPreset as PresetTab);
      setPage(1);
    }
  }, [initialPreset, initialPresetSeq]);

  const enriched = useMemo(
    () => mothers.map((item) => ({ item, meta: computeMotherMeta(item) })),
    [mothers],
  );

  useEffect(() => {
    const valid = new Set(mothers.map((m) => m.id));
    setSelected((prev) => {
      if (!prev.size) return prev;
      let changed = false;
      const next = new Set<string>();
      for (const id of prev) {
        if (valid.has(id)) next.add(id);
        else changed = true;
      }
      return changed ? next : prev;
    });
  }, [mothers]);

  useEffect(() => {
    setPage(1);
  }, [
    preset,
    search,
    filterDiscovery,
    filterSeat,
    filterOwner,
    filterTotp,
    filterSession,
    importSort,
  ]);

  function matchesPreset(item: MotherAccountView, meta: MotherComputedMeta, tab: PresetTab): boolean {
    switch (tab) {
      case 'all':
        return true;
      case 'undiscovered':
        return meta.discoveryCategory === 'undiscovered' && item.status !== 'running';
      case 'available':
        return meta.hasAvailableSeat;
      case 'pending_seats':
        return meta.totalPendingSeats > 0;
      case 'full':
        return meta.isFullSeat;
      case 'expiring':
        return (item.workspaces ?? []).some((ws) => {
          if (ws.subscriptionActive === false) return true;
          const d = daysUntilIso(ws.activeUntil);
          return d !== null && d <= 3;
        });
      case 'running':
        return item.status === 'running';
      case 'completed':
        return item.status === 'completed' || meta.ownerCategory === 'completed';
      case 'unusable':
        return ['no_workspace', 'not_owner', 'inactive'].includes(meta.discoveryCategory);
      case 'failed':
        return item.status === 'failed';
      default:
        return true;
    }
  }

  const tabCounts = useMemo(() => {
    const map: Record<PresetTab, number> = {
      all: enriched.length,
      undiscovered: 0,
      available: 0,
      pending_seats: 0,
      full: 0,
      expiring: 0,
      running: 0,
      completed: 0,
      unusable: 0,
      failed: 0,
    };
    for (const { item, meta } of enriched) {
      for (const tab of PRESET_TABS) {
        if (tab.value !== 'all' && matchesPreset(item, meta, tab.value)) {
          map[tab.value] += 1;
        }
      }
    }
    return map;
  }, [enriched]);

  const filtered = useMemo(() => {
    const q = search.trim().toLowerCase();
    const list = enriched.filter(({ item, meta }) => {
      if (!matchesPreset(item, meta, preset)) return false;

      if (filterDiscovery !== 'all' && meta.discoveryCategory !== filterDiscovery) return false;
      if (filterSeat === 'has_seat' && !meta.hasAvailableSeat) return false;
      if (filterSeat === 'ge_4' && meta.totalRemainingSeats < 4) return false;
      if (filterSeat === 'has_pending' && meta.totalPendingSeats <= 0) return false;
      if (filterSeat === 'full' && !meta.isFullSeat) return false;
      if (filterOwner !== 'all' && meta.ownerCategory !== filterOwner) return false;
      if (filterTotp === 'has_2fa' && !item.hasTotp) return false;
      if (filterTotp === 'no_2fa' && item.hasTotp) return false;
      if (filterTotp === 'has_pickup' && !item.hasPickupUrl) return false;
      if (filterSession === 'valid' && !item.hasValidSession) return false;
      if (filterSession === 'need_login' && item.hasValidSession) return false;

      if (q) {
        const hit = fuzzyMatchAny(q, [
          item.remark,
          item.email,
          ...(item.workspaces ?? []).map((w) => w.name),
        ]);
        if (!hit) return false;
      }
      return true;
    });

    // 按导入时间（createdAt）稳定排序：desc=最新在前，asc=最早在前
    return [...list].sort((a, b) => {
      const ta = Date.parse(a.item.createdAt) || 0;
      const tb = Date.parse(b.item.createdAt) || 0;
      if (ta !== tb) {
        return importSort === 'desc' ? tb - ta : ta - tb;
      }
      return a.item.email.localeCompare(b.item.email);
    });
  }, [
    enriched,
    preset,
    filterDiscovery,
    filterSeat,
    filterOwner,
    filterTotp,
    filterSession,
    search,
    importSort,
  ]);

  const activeFilterChips = useMemo(() => {
    const chips: { key: string; label: string; clear: () => void }[] = [];
    if (filterDiscovery !== 'all') {
      chips.push({
        key: 'discovery',
        label: `空间状态：${optionLabel(DISCOVERY_OPTIONS, filterDiscovery)}`,
        clear: () => setFilterDiscovery('all'),
      });
    }
    if (filterSeat !== 'all') {
      chips.push({
        key: 'seat',
        label: `席位：${optionLabel(SEAT_OPTIONS, filterSeat)}`,
        clear: () => setFilterSeat('all'),
      });
    }
    if (filterOwner !== 'all') {
      chips.push({
        key: 'owner',
        label: `Owner 进度：${optionLabel(OWNER_OPTIONS, filterOwner)}`,
        clear: () => setFilterOwner('all'),
      });
    }
    if (filterTotp !== 'all') {
      chips.push({
        key: 'totp',
        label: `凭据：${optionLabel(TOTP_OPTIONS, filterTotp)}`,
        clear: () => setFilterTotp('all'),
      });
    }
    if (filterSession !== 'all') {
      chips.push({
        key: 'session',
        label: `会话：${optionLabel(SESSION_OPTIONS, filterSession)}`,
        clear: () => setFilterSession('all'),
      });
    }
    return chips;
  }, [filterDiscovery, filterSeat, filterOwner, filterTotp, filterSession]);

  function resetAllFilters() {
    setPreset('all');
    setSearch('');
    setFilterDiscovery('all');
    setFilterSeat('all');
    setFilterOwner('all');
    setFilterTotp('all');
    setFilterSession('all');
  }

  const totalPages = Math.max(1, Math.ceil(filtered.length / pageSize));
  const safePage = Math.min(page, totalPages);
  const pageItems = useMemo(() => {
    const start = (safePage - 1) * pageSize;
    return filtered.slice(start, start + pageSize);
  }, [filtered, safePage, pageSize]);

  const pageAllSelected = pageItems.length > 0 && pageItems.every((r) => selected.has(r.item.id));
  const pageSomeSelected = pageItems.some((r) => selected.has(r.item.id)) && !pageAllSelected;

  function togglePageAll() {
    setSelected((prev) => {
      const next = new Set(prev);
      if (pageAllSelected) {
        for (const r of pageItems) next.delete(r.item.id);
      } else {
        for (const r of pageItems) next.add(r.item.id);
      }
      return next;
    });
  }

  function triggerBatchDiscover() {
    if (selected.size > 0) {
      onOpenStudio('discover', [...selected]);
      return;
    }
    if (!filtered.length) {
      pushToast('warn', '当前筛选视图下没有可同步的母号，请先导入母号或调整筛选条件');
      return;
    }
    setConfirmDiscoverIds(filtered.map((r) => r.item.id));
  }

  async function handleExport(format: 'txt' | 'emails', useSelectedOnly: boolean) {
    const ids = useSelectedOnly ? [...selected] : filtered.map((r) => r.item.id);
    if (!ids.length) {
      pushToast('info', '没有可导出的母号记录');
      return;
    }
    setBusy(true);
    setErrorBanner(null);
    try {
      await downloadFile(
        '/mothers/export',
        format === 'emails' ? 'mothers-emails.txt' : 'mothers.txt',
        {
          method: 'POST',
          body: JSON.stringify({ ids, format }),
        },
      );
      pushToast('ok', `已导出 ${ids.length} 条母号记录`);
    } catch (err) {
      setErrorBanner(err instanceof Error ? err.message : '导出失败');
    } finally {
      setBusy(false);
    }
  }

  async function handleCopyFilteredEmails() {
    const list = selected.size
      ? mothers.filter((m) => selected.has(m.id)).map((m) => m.email)
      : filtered.map((r) => r.item.email);
    if (!list.length) return;
    const ok = await copyToClipboard(list.join('\n'));
    if (ok) {
      pushToast('ok', `已复制 ${list.length} 个母号邮箱到剪贴板`);
    }
  }

  async function handleSaveRemark(mother: MotherAccountView) {
    const nextVal = remarkDraft.trim();
    if (nextVal === (mother.remark ?? '').trim()) {
      setEditingRemarkId(null);
      return;
    }
    setSavingRemarkId(mother.id);
    setErrorBanner(null);
    try {
      await api.updateMother(mother.id, { remark: nextVal });
      setEditingRemarkId(null);
      pushToast(
        'ok',
        nextVal ? `已更新母号备注为「${nextVal}」` : `已清空 ${mother.email} 的备注名称`,
      );
      onReload();
    } catch (err) {
      setErrorBanner(err instanceof Error ? err.message : '保存备注失败');
    } finally {
      setSavingRemarkId(null);
    }
  }

  async function handleBatchDelete() {
    if (!selected.size) return;
    setBusy(true);
    setErrorBanner(null);
    try {
      const res = await api.deleteMothers([...selected]);
      pushToast('ok', `已删除 ${res.deleted} 个母号`);
      setSelected(new Set());
      onReload();
    } catch (err) {
      setErrorBanner(err instanceof Error ? err.message : '删除失败');
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="tsw-page-fill">
      {/* 统一建筑页眉：左侧标题与说明，右侧导出与唯一实心主按钮 */}
      <div className="tsw-page-header">
        <div>
          <h1 className="tsw-page-title">母号管理</h1>
          <p className="tsw-page-subtitle">
            共 {mothers.length} 个母号 · 支持备注模糊搜索、完整空间席位监控与现场导入子号设 Owner
          </p>
        </div>

        <Group gap={6}>
          <Menu shadow="md" width={220} position="bottom-end">
            <Menu.Target>
              <button
                type="button"
                className="tsw-ghost-action"
                style={{ height: 29, padding: '0 10px' }}
                disabled={busy}
              >
                <Icon name="download" size={13} />
                <span>导出</span>
                <Icon name="chevron-down" size={12} />
              </button>
            </Menu.Target>
            <Menu.Dropdown>
              <Menu.Label>母号导出 ({filtered.length})</Menu.Label>
              <Menu.Item onClick={() => void handleExport('txt', false)}>
                导出当前筛选母号 (TXT)
              </Menu.Item>
              <Menu.Item onClick={() => void handleExport('emails', false)}>
                导出当前筛选母号邮箱 (TXT)
              </Menu.Item>
              {selected.size > 0 ? (
                <Menu.Item onClick={() => void handleExport('txt', true)}>
                  仅导出勾选母号 (TXT · {selected.size})
                </Menu.Item>
              ) : null}
              <Menu.Divider />
              <Menu.Label>空间与子号成果导出</Menu.Label>
              <Menu.Item
                onClick={() =>
                  void downloadFile('/exports/owner-children.txt', 'owner-children.txt')
                }
              >
                导出全部已成 Owner 子号 (TXT)
              </Menu.Item>
              <Menu.Item
                onClick={() =>
                  void downloadFile('/exports/workspace-summary.csv', 'workspace-summary.csv')
                }
              >
                导出空间成员汇总报表 (CSV)
              </Menu.Item>
            </Menu.Dropdown>
          </Menu>
          <Button size="xs" leftSection={<Icon name="upload" size={13} />} onClick={onOpenImport}>
            导入母号
          </Button>
        </Group>
      </div>

      {/* 极简下划线状态标签条 */}
      <div className="tsw-tab-strip">
        <div className="tsw-status-tabs" role="tablist" aria-label="母号状态快捷筛选">
          {PRESET_TABS.map((tab) => (
            <button
              key={tab.value}
              type="button"
              role="tab"
              className="tsw-status-tab"
              data-active={preset === tab.value || undefined}
              onClick={() => setPreset(tab.value)}
            >
              <span>{tab.label}</span>
              <span className="tsw-status-tab-count">{tabCounts[tab.value] ?? 0}</span>
            </button>
          ))}
        </div>
      </div>

      {/* 可折叠多维结构化筛选卡片 */}
      {filterOpen ? (
        <div className="tsw-filter-panel">
          <div className="tsw-filter-grid">
            <Select
              label="空间状态"
              size="xs"
              data={DISCOVERY_OPTIONS}
              value={filterDiscovery}
              onChange={(v) => setFilterDiscovery(v ?? 'all')}
            />
            <Select
              label="可用 / 暂缓席位"
              size="xs"
              data={SEAT_OPTIONS}
              value={filterSeat}
              onChange={(v) => setFilterSeat(v ?? 'all')}
            />
            <Select
              label="所有者进度"
              size="xs"
              data={OWNER_OPTIONS}
              value={filterOwner}
              onChange={(v) => setFilterOwner(v ?? 'all')}
            />
            <Select
              label="2FA / 取件 URL"
              size="xs"
              data={TOTP_OPTIONS}
              value={filterTotp}
              onChange={(v) => setFilterTotp(v ?? 'all')}
            />
            <Select
              label="网页登录会话"
              size="xs"
              data={SESSION_OPTIONS}
              value={filterSession}
              onChange={(v) => setFilterSession(v ?? 'all')}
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

      {/* 核心操作工具栏 */}
      <div className="tsw-toolbar-card">
        <Group justify="space-between" align="center" wrap="wrap" gap="sm">
          <Group gap={8} wrap="wrap">
            <TextInput
              placeholder="模糊搜索备注名称 / 母号邮箱 / 空间名称..."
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
            <Button
              size="xs"
              variant={filterOpen || activeFilterChips.length > 0 ? 'filled' : 'default'}
              leftSection={<Icon name="filter" size={13} />}
              onClick={() => setFilterOpen((v) => !v)}
            >
              筛选{activeFilterChips.length ? ` (${activeFilterChips.length})` : ''}
            </Button>
            <Button
              size="xs"
              variant={runningBatchCount > 0 ? 'filled' : 'default'}
              leftSection={<Icon name="layers" size={13} />}
              onClick={onOpenTaskCenter}
            >
              任务中心
              {runningBatchCount > 0 ? (
                <span className="tsw-inline-running-badge">{runningBatchCount}</span>
              ) : null}
            </Button>
            <Tooltip label="刷新母号与空间快照">
              <ActionIcon variant="default" size={30} loading={loading} onClick={onReload}>
                <Icon name="refresh" size={14} />
              </ActionIcon>
            </Tooltip>
          </Group>

          <Group gap={8} wrap="wrap">
            <Button
              size="xs"
              variant="default"
              leftSection={<Icon name="compass" size={13} />}
              onClick={triggerBatchDiscover}
            >
              {selected.size > 0 ? `批量发现/同步空间 (${selected.size})` : '批量发现/同步空间'}
            </Button>

            <Menu shadow="md" width={200} position="bottom-end">
              <Menu.Target>
                <Button
                  size="xs"
                  variant="default"
                  rightSection={<Icon name="chevron-down" size={12} />}
                >
                  更多操作
                </Button>
              </Menu.Target>
              <Menu.Dropdown>
                <Menu.Item
                  leftSection={<Icon name="copy" size={13} />}
                  onClick={() => void handleCopyFilteredEmails()}
                >
                  {selected.size > 0
                    ? `复制已选邮箱 (${selected.size})`
                    : `复制筛选邮箱 (${filtered.length})`}
                </Menu.Item>
                <Menu.Item
                  leftSection={<Icon name="download" size={13} />}
                  onClick={() =>
                    void downloadFile('/exports/owner-children.txt', 'owner-children.txt')
                  }
                >
                  导出全部 Owner 子号 (TXT)
                </Menu.Item>
                <Menu.Item
                  leftSection={<Icon name="download" size={13} />}
                  onClick={() =>
                    void downloadFile('/exports/workspace-summary.csv', 'workspace-summary.csv')
                  }
                >
                  导出空间汇总 (CSV)
                </Menu.Item>
                <Menu.Divider />
                <Menu.Item
                  color="red"
                  disabled={selected.size === 0 || busy}
                  leftSection={<Icon name="trash" size={13} />}
                  onClick={() => void handleBatchDelete()}
                >
                  删除已选母号 ({selected.size})
                </Menu.Item>
              </Menu.Dropdown>
            </Menu>
          </Group>
        </Group>

        {activeFilterChips.length > 0 ? (
          <div className="tsw-active-chips">
            <span className="tsw-chips-prefix">当前筛选 {activeFilterChips.length}</span>
            {activeFilterChips.map((chip) => (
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

      {/* 主表格卡片 + 底部永久固定分页（100vh 锁高） */}
      <div className="tsw-table-card">
        <div className="tsw-table-scroll">
          {pageItems.length > 0 ? (
            <Table className="tsw-data-table" highlightOnHover verticalSpacing={9} horizontalSpacing={14}>
              <Table.Thead>
                <Table.Tr>
                  <Table.Th className="is-check">
                    <Group justify="center">
                      <Checkbox
                        checked={pageAllSelected}
                        indeterminate={pageSomeSelected}
                        onChange={togglePageAll}
                        aria-label="全选当前页母号"
                      />
                    </Group>
                  </Table.Th>
                  <Table.Th>备注名称</Table.Th>
                  <Table.Th>母号邮箱 / 凭据</Table.Th>
                  <Table.Th>空间状态</Table.Th>
                  <Table.Th>成员 / 可用 / 暂缓席位</Table.Th>
                  <Table.Th>当前状态</Table.Th>
                  <Table.Th aria-sort={importSort === 'desc' ? 'descending' : 'ascending'}>
                    <button
                      type="button"
                      className="tsw-sort-th-btn"
                      data-active="true"
                      title={
                        importSort === 'desc'
                          ? '当前：最新导入在前（点击切换为最早在前）'
                          : '当前：最早导入在前（点击切换为最新在前）'
                      }
                      onClick={() => setImportSort((prev) => (prev === 'desc' ? 'asc' : 'desc'))}
                    >
                      <span>导入时间</span>
                      <span className="tsw-sort-arrows" aria-hidden="true">
                        <span
                          className="tsw-sort-arrow tsw-sort-arrow-up"
                          data-on={importSort === 'asc' || undefined}
                        />
                        <span
                          className="tsw-sort-arrow tsw-sort-arrow-down"
                          data-on={importSort === 'desc' || undefined}
                        />
                      </span>
                    </button>
                  </Table.Th>
                  <Table.Th className="is-actions">操作</Table.Th>
                </Table.Tr>
              </Table.Thead>
              <Table.Tbody>
                {pageItems.map(({ item: m, meta }) => {
                  const st = RUN_STATUS_META[m.status] ?? {
                    label: m.status,
                    colorVar: 'var(--tsw-muted)',
                    badgeColor: 'gray',
                  };
                  const isEditingRemark = editingRemarkId === m.id;
                  const isSavingRemark = savingRemarkId === m.id;

                  return (
                    <Table.Tr key={m.id}>
                      <Table.Td className="is-check">
                        <Group justify="center">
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
                        </Group>
                      </Table.Td>

                      <Table.Td>
                        {isEditingRemark ? (
                          <div className="tsw-remark-editor">
                            <TextInput
                              size="xs"
                              w={148}
                              maxLength={120}
                              autoFocus
                              placeholder="输入备注名称..."
                              disabled={isSavingRemark}
                              value={remarkDraft}
                              onChange={(e) => setRemarkDraft(e.currentTarget.value)}
                              onKeyDown={(e) => {
                                if (e.key === 'Enter') {
                                  e.preventDefault();
                                  void handleSaveRemark(m);
                                } else if (e.key === 'Escape') {
                                  e.preventDefault();
                                  setEditingRemarkId(null);
                                }
                              }}
                            />
                            <ActionIcon
                              size="sm"
                              variant="light"
                              color="teal"
                              loading={isSavingRemark}
                              aria-label="保存备注"
                              onClick={() => void handleSaveRemark(m)}
                            >
                              <Icon name="check" size={12} />
                            </ActionIcon>
                            <ActionIcon
                              size="sm"
                              variant="subtle"
                              color="gray"
                              disabled={isSavingRemark}
                              aria-label="取消编辑备注"
                              onClick={() => setEditingRemarkId(null)}
                            >
                              <Icon name="x" size={12} />
                            </ActionIcon>
                          </div>
                        ) : m.remark ? (
                          <Tooltip label="点击修改备注名称" withArrow openDelay={220}>
                            <button
                              type="button"
                              className="tsw-remark-pill"
                              onClick={() => {
                                setEditingRemarkId(m.id);
                                setRemarkDraft(m.remark);
                              }}
                            >
                              <span>{m.remark}</span>
                              <span className="tsw-remark-edit-icon">
                                <Icon name="edit" size={11} />
                              </span>
                            </button>
                          </Tooltip>
                        ) : (
                          <button
                            type="button"
                            className="tsw-remark-empty-btn"
                            onClick={() => {
                              setEditingRemarkId(m.id);
                              setRemarkDraft('');
                            }}
                          >
                            <span>+ 添加备注</span>
                          </button>
                        )}
                      </Table.Td>

                      <Table.Td>
                        <Stack gap={3} align="flex-start">
                          <button
                            type="button"
                            className="tsw-email-copy-btn"
                            title={`点击复制 ${m.email}`}
                            onClick={() => {
                              void copyToClipboard(m.email).then((ok) => {
                                if (ok) {
                                  setCopiedId(m.id);
                                  window.setTimeout(() => setCopiedId(null), 1200);
                                }
                              });
                            }}
                          >
                            <span className="tsw-email-full">{m.email}</span>
                            <Icon name={copiedId === m.id ? 'check' : 'copy'} size={12} />
                          </button>
                          <span className="tsw-meta-line">
                            <span>{m.hasTotp ? '2FA' : '无 2FA'}</span>
                            {m.hasPickupUrl ? (
                              <>
                                <span className="tsw-meta-sep">·</span>
                                <span>取件 URL</span>
                              </>
                            ) : null}
                            <span className="tsw-meta-sep">·</span>
                            {m.hasValidSession ? (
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
                              <span>需登录</span>
                            )}
                            {m.hasBoundProxy ? (
                              <>
                                <span className="tsw-meta-sep">·</span>
                                <span title={m.boundProxyMasked ?? '已绑定专属固定代理'}>专属代理</span>
                              </>
                            ) : null}
                            {m.hasSub2Json ? (
                              <>
                                <span className="tsw-meta-sep">·</span>
                                <span style={{ color: 'var(--tsw-bamboo-text)' }}>Sub2✓</span>
                              </>
                            ) : null}
                          </span>
                        </Stack>
                      </Table.Td>

                      <Table.Td>
                        {m.workspaces && m.workspaces.length > 0 ? (
                          <div className="tsw-ws-stack">
                            {m.workspaces.map((ws) => {
                              const roleInfo = formatWorkspaceRole(ws.role);
                              return (
                                <Tooltip
                                  key={ws.runId}
                                  label="点击直接查看空间成员、切换所有者/管理员或移除成员（无需重新同步）"
                                  withArrow
                                  openDelay={220}
                                >
                                  <button
                                    type="button"
                                    className="tsw-ws-row-btn"
                                    onClick={() => onOpenDetail(m)}
                                  >
                                    <span className="tsw-ws-name" title={ws.name}>
                                      {ws.name}
                                    </span>
                                    <span className="tsw-meta-line">
                                      <span>{roleInfo.label}</span>
                                      {ws.subscriptionActive != null ? (
                                        <>
                                          <span className="tsw-meta-sep">·</span>
                                          <span
                                            style={{
                                              display: 'inline-flex',
                                              alignItems: 'center',
                                              gap: 4,
                                              color: ws.subscriptionActive
                                                ? 'var(--tsw-bamboo-text)'
                                                : 'var(--tsw-cinnabar-text)',
                                            }}
                                          >
                                            <span
                                              className="tsw-micro-dot"
                                              data-tone={ws.subscriptionActive ? 'ok' : 'err'}
                                            />
                                            {ws.subscriptionActive ? '正常' : '异常'}
                                          </span>
                                        </>
                                      ) : null}
                                      {ws.activeUntil ? (
                                        <>
                                          <span className="tsw-meta-sep">·</span>
                                          {(() => {
                                            const d = daysUntilIso(ws.activeUntil);
                                            const isExpired = d !== null && d <= 0;
                                            const isSoon = d !== null && d > 0 && d <= 3;
                                            return (
                                              <span
                                                style={{
                                                  fontFamily: 'var(--tsw-font-mono)',
                                                  color: isExpired
                                                    ? 'var(--tsw-cinnabar-text)'
                                                    : isSoon
                                                      ? 'var(--tsw-amber-text)'
                                                      : undefined,
                                                  fontWeight: isExpired || isSoon ? 500 : undefined,
                                                }}
                                              >
                                                至 {formatDateOnly(ws.activeUntil)}
                                                {isExpired
                                                  ? ' (已过期)'
                                                  : isSoon
                                                    ? ` (剩${d}天)`
                                                    : ''}
                                              </span>
                                            );
                                          })()}
                                        </>
                                      ) : null}
                                    </span>
                                  </button>
                                </Tooltip>
                              );
                            })}
                          </div>
                        ) : (
                          <Text size="xs" c="dimmed">
                            {meta.discoveryCategory === 'no_workspace'
                              ? '已扫描 · 无 Team 空间'
                              : meta.discoveryCategory === 'not_owner'
                                ? '已扫描 · 非空间所有者'
                                : '尚未同步空间'}
                          </Text>
                        )}
                      </Table.Td>

                      <Table.Td>
                        {m.workspaces && m.workspaces.length > 0 ? (
                          <Stack gap={4} align="flex-start">
                            {m.workspaces.map((ws) => {
                              const rem = workspaceRemainingSeats(ws);
                              const pending = ws.pendingInvitesCount ?? 0;
                              const members = ws.memberCount ?? ws.seatUsed ?? 0;
                              const limit = ws.seatLimit ?? 0;
                              return (
                                <button
                                  key={`seat-${ws.runId}`}
                                  type="button"
                                  className="tsw-child-summary-btn"
                                  onClick={() => onOpenDetail(m)}
                                  title="点击查看空间全部成员、暂缓席位与移除成员"
                                >
                                  <SeatProgressBar
                                    occupied={members}
                                    pending={pending}
                                    limit={limit}
                                    width={56}
                                  />
                                  <span
                                    style={{
                                      display: 'inline-block',
                                      minWidth: 28,
                                      fontFamily: 'var(--tsw-font-mono)',
                                      fontVariantNumeric: 'tabular-nums',
                                      fontSize: 11.5,
                                      fontWeight: rem != null && rem > 0 ? 500 : 400,
                                      color:
                                        rem != null && rem > 0
                                          ? 'var(--tsw-bamboo-text)'
                                          : 'var(--tsw-muted)',
                                    }}
                                  >
                                    空 {rem ?? '—'}
                                  </span>
                                  {pending > 0 ? (
                                    <span
                                      style={{
                                        fontFamily: 'var(--tsw-font-mono)',
                                        fontVariantNumeric: 'tabular-nums',
                                        fontSize: 11.5,
                                        color: 'var(--tsw-amber-text)',
                                      }}
                                    >
                                      暂缓 {pending}
                                    </span>
                                  ) : null}
                                </button>
                              );
                            })}
                          </Stack>
                        ) : (
                          <Text size="xs" c="dimmed">
                            —
                          </Text>
                        )}
                      </Table.Td>

                      <Table.Td>
                        <Stack gap={2} align="flex-start">
                          <span className="tsw-status-dot" style={{ color: st.colorVar }}>
                            {st.label}
                          </span>
                          {m.lastErrorMsg ? (
                            <Tooltip label={m.lastErrorMsg} multiline maw={360} withArrow>
                              <Text
                                size="xs"
                                c={m.status === 'failed' ? 'red' : 'dimmed'}
                                lineClamp={1}
                                style={{ maxWidth: 160 }}
                              >
                                {m.lastErrorMsg}
                              </Text>
                            </Tooltip>
                          ) : m.ownerChildrenCount > 0 ? (
                            <span className="tsw-meta-line" style={{ fontFamily: 'var(--tsw-font-mono)' }}>
                              已设 {m.ownerChildrenCount} 位 Owner
                            </span>
                          ) : null}
                        </Stack>
                      </Table.Td>

                      <Table.Td>
                        <Stack gap={2} align="flex-start" title={`精确导入时间：${formatFullDateTime(m.createdAt)}`}>
                          <span
                            style={{
                              fontFamily: 'var(--tsw-font-mono)',
                              fontVariantNumeric: 'tabular-nums',
                              fontSize: 12,
                              color: 'var(--tsw-text-secondary)',
                            }}
                          >
                            {formatDateTimeMinute(m.createdAt)}
                          </span>
                          <span className="tsw-meta-line">
                            {formatRelativeTime(m.createdAt) || '—'}
                          </span>
                        </Stack>
                      </Table.Td>

                      <Table.Td className="is-actions">
                        <Group gap={2} justify="flex-end" wrap="nowrap">
                          {m.workspaces && m.workspaces.length > 0 ? (
                            <>
                              <Tooltip label="查看空间状态、其他席位账号、移除成员或撤回暂缓邀请">
                                <button
                                  type="button"
                                  className="tsw-ghost-action"
                                  onClick={() => onOpenDetail(m)}
                                >
                                  成员
                                </button>
                              </Tooltip>
                              <Tooltip label="联网刷新该母号最新空间成员、可用席位与暂缓席位">
                                <button
                                  type="button"
                                  className="tsw-ghost-action"
                                  onClick={() => onOpenStudio('discover', [m.id])}
                                >
                                  同步
                                </button>
                              </Tooltip>
                            </>
                          ) : (
                            <Tooltip label="登录母号并扫描其 Team 空间状态与席位">
                              <button
                                type="button"
                                className="tsw-soft-action"
                                onClick={() => onOpenStudio('discover', [m.id])}
                              >
                                发现空间
                              </button>
                            </Tooltip>
                          )}
                          <Tooltip label="弹出窗口现场导入需要邀请的子号（4 段含取件 URL 优先邮箱验证码登录）">
                            <button
                              type="button"
                              className={meta.totalRemainingSeats > 0 ? 'tsw-soft-action' : 'tsw-ghost-action'}
                              onClick={() => onOpenInviteModal(m)}
                            >
                              邀请
                            </button>
                          </Tooltip>
                          <button
                            type="button"
                            className="tsw-ghost-action"
                            onClick={() =>
                              onOpenLogs({ title: `母号 ${m.email}`, motherId: m.id })
                            }
                          >
                            日志
                          </button>
                          <button
                            type="button"
                            className="tsw-ghost-action"
                            onClick={() =>
                              onEditMaterial({
                                kind: 'mother',
                                id: m.id,
                                email: m.email,
                                remark: m.remark,
                                hasTotp: m.hasTotp,
                                hasPickupUrl: m.hasPickupUrl,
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
                <Icon name="mothers" size={22} />
              </div>
              <Text fw={600} size="sm">
                {mothers.length === 0 ? '尚未导入母号' : '当前筛选条件下暂无匹配母号'}
              </Text>
              <Text size="xs" c="dimmed">
                {mothers.length === 0
                  ? '只需导入母号即可查看空间状态、成员、可用席位与暂缓席位；点击「邀请」弹窗现场导入子号即可自动完成邮箱验证码入群与设所有者。'
                  : '可切换上方快捷标签或清空多维筛选条件查看全部母号。'}
              </Text>
              {mothers.length === 0 ? (
                <Button size="xs" leftSection={<Icon name="upload" size={13} />} onClick={onOpenImport}>
                  立即导入母号
                </Button>
              ) : (
                <Button size="xs" variant="default" onClick={resetAllFilters}>
                  重置筛选条件
                </Button>
              )}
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
          onSelectAllFiltered={() => setSelected(new Set(filtered.map((r) => r.item.id)))}
          onClearSelection={() => setSelected(new Set())}
          onPageChange={setPage}
          onPageSizeChange={(nextSize) => {
            setPageSize(nextSize);
            setPage(1);
          }}
        />
      </div>

      {/* 未勾选母号时点击批量发现空间的确认弹窗 */}
      <Modal
        opened={confirmDiscoverIds !== null}
        onClose={() => setConfirmDiscoverIds(null)}
        size={430}
        centered
        radius={12}
        zIndex={300}
        title={
          <Text fw={700} size="sm">
            确认批量发现 / 同步空间
          </Text>
        }
      >
        <Stack gap="md">
          <Text size="sm" c="dimmed" style={{ lineHeight: 1.6 }}>
            当前列表未勾选母号，是否将<b>当前筛选视图下的全部 {confirmDiscoverIds?.length ?? 0} 个母号</b>带入「批量发现空间工作台」同步最新空间状态、成员名单、可用席位与暂缓席位？
          </Text>
          <Group justify="flex-end" gap={8}>
            <Button size="xs" variant="default" onClick={() => setConfirmDiscoverIds(null)}>
              取消
            </Button>
            <Button
              size="xs"
              onClick={() => {
                if (!confirmDiscoverIds) return;
                const ids = confirmDiscoverIds;
                setConfirmDiscoverIds(null);
                onOpenStudio('discover', ids);
              }}
            >
              打开工作台 ({confirmDiscoverIds?.length ?? 0})
            </Button>
          </Group>
        </Stack>
      </Modal>
    </div>
  );
}
