import type { MotherAccountView, MotherWorkspaceSummary, RunStatus } from '../types';

/** 阶段中文标签（用于步骤轨迹、日志终端与状态说明）。 */
export const STAGE_LABELS: Record<string, string> = {
  pending: '等待开始',
  login: '登录认证',
  discover: '发现空间',
  invite: '发送邀请',
  accept: '接受邀请',
  grant_owner: '授予所有者',
  change_role: '修改角色',
  remove_member: '移除成员',
  revoke_invite: '撤回邀请',
  sub2_auth: 'Sub2授权',
  health_check: '账号体检',
  proxy: '代理调度',
  done: '流程完结',
  retry: '单号重试',
  replace: '补位换号',
};

/** 子号存活性 / 封号 / 掉车体检状态语义表。 */
export const HEALTH_STATUS_META: Record<
  string,
  { label: string; tone: 'ok' | 'warn' | 'err' | 'muted' }
> = {
  unknown: { label: '未体检', tone: 'muted' },
  healthy_team: { label: 'Team 在岗', tone: 'ok' },
  dropped_free: { label: '已掉车(Free)', tone: 'warn' },
  banned: { label: '已封禁', tone: 'err' },
  phone_required: { label: '需手机盾', tone: 'warn' },
  invalid_cred: { label: '凭据异常', tone: 'err' },
  error: { label: '体检异常', tone: 'muted' },
};

/** Sub2 授权失败诊断归类表（支持按错误类型筛选与仅重试可恢复失败）。 */
export const SUB2_ERROR_CATEGORY_META: Record<
  string,
  { label: string; recoverable: boolean }
> = {
  proxy_network: { label: '网络 / 代理超时', recoverable: true },
  email_otp: { label: '邮箱接码超时', recoverable: true },
  oauth_failed: { label: 'OAuth 流程异常', recoverable: true },
  phone_required: { label: '需手机验证', recoverable: false },
  invalid_credentials: { label: '凭据 / 2FA 错误', recoverable: false },
  account_banned: { label: '账号封禁 / 受限', recoverable: false },
};

export function isRecoverableSub2Error(code?: string | null): boolean {
  if (!code) return true;
  return SUB2_ERROR_CATEGORY_META[code]?.recoverable ?? true;
}

/** 判断 Sub2 Token 是否已过期或在指定小时数（默认 48h）内即将到期。 */
export function getSub2ExpiryState(
  expiresAt?: string | null,
  withinHours = 48,
): 'none' | 'expired' | 'expiring' | 'valid' {
  if (!expiresAt) return 'none';
  const ts = Date.parse(expiresAt);
  if (Number.isNaN(ts)) return 'none';
  const diffMs = ts - Date.now();
  if (diffMs <= 0) return 'expired';
  if (diffMs <= withinHours * 3600 * 1000) return 'expiring';
  return 'valid';
}

/** 计算距某日期/时间戳剩余天数（负数表示已过期）。 */
export function daysUntilIso(iso?: string | null): number | null {
  if (!iso) return null;
  const ts = Date.parse(iso);
  if (Number.isNaN(ts)) return null;
  return Math.ceil((ts - Date.now()) / (24 * 3600 * 1000));
}

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return '0 B';
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}

/** 子号 Sub2API OAuth 授权实时阶段中文标签。 */
export const SUB2_STEP_LABELS: Record<string, string> = {
  idle: '未开始',
  proxy: '分配代理',
  login: '登录/复用会话',
  authorize: 'PKCE 授权',
  workspace: '绑定空间',
  exchange: '换取 Token',
  done: '已入库',
  failed: '授权失败',
};

/** 空间成员角色语义表（统一前后端中文角色名称与视觉配色）。 */
export const WORKSPACE_ROLE_META: Record<
  string,
  { label: string; fullLabel: string; badgeColor: string; desc: string }
> = {
  owner: {
    label: '所有者',
    fullLabel: '所有者 (Owner)',
    badgeColor: 'teal',
    desc: '空间最高权限 · 账单与全局管理',
  },
  admin: {
    label: '管理员',
    fullLabel: '管理员 (Admin)',
    badgeColor: 'gray',
    desc: '成员邀请与日常空间管理',
  },
  member: {
    label: '普通成员',
    fullLabel: '普通成员 (Member)',
    badgeColor: 'gray',
    desc: '常规席位使用权限',
  },
};

export function formatWorkspaceRole(role?: string | null): {
  label: string;
  fullLabel: string;
  badgeColor: string;
  desc: string;
} {
  const key = (role ?? '').trim().toLowerCase();
  return (
    WORKSPACE_ROLE_META[key] ?? {
      label: role?.trim() || '未知角色',
      fullLabel: role?.trim() || '未知角色',
      badgeColor: 'gray',
      desc: '',
    }
  );
}

