import { Button, Group, Text } from '@mantine/core';
import { useCallback, useEffect, useMemo, useState } from 'react';
import { api } from '../api';
import { Icon } from '../components/Icons';
import { SeatProgressBar } from '../components/SeatProgressBar';
import { ActivityTrendChart, InlineSparkline } from '../components/SparklineSvg';
import {
  computeMotherMeta,
  daysUntilIso,
  formatDateOnly,
  formatRelativeTime,
} from '../shared/format';
import type {
  ActivityRange,
  ActivityTelemetryView,
  BatchKind,
  DashboardStats,
  MotherAccountView,
} from '../types';

const RANGE_OPTIONS: { value: ActivityRange; label: string }[] = [
  { value: '1h', label: '1 小时' },
  { value: '24h', label: '24 小时' },
  { value: '7d', label: '7 天' },
];

function formatLatency(ms?: number | null): string {
  if (!ms || ms <= 0) return '';
  if (ms >= 1000) return `${(ms / 1000).toFixed(1)}s`;
  return `${ms} ms`;
}

/**
 * 默认首页：「实时总览」（对标参考图 Linear / Vercel 极简黑白灰监控工作台）：
 * 1. 顶部 4 格扁平 KPI 概览卡（可用席位 / 已设 Owner / 会话健康 / 执行与通道）；
 * 2. 中段「各母号空间实时负载」监控表（微圆点状态 + 近期活跃折线 + 5px 分段席位进度条 + 底部合计行）；
 * 3. 底部「执行与请求走势」实时趋势图（支持点击上方任意母号行单号聚焦 + 1小时/24小时/7天切换）。
 */