/**
 * 轻量多词模糊匹配（同时支持子串包含 + 有序字符模糊匹配，中英文与数字均不区分大小写）。
 * 示例：输入「1 车」或「主力1」均可匹配「美区1号主力车」；输入「alpha」或「alteam」均可匹配「alpha-team@example.com」。
 */
export function fuzzyMatchAny(query: string, targets: (string | null | undefined)[]): boolean {
  const normalized = query.trim().toLowerCase();
  if (!normalized) return true;
  const tokens = normalized.split(/\s+/).filter(Boolean);
  if (!tokens.length) return true;
  const haystacks = targets
    .map((t) => (t ?? '').trim().toLowerCase())
    .filter(Boolean);
  if (!haystacks.length) return false;

  return tokens.every((tok) =>
    haystacks.some((h) => {
      if (h.includes(tok)) return true;
      // 有序子序列模糊匹配（允许跨字匹配备注/邮箱简称）
      let ti = 0;
      for (let hi = 0; hi < h.length && ti < tok.length; hi += 1) {
        if (h[hi] === tok[ti]) ti += 1;
      }
      return ti === tok.length;
    }),
  );
}

/** 流水线与母号状态配色语义表（Obsidian / Zinc 极简高对比）。 */
export const RUN_STATUS_META: Record<string, { label: string; colorVar: string; badgeColor: string }> = {
  pending: { label: '待运行', colorVar: 'var(--tsw-muted)', badgeColor: 'gray' },
  queued: { label: '排队中', colorVar: 'var(--tsw-muted)', badgeColor: 'gray' },
  running: { label: '执行中', colorVar: 'var(--tsw-text)', badgeColor: 'ink' },
  discovered: { label: '已发现空间', colorVar: 'var(--tsw-text-secondary)', badgeColor: 'gray' },
  completed: { label: '全部成Owner', colorVar: 'var(--tsw-bamboo-text)', badgeColor: 'teal' },
  partial: { label: '部分完成', colorVar: 'var(--tsw-amber-text)', badgeColor: 'yellow' },
  failed: { label: '异常失败', colorVar: 'var(--tsw-cinnabar-text)', badgeColor: 'red' },
  skipped: { label: '已跳过', colorVar: 'var(--tsw-amber-text)', badgeColor: 'orange' },
  paused: { label: '已停止', colorVar: 'var(--tsw-muted)', badgeColor: 'gray' },
};

/** 写入剪贴板（兼容无 HTTPS localhost 场景）。 */
export async function copyToClipboard(text: string): Promise<boolean> {
  if (!text) return false;
  try {
    if (navigator.clipboard && window.isSecureContext) {
      await navigator.clipboard.writeText(text);
      return true;
    }
  } catch {
    // fallback below
  }
  try {
    const el = document.createElement('textarea');
    el.value = text;
    el.style.position = 'fixed';
    el.style.opacity = '0';
    document.body.appendChild(el);
    el.select();
    const ok = document.execCommand('copy');
    document.body.removeChild(el);
    return ok;
  } catch {
    return false;
  }
}

export function formatShortTime(iso?: string | null): string {
  if (!iso) return '—';
  const dt = new Date(iso);
  if (Number.isNaN(dt.getTime())) return iso;
  const pad = (n: number) => String(n).padStart(2, '0');
  return `${pad(dt.getMonth() + 1)}-${pad(dt.getDate())} ${pad(dt.getHours())}:${pad(dt.getMinutes())}:${pad(dt.getSeconds())}`;
}

/** 格式化为含年份的紧凑日期时间（YYYY-MM-DD HH:mm），用于导入时间等长周期列表列展示。 */
export function formatDateTimeMinute(iso?: string | null): string {
  if (!iso) return '—';
  const dt = new Date(iso);
  if (Number.isNaN(dt.getTime())) return iso;
  const pad = (n: number) => String(n).padStart(2, '0');
  return `${dt.getFullYear()}-${pad(dt.getMonth() + 1)}-${pad(dt.getDate())} ${pad(dt.getHours())}:${pad(dt.getMinutes())}`;
}

/** 格式化为完整精确时间戳（YYYY-MM-DD HH:mm:ss），用于悬停提示。 */
export function formatFullDateTime(iso?: string | null): string {
  if (!iso) return '—';
  const dt = new Date(iso);
  if (Number.isNaN(dt.getTime())) return iso;
  const pad = (n: number) => String(n).padStart(2, '0');
  return `${dt.getFullYear()}-${pad(dt.getMonth() + 1)}-${pad(dt.getDate())} ${pad(dt.getHours())}:${pad(dt.getMinutes())}:${pad(dt.getSeconds())}`;
}

export function formatClockOnly(iso?: string | null): string {
  if (!iso) return '—';
  const dt = new Date(iso);
  if (Number.isNaN(dt.getTime())) return iso;
  const pad = (n: number) => String(n).padStart(2, '0');
  return `${pad(dt.getHours())}:${pad(dt.getMinutes())}:${pad(dt.getSeconds())}`;
}

export function formatClockMs(iso?: string | null): string {
  if (!iso) return '—';
  const dt = new Date(iso);
  if (Number.isNaN(dt.getTime())) return iso;
  const pad = (n: number, len = 2) => String(n).padStart(len, '0');
  return `${pad(dt.getHours())}:${pad(dt.getMinutes())}:${pad(dt.getSeconds())}.${pad(dt.getMilliseconds(), 3)}`;
}

export function formatDurationMs(ms: number): string {
  if (!Number.isFinite(ms) || ms < 0) return '—';
  const totalSec = Math.floor(ms / 1000);
  if (totalSec < 60) return `${totalSec}s`;
  const min = Math.floor(totalSec / 60);
  const sec = totalSec % 60;
  if (min < 60) return `${min}m ${String(sec).padStart(2, '0')}s`;
  const hr = Math.floor(min / 60);
  return `${hr}h ${String(min % 60).padStart(2, '0')}m`;
}

export function formatRunDuration(
  startedAt?: string | null,
  finishedAt?: string | null,
  nowMs?: number,
): string {
  if (!startedAt) return '—';
  const start = new Date(startedAt).getTime();
  if (Number.isNaN(start)) return '—';
  const end = finishedAt ? new Date(finishedAt).getTime() : (nowMs ?? Date.now());
  if (Number.isNaN(end)) return '—';
  return formatDurationMs(Math.max(0, end - start));
}

export function formatDateOnly(iso?: string | null): string {
  if (!iso) return '—';
  const dt = new Date(iso);
  if (Number.isNaN(dt.getTime())) return iso;
  const pad = (n: number) => String(n).padStart(2, '0');
  return `${dt.getFullYear()}-${pad(dt.getMonth() + 1)}-${pad(dt.getDate())}`;
}

export function formatRelativeTime(iso?: string | null): string {
  if (!iso) return '';
  const dt = new Date(iso);
  if (Number.isNaN(dt.getTime())) return '';
  const diffSec = Math.max(0, Math.floor((Date.now() - dt.getTime()) / 1000));
  if (diffSec < 60) return '刚刚';
  const diffMin = Math.floor(diffSec / 60);
  if (diffMin < 60) return `${diffMin}m前`;
  const diffHour = Math.floor(diffMin / 60);
  if (diffHour < 24) return `${diffHour}h前`;
  const diffDay = Math.floor(diffHour / 24);
  return `${diffDay}d前`;
}

export function workspaceRemainingSeats(ws: {
  seatLimit?: number | null;
  seatUsed?: number | null;
  pendingInvitesCount?: number | null;
  remainingSeats?: number | null;
  snapshot?: { remainingDefaultSeats: number } | null;
}): number | null {
  if (ws.snapshot) return Math.max(0, ws.snapshot.remainingDefaultSeats);
  if (ws.remainingSeats != null) return Math.max(0, ws.remainingSeats);
  if (ws.seatLimit == null || ws.seatUsed == null) return null;
  return Math.max(0, ws.seatLimit - ws.seatUsed - (ws.pendingInvitesCount ?? 0));
}

export type MotherDiscoveryCategory =
  | 'undiscovered'
  | 'available'
  | 'full'
  | 'no_workspace'
  | 'not_owner'
  | 'inactive'
  | 'failed';

export type MotherOwnerCategory = 'none' | 'partial' | 'completed';

export interface MotherComputedMeta {
  discoveredCount: number;
  ownerWorkspaces: MotherWorkspaceSummary[];
  /** 所有已发现空间在籍/已占席位总和 */
  totalSeatUsed: number;
  /** 所有已发现空间总席位上限之和 */
  totalSeatLimit: number;
  /** 所有 Owner 空间剩余可用空位总和（已扣除暂缓席位） */
  totalRemainingSeats: number;
  /** 所有空间暂缓席位（待接受邀请）总和 */
  totalPendingSeats: number;
  hasAvailableSeat: boolean;
  isFullSeat: boolean;
  discoveryCategory: MotherDiscoveryCategory;
  ownerCategory: MotherOwnerCategory;
}