export function OverviewPage({
  mothers,
  stats,
  runningBatchCount,
  revision,
  onOpenImport,
  onOpenStudio,
  onOpenInviteModal,
  onOpenDetail,
  onGoMothers,
  onGoChildren,
}: {
  mothers: MotherAccountView[];
  stats: DashboardStats | null;
  runningBatchCount: number;
  revision: number;
  onOpenImport: () => void;
  onOpenStudio: (kind: BatchKind, motherIds: string[]) => void;
  onOpenInviteModal: (mother: MotherAccountView, runId?: string) => void;
  onOpenDetail: (mother: MotherAccountView) => void;
  onGoMothers: (preset?: string) => void;
  onGoChildren: (tab?: string) => void;
}) {
  const [range, setRange] = useState<ActivityRange>('24h');
  const [focusedMotherId, setFocusedMotherId] = useState<string | null>(null);
  const [telemetry, setTelemetry] = useState<ActivityTelemetryView | null>(null);
  const [loadingTelemetry, setLoadingTelemetry] = useState(false);

  const loadTelemetry = useCallback(async () => {
    setLoadingTelemetry(true);
    try {
      const data = await api.telemetryActivity({
        range,
        motherId: focusedMotherId ?? undefined,
      });
      setTelemetry(data);
    } catch {
      // 静默兜底，避免打断主控台交互
    } finally {
      setLoadingTelemetry(false);
    }
  }, [range, focusedMotherId]);

  useEffect(() => {
    void loadTelemetry();
  }, [loadTelemetry, revision]);

  // 若当前聚焦母号被删除，自动回退全局视图
  useEffect(() => {
    if (focusedMotherId && !mothers.some((m) => m.id === focusedMotherId)) {
      setFocusedMotherId(null);
    }
  }, [focusedMotherId, mothers]);

  const rows = useMemo(() => {
    return mothers.map((item) => {
      const meta = computeMotherMeta(item);
      const primaryWs = item.workspaces[0] ?? null;
      const spark = telemetry?.motherSparklines[item.id] ?? null;
      const occupied =
        primaryWs?.memberCount ?? primaryWs?.seatUsed ?? meta.totalSeatUsed;
      const limit = primaryWs?.seatLimit ?? meta.totalSeatLimit;
      const pending = primaryWs?.pendingInvitesCount ?? meta.totalPendingSeats;
      const remaining = meta.totalRemainingSeats;

      let statusTone: 'ok' | 'warn' | 'err' | 'muted' | 'live' = 'muted';
      let statusLabel = '待发现';
      if (item.status === 'running') {
        statusTone = 'live';
        statusLabel = '执行中';
      } else if (item.status === 'failed' || meta.discoveryCategory === 'failed') {
        statusTone = 'err';
        statusLabel = '异常';
      } else if (meta.discoveryCategory === 'inactive') {
        statusTone = 'warn';
        statusLabel = '订阅异常';
      } else if (meta.discoveryCategory === 'not_owner' || meta.discoveryCategory === 'no_workspace') {
        statusTone = 'warn';
        statusLabel = meta.discoveryCategory === 'not_owner' ? '非所有者' : '无空间';
      } else if (primaryWs) {
        statusTone = 'ok';
        statusLabel = '正常';
      }

      return {
        item,
        meta,
        primaryWs,
        spark,
        occupied,
        limit,
        pending,
        remaining,
        statusTone,
        statusLabel,
      };
    });
  }, [mothers, telemetry]);

  // 全局统计聚合（驱动 4 格 KPI 卡与底部合计行）
  const totals = useMemo(() => {
    let totalOccupied = 0;
    let totalLimit = 0;
    let totalPending = 0;
    let totalRemaining = 0;
    let totalOwners = 0;
    let discoveredSpaces = 0;
    let validSessions = 0;
    let totpCount = 0;
    let pickupCount = 0;
    let totalMotherEvents = 0;

    for (const r of rows) {
      totalOccupied += r.occupied;
      totalLimit += r.limit;
      totalPending += r.pending;
      totalRemaining += r.remaining;
      totalOwners += r.item.ownerChildrenCount;
      discoveredSpaces += r.item.workspaces.length;
      if (r.item.hasValidSession) validSessions += 1;
      if (r.item.hasTotp) totpCount += 1;
      if (r.item.hasPickupUrl) pickupCount += 1;
      totalMotherEvents += r.spark?.events ?? 0;
    }

    return {
      totalOccupied,
      totalLimit,
      totalPending,
      totalRemaining,
      totalOwners,
      discoveredSpaces,
      validSessions,
      totpCount,
      pickupCount,
      totalMotherEvents,
    };
  }, [rows]);

  const bucketSparkValues = useMemo(
    () => (telemetry?.buckets ?? []).map((b) => b.events),
    [telemetry],
  );
  const ownerSparkValues = useMemo(
    () => (telemetry?.buckets ?? []).map((b) => b.ownerEvents),
    [telemetry],
  );

  const focusedMother = useMemo(
    () => (focusedMotherId ? mothers.find((m) => m.id === focusedMotherId) ?? null : null),
    [focusedMotherId, mothers],
  );

  const rangeLabel = RANGE_OPTIONS.find((r) => r.value === range)?.label ?? '24 小时';

  return (
    <div className="tsw-overview-scroll">
      {/* 顶部标题区（统一建筑页眉秩序，仅右上角保留 1 个实心主 CTA） */}
      <div className="tsw-page-header">
        <div>
          <h1 className="tsw-page-title">实时总览</h1>
          <p className="tsw-page-subtitle">
            各母号 Team 空间席位负载、缓存会话与纯协议执行走势，SSE 实时推送
          </p>
        </div>

        <Group gap={6}>
          <button
            type="button"
            className="tsw-ghost-action"
            style={{ height: 29, padding: '0 10px' }}
            disabled={mothers.length === 0}
            onClick={() =>
              onOpenStudio(
                'discover',
                mothers.map((m) => m.id),
              )
            }
          >
            <Icon name="compass" size={13} />
            <span>同步全部空间</span>
          </button>
          <button
            type="button"
            className="tsw-ghost-action"
            style={{ height: 29, padding: '0 10px' }}
            onClick={() => onGoMothers()}
          >
            <Icon name="mothers" size={13} />
            <span>管理母号池</span>
          </button>
          <button
            type="button"
            className="tsw-ghost-action"
            style={{ height: 29, padding: '0 10px' }}
            onClick={() => onGoChildren()}
          >
            <Icon name="children" size={13} />
            <span>子号授权池</span>
          </button>
          <Button
            size="xs"
            leftSection={<Icon name="upload" size={13} />}
            onClick={onOpenImport}
          >
            导入母号
          </Button>
        </Group>
      </div>

      {/* Section 1: 4 格极简扁平 KPI 概览卡（含 Sub2 入库、48h 临期、存活异常与母号到期直达跳转） */}
      <div>
        <div className="tsw-section-title-row">
          <span className="tsw-section-label">核心席位与授权资产</span>
          <span className="tsw-section-hint">
            实时汇总 · {mothers.length} 个母号 · {stats?.totalChildren ?? 0} 个子号
          </span>
        </div>

        <div className="tsw-kpi-grid">
          <div className="tsw-kpi-card">
            <div className="tsw-kpi-top">
              <span className="tsw-kpi-label">可用空位</span>
              <SeatProgressBar
                occupied={totals.totalOccupied}
                pending={totals.totalPending}
                limit={totals.totalLimit}
                showText={false}
                width={54}
              />
            </div>
            <div className="tsw-kpi-value-row">
              <span className="tsw-kpi-value">{totals.totalRemaining}</span>
              <span className="tsw-kpi-unit">/ {totals.totalLimit} 席位</span>
            </div>
            <div className="tsw-kpi-foot">
              <span className="tsw-kpi-foot-main">
                在籍 {totals.totalOccupied} · 暂缓 {totals.totalPending} · 已发现{' '}
                {totals.discoveredSpaces} 空间
              </span>
              {(stats?.expiringMothers ?? 0) > 0 ? (
                <button
                  type="button"
                  className="tsw-kpi-jump"
                  style={{ color: 'var(--tsw-amber-text)' }}
                  onClick={() => onGoMothers('expiring')}
                >
                  <span>临期 / 订阅异常母号 {stats?.expiringMothers}</span>
                  <Icon name="arrow-up-right" size={11} />
                </button>
              ) : (
                <button
                  type="button"
                  className="tsw-kpi-jump"
                  onClick={() => onGoMothers('available')}
                >
                  <span>查看可分配空间</span>
                  <Icon name="arrow-up-right" size={11} />
                </button>
              )}
            </div>
          </div>

          <div className="tsw-kpi-card">
            <div className="tsw-kpi-top">
              <span className="tsw-kpi-label">Sub2 授权入库</span>
              <InlineSparkline values={ownerSparkValues} width={64} height={18} />
            </div>
            <div className="tsw-kpi-value-row">
              <span className="tsw-kpi-value">{stats?.sub2ReadyChildren ?? 0}</span>
              <span className="tsw-kpi-unit">/ {stats?.totalChildren ?? 0} 子号</span>
            </div>
            <div className="tsw-kpi-foot">
              <span className="tsw-kpi-foot-main">
                已设 Owner {stats?.ownerChildren ?? totals.totalOwners} 位
              </span>
              {(stats?.sub2ExpiringChildren ?? 0) > 0 ? (
                <button
                  type="button"
                  className="tsw-kpi-jump"
                  style={{ color: 'var(--tsw-amber-text)' }}
                  onClick={() => onGoChildren('sub2_expiring')}
                >
                  <span>48h 临期 / 过期 {stats?.sub2ExpiringChildren} → 立即续期</span>
                  <Icon name="arrow-up-right" size={11} />
                </button>
              ) : (
                <button
                  type="button"
                  className="tsw-kpi-jump"
                  onClick={() => onGoChildren('sub2_ready')}
                >
                  <span>进入子号 Sub2 授权池</span>
                  <Icon name="arrow-up-right" size={11} />
                </button>
              )}
            </div>
          </div>

          <div className="tsw-kpi-card">
            <div className="tsw-kpi-top">
              <span className="tsw-kpi-label">会话与账号存活性</span>
              <span
                className="tsw-micro-dot"
                data-tone={
                  (stats?.healthWarnChildren ?? 0) > 0
                    ? 'err'
                    : mothers.length === 0
                      ? 'muted'
                      : totals.validSessions === mothers.length
                        ? 'ok'
                        : totals.validSessions > 0
                          ? 'warn'
                          : 'muted'
                }
              />
            </div>
            <div className="tsw-kpi-value-row">
              <span className="tsw-kpi-value">{totals.validSessions}</span>
              <span className="tsw-kpi-unit">/ {mothers.length} 母号有效</span>
            </div>
            <div className="tsw-kpi-foot">
              <span className="tsw-kpi-foot-main">
                2FA {totals.totpCount} · 取件 URL {totals.pickupCount}
              </span>
              {(stats?.healthWarnChildren ?? 0) > 0 ? (
                <button
                  type="button"
                  className="tsw-kpi-jump"
                  style={{ color: 'var(--tsw-cinnabar-text)' }}
                  onClick={() => onGoChildren('health_warn')}
                >
                  <span>存活异常子号 {stats?.healthWarnChildren} → 处理 / 踢出</span>
                  <Icon name="arrow-up-right" size={11} />
                </button>
              ) : (
                <button
                  type="button"
                  className="tsw-kpi-jump"
                  onClick={() => onGoChildren('all')}
                >
                  <span>子号体检全绿 · 过期自动重登</span>
                  <Icon name="arrow-up-right" size={11} />
                </button>
              )}
            </div>
          </div>

          <div className="tsw-kpi-card">
            <div className="tsw-kpi-top">
              <span className="tsw-kpi-label">近 {rangeLabel} 协议事件</span>
              <InlineSparkline values={bucketSparkValues} width={64} height={18} />
            </div>
            <div className="tsw-kpi-value-row">
              <span className="tsw-kpi-value">{telemetry?.totalEvents ?? 0}</span>
              <span className="tsw-kpi-unit">
                {telemetry?.avgLatencyMs ? `均耗 ${formatLatency(telemetry.avgLatencyMs)}` : '次'}
              </span>
            </div>
            <div className="tsw-kpi-foot">
              <span className="tsw-kpi-foot-main">
                运行中任务 {runningBatchCount} · 活跃代理 {stats?.activeProxyCount ?? 0}
              </span>
              <span className="tsw-kpi-foot-sub">
                新增 Owner {telemetry?.ownerEvents ?? 0} · 异常重试 {telemetry?.errorEvents ?? 0}
              </span>
            </div>
          </div>
        </div>
      </div>

      {/* Section 2: 各母号空间实时负载监控表（开放无框，直接呼吸在纯白画布上） */}
      <div>
        <div className="tsw-section-title-row">
          <span className="tsw-section-label">各母号空间实时负载</span>
          <span className="tsw-section-hint">点击任意一行切换下方该空间的执行走势</span>
        </div>

        <div className="tsw-monitor-wrap">
          {rows.length === 0 ? (
            <div className="tsw-empty-box" style={{ minHeight: 150 }}>
              <div className="tsw-empty-icon">
                <Icon name="mothers" size={18} />
              </div>
              <Text size="sm" fw={500}>
                暂未导入母号
              </Text>
              <Text size="xs" c="dimmed">
                点击右上角「导入母号」粘贴账号密码即可开始自动发现与席位监控
              </Text>
              <Button size="xs" mt={4} onClick={onOpenImport}>
                立即导入母号
              </Button>
            </div>
          ) : (
            <table className="tsw-monitor-table">
              <thead>
                <tr>
                  <th>母号 / 空间</th>
                  <th>状态</th>
                  <th>近期活跃 · {rangeLabel}</th>
                  <th>席位（在籍 / 上限）</th>
                  <th className="is-right">可用空位</th>
                  <th className="is-right">已设 Owner</th>
                  <th className="is-right">操作</th>
                </tr>
              </thead>
              <tbody>
                {rows.map((r) => {
                  const isFocused = focusedMotherId === r.item.id;
                  const latText = formatLatency(
                    r.spark?.lastLatencyMs ?? r.spark?.avgLatencyMs,
                  );
                  const wsName = r.primaryWs?.name ?? '尚未发现空间';
                  const activeUntil = r.primaryWs?.activeUntil
                    ? formatDateOnly(r.primaryWs.activeUntil)
                    : null;

                  return (
                    <tr
                      key={r.item.id}
                      className="tsw-monitor-row"
                      data-selected={isFocused || undefined}
                      onClick={() =>
                        setFocusedMotherId((prev) => (prev === r.item.id ? null : r.item.id))
                      }
                    >
                      <td>
                        <div style={{ minWidth: 0 }}>
                          <div style={{ display: 'flex', alignItems: 'center', gap: 7 }}>
                            <span
                              style={{
                                fontWeight: 500,
                                color: 'var(--tsw-text)',
                                fontFamily: r.item.remark
                                  ? 'var(--tsw-font-sans)'
                                  : 'var(--tsw-font-mono)',
                                fontSize: r.item.remark ? 13 : 12,
                                whiteSpace: 'nowrap',
                              }}
                            >
                              {r.item.remark || r.item.email}
                            </span>
                            <span className="tsw-micro-chip" data-active={isFocused || undefined}>
                              {isFocused ? '查看中' : '查看走势'}
                            </span>
                          </div>
                          <div
                            style={{
                              fontSize: 11,
                              color: 'var(--tsw-muted)',
                              marginTop: 2,
                              display: 'flex',
                              alignItems: 'center',
                              gap: 5,
                              whiteSpace: 'nowrap',
                            }}
                          >
                            {r.item.remark ? (
                              <span style={{ fontFamily: 'var(--tsw-font-mono)' }}>
                                {r.item.email}
                              </span>
                            ) : null}
                            {r.item.remark ? <span style={{ opacity: 0.45 }}>·</span> : null}
                            <span>{wsName}</span>
                            {activeUntil ? (
                              <>
                                <span style={{ opacity: 0.45 }}>·</span>
                                {(() => {
                                  const d = daysUntilIso(r.primaryWs?.activeUntil);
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
                                      至 {activeUntil}
                                      {isExpired ? ' (已过期)' : isSoon ? ` (剩${d}天)` : ''}
                                    </span>
                                  );
                                })()}
                              </>
                            ) : null}
                            {r.item.hasSub2Json ? (
                              <>
                                <span style={{ opacity: 0.45 }}>·</span>
                                <span style={{ color: 'var(--tsw-bamboo-text)' }}>Sub2✓</span>
                              </>
                            ) : null}
                          </div>
                        </div>
                      </td>

                      <td>
                        <span className="tsw-dot-chip" data-tone={r.statusTone}>
                          <span className="tsw-micro-dot" data-tone={r.statusTone} />
                          <span>{r.statusLabel}</span>
                          {latText ? (
                            <span
                              style={{
                                fontFamily: 'var(--tsw-font-mono)',
                                opacity: 0.85,
                              }}
                            >
                              {latText}
                            </span>
                          ) : r.primaryWs?.syncedAt ? (
                            <span style={{ opacity: 0.72 }}>
                              {formatRelativeTime(r.primaryWs.syncedAt)}
                            </span>
                          ) : null}
                        </span>
                      </td>

                      <td>
                        <div style={{ display: 'inline-flex', alignItems: 'center', gap: 10 }}>
                          <InlineSparkline
                            values={r.spark?.sparkline ?? []}
                            width={74}
                            height={20}
                          />
                          <div style={{ textAlign: 'right', minWidth: 42 }}>
                            <div
                              style={{
                                fontFamily: 'var(--tsw-font-mono)',
                                fontSize: 12,
                                fontWeight: 500,
                                color: 'var(--tsw-text)',
                              }}
                            >
                              {r.spark?.events ?? 0}
                            </div>
                            <div style={{ fontSize: 10.5, color: 'var(--tsw-muted)' }}>
                              {r.spark && r.spark.errors > 0
                                ? `异常 ${r.spark.errors}`
                                : r.item.hasValidSession
                                  ? '会话有效'
                                  : '待登录'}
                            </div>
                          </div>
                        </div>
                      </td>

                      <td>
                        {r.limit > 0 ? (
                          <SeatProgressBar
                            occupied={r.occupied}
                            pending={r.pending}
                            limit={r.limit}
                          />
                        ) : (
                          <span style={{ color: 'var(--tsw-muted)', fontSize: 12 }}>—</span>
                        )}
                      </td>

                      <td className="is-right">
                        {r.limit === 0 ? (
                          <span style={{ color: 'var(--tsw-muted)' }}>—</span>
                        ) : r.remaining > 0 ? (
                          <span
                            style={{
                              fontFamily: 'var(--tsw-font-mono)',
                              fontWeight: 500,
                              color: 'var(--tsw-bamboo-text)',
                            }}
                          >
                            空 {r.remaining}
                          </span>
                        ) : (
                          <span style={{ color: 'var(--tsw-muted)', fontSize: 12 }}>
                            席位已满{r.pending > 0 ? ` (暂缓 ${r.pending})` : ''}
                          </span>
                        )}
                      </td>

                      <td
                        className="is-right"
                        style={{ fontFamily: 'var(--tsw-font-mono)', fontWeight: 500 }}
                      >
                        {r.item.ownerChildrenCount}
                      </td>

                      <td className="is-right" onClick={(e) => e.stopPropagation()}>
                        <div style={{ display: 'inline-flex', alignItems: 'center', gap: 4 }}>
                          <button
                            type="button"
                            className="tsw-ghost-action"
                            onClick={() => onOpenDetail(r.item)}
                          >
                            成员
                          </button>
                          <button
                            type="button"
                            className={r.remaining > 0 ? 'tsw-soft-action' : 'tsw-ghost-action'}
                            onClick={() => onOpenInviteModal(r.item, r.primaryWs?.runId)}
                          >
                            邀请
                          </button>
                        </div>
                      </td>
                    </tr>
                  );
                })}
              </tbody>

              {/* 底部合计行 */}
              <tfoot>
                <tr className="tsw-monitor-total-row">
                  <td>合计（{rows.length} 个母号）</td>
                  <td style={{ color: 'var(--tsw-muted)', fontWeight: 400, fontSize: 12 }}>
                    有效会话 {totals.validSessions}/{rows.length}
                  </td>
                  <td style={{ fontFamily: 'var(--tsw-font-mono)' }}>
                    {totals.totalMotherEvents} 次事件
                  </td>
                  <td>
                    {totals.totalLimit > 0 ? (
                      <SeatProgressBar
                        occupied={totals.totalOccupied}
                        pending={totals.totalPending}
                        limit={totals.totalLimit}
                      />
                    ) : (
                      '—'
                    )}
                  </td>
                  <td className="is-right" style={{ fontFamily: 'var(--tsw-font-mono)' }}>
                    {totals.totalRemaining}
                  </td>
                  <td className="is-right" style={{ fontFamily: 'var(--tsw-font-mono)' }}>
                    {totals.totalOwners}
                  </td>
                  <td
                    className="is-right"
                    style={{ color: 'var(--tsw-muted)', fontSize: 11.5, fontWeight: 400 }}
                  >
                    暂缓 {totals.totalPending}
                  </td>
                </tr>
              </tfoot>
            </table>
          )}
        </div>
      </div>

      {/* Section 3: 底部实时执行与请求走势图（复刻参考图底部折线卡片） */}
      <div className="tsw-chart-card">
        <div className="tsw-chart-header">
          <div>
            <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
              <span className="tsw-chart-title">
                {focusedMother
                  ? `${focusedMother.remark || focusedMother.email} · 执行走势`
                  : '全局 · 执行与请求走势'}
              </span>
              {focusedMother ? (
                <button
                  type="button"
                  className="tsw-quiet-btn"
                  style={{ height: 22, fontSize: 11 }}
                  onClick={() => setFocusedMotherId(null)}
                >
                  切回全部空间
                </button>
              ) : null}
            </div>
            <div className="tsw-chart-sub">
              按时间分桶聚合真实协议请求、授权事件与异常重试，末点实时更新
              {loadingTelemetry ? ' · 刷新中...' : ''}
            </div>
          </div>

          <div className="tsw-range-tabs" role="tablist" aria-label="走势时间范围">
            {RANGE_OPTIONS.map((opt) => (
              <button
                key={opt.value}
                type="button"
                role="tab"
                aria-selected={range === opt.value}
                className="tsw-range-tab"
                data-active={range === opt.value || undefined}
                onClick={() => setRange(opt.value)}
              >
                {opt.label}
              </button>
            ))}
          </div>
        </div>

        <div className="tsw-chart-metrics-strip">
          <span>
            协议事件<strong>{telemetry?.totalEvents ?? 0}</strong>
          </span>
          <span style={{ opacity: 0.35 }}>·</span>
          <span>
            授予 Owner<strong>{telemetry?.ownerEvents ?? 0}</strong>
          </span>
          <span style={{ opacity: 0.35 }}>·</span>
          <span>
            均耗
            <strong>
              {telemetry?.avgLatencyMs ? formatLatency(telemetry.avgLatencyMs) : '—'}
            </strong>
          </span>
          <span style={{ opacity: 0.35 }}>·</span>
          <span>
            异常
            <strong
              style={{
                color:
                  (telemetry?.errorEvents ?? 0) > 0
                    ? 'var(--tsw-cinnabar-text)'
                    : 'var(--tsw-text)',
              }}
            >
              {telemetry?.errorEvents ?? 0}
            </strong>
          </span>
        </div>

        <ActivityTrendChart buckets={telemetry?.buckets ?? []} range={range} />
      </div>
    </div>
  );
}