/**
 * 统一计算母号的空间发现分类、剩余空位汇总、暂缓席位汇总与 Owner 进度分类，
 * 供「实时总览」「母号管理」顶部标签、折叠多维筛选器与侧栏速览复用。
 */
export function computeMotherMeta(m: MotherAccountView): MotherComputedMeta {
  const workspaces = m.workspaces ?? [];
  const ownerWorkspaces = workspaces.filter((w) => w.role === 'owner');
  let totalSeatUsed = 0;
  let totalSeatLimit = 0;
  let totalRemainingSeats = 0;
  let totalPendingSeats = 0;
  let knownSeatOwnerWs = 0;
  let hasAvailableSeat = false;
  let allOwnerFull = ownerWorkspaces.length > 0;

  for (const ws of workspaces) {
    totalSeatUsed += ws.memberCount ?? ws.seatUsed ?? 0;
    totalSeatLimit += ws.seatLimit ?? 0;
    totalPendingSeats += ws.pendingInvitesCount ?? 0;
  }

  for (const ws of ownerWorkspaces) {
    const rem = workspaceRemainingSeats(ws);
    if (rem != null) {
      knownSeatOwnerWs += 1;
      totalRemainingSeats += rem;
      if (rem > 0 && ws.errorCode !== 'subscription_inactive') {
        hasAvailableSeat = true;
        allOwnerFull = false;
      }
    } else if (ws.errorCode === 'workspace_full' || ws.errorCode === 'seats_full') {
      // 满席跳过
    } else if (ws.errorCode !== 'subscription_inactive') {
      allOwnerFull = false;
    }
  }

  const isFullSeat =
    ownerWorkspaces.length > 0 &&
    ((knownSeatOwnerWs > 0 && totalRemainingSeats === 0) ||
      allOwnerFull ||
      m.lastErrorCode === 'workspace_full' ||
      m.lastErrorCode === 'seats_full');

  let discoveryCategory: MotherDiscoveryCategory;
  if (workspaces.length > 0) {
    if (ownerWorkspaces.length === 0) {
      discoveryCategory = 'not_owner';
    } else if (ownerWorkspaces.every((w) => w.errorCode === 'subscription_inactive')) {
      discoveryCategory = 'inactive';
    } else if (hasAvailableSeat) {
      discoveryCategory = 'available';
    } else if (isFullSeat) {
      discoveryCategory = 'full';
    } else {
      discoveryCategory = 'available';
    }
  } else if (m.lastErrorCode === 'no_workspace') {
    discoveryCategory = 'no_workspace';
  } else if (m.lastErrorCode === 'not_owner') {
    discoveryCategory = 'not_owner';
  } else if (m.lastErrorCode === 'subscription_inactive') {
    discoveryCategory = 'inactive';
  } else if (m.status === 'failed') {
    discoveryCategory = 'failed';
  } else {
    discoveryCategory = 'undiscovered';
  }

  let ownerCategory: MotherOwnerCategory = 'none';
  if (m.status === 'completed' || (m.ownerChildrenCount > 0 && ownerWorkspaces.every((w) => w.status === 'completed'))) {
    ownerCategory = 'completed';
  } else if (m.ownerChildrenCount > 0 || m.status === 'partial') {
    ownerCategory = 'partial';
  }

  return {
    discoveredCount: workspaces.length,
    ownerWorkspaces,
    totalSeatUsed,
    totalSeatLimit,
    totalRemainingSeats,
    totalPendingSeats,
    hasAvailableSeat,
    isFullSeat,
    discoveryCategory,
    ownerCategory,
  };
}

/** 判断某条流水线在「发现空间」视角下的归类，驱动 Discovery Studio KPI 筛选卡。 */
export function classifyDiscoverRun(run: {
  status: RunStatus;
  platformWorkspaceId?: string | null;
  motherRole?: string | null;
  seatLimit?: number | null;
  seatUsed?: number | null;
  errorCode?: string | null;
}): 'running' | 'queued' | 'available' | 'full' | 'unusable' | 'failed' {
  if (run.status === 'running') return 'running';
  if (run.status === 'queued') return 'queued';
  if (run.status === 'failed' || run.status === 'paused') return 'failed';
  const rem = workspaceRemainingSeats(run);
  const isOwner = run.motherRole === 'owner';
  if (run.platformWorkspaceId && isOwner) {
    if (run.errorCode === 'workspace_full' || run.errorCode === 'seats_full' || rem === 0) {
      return 'full';
    }
    if (run.errorCode === 'subscription_inactive') {
      return 'unusable';
    }
    return 'available';
  }
  return 'unusable';
}
