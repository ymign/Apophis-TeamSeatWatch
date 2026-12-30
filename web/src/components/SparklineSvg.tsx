import { useEffect, useId, useMemo, useRef, useState } from 'react';
import type { ActivityBucketView, ActivityRange } from '../types';

/**
 * 超轻内嵌微折线（用于 KPI 卡右上角与监控表格行内活跃走势）。
 * 无数据时渲染极淡虚线基线，避免空洞感。
 */
export function InlineSparkline({
  values,
  width = 78,
  height = 22,
}: {
  values: number[];
  width?: number;
  height?: number;
}) {
  const gradId = useId().replace(/:/g, '');
  const points = values.length >= 2 ? values : [0, 0, 0, 0, 0, 0];
  const maxVal = Math.max(...points, 0);

  if (maxVal <= 0) {
    return (
      <svg width={width} height={height} viewBox={`0 0 ${width} ${height}`} aria-hidden="true">
        <line
          x1={2}
          y1={height / 2}
          x2={width - 2}
          y2={height / 2}
          stroke="var(--tsw-border-strong)"
          strokeWidth={1.1}
          strokeDasharray="2.5 2.5"
        />
      </svg>
    );
  }

  const padX = 2;
  const padY = 3;
  const innerW = width - padX * 2;
  const innerH = height - padY * 2;
  const stepX = innerW / Math.max(points.length - 1, 1);

  const coords = points.map((v, idx) => {
    const x = padX + idx * stepX;
    const y = padY + innerH - (v / maxVal) * innerH;
    return { x, y };
  });

  // 平滑三次贝塞尔微折线，消除 12 点折线的锯齿生硬感
  let linePath = `M${coords[0]!.x.toFixed(1)},${coords[0]!.y.toFixed(1)}`;
  for (let i = 1; i < coords.length; i++) {
    const prev = coords[i - 1]!;
    const curr = coords[i]!;
    const midX = (prev.x + curr.x) / 2;
    linePath += ` C${midX.toFixed(1)},${prev.y.toFixed(1)} ${midX.toFixed(1)},${curr.y.toFixed(1)} ${curr.x.toFixed(1)},${curr.y.toFixed(1)}`;
  }
  const areaPath = `${linePath} L${coords[coords.length - 1]!.x.toFixed(1)},${(height - padY).toFixed(1)} L${coords[0]!.x.toFixed(1)},${(height - padY).toFixed(1)} Z`;

  return (
    <svg width={width} height={height} viewBox={`0 0 ${width} ${height}`} aria-hidden="true">
      <defs>
        <linearGradient id={gradId} x1="0" y1="0" x2="0" y2="1">
          <stop offset="0%" stopColor="var(--tsw-text)" stopOpacity="0.1" />
          <stop offset="100%" stopColor="var(--tsw-text)" stopOpacity="0" />
        </linearGradient>
      </defs>
      <path d={areaPath} fill={`url(#${gradId})`} />
      <path
        d={linePath}
        fill="none"
        stroke="var(--tsw-text)"
        strokeOpacity="0.78"
        strokeWidth={1.15}
        strokeLinejoin="round"
        strokeLinecap="round"
      />
    </svg>
  );
}

function formatBucketTick(iso: string, range: ActivityRange): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return '';
  const mm = String(d.getMonth() + 1).padStart(2, '0');
  const dd = String(d.getDate()).padStart(2, '0');
  const hh = String(d.getHours()).padStart(2, '0');
  const mi = String(d.getMinutes()).padStart(2, '0');
  if (range === '7d') return `${mm}/${dd} ${hh}h`;
  return `${hh}:${mi}`;
}

/**
 * 参考图同款极简黑白灰面积走势图（纯 SVG，零第三方图表依赖）：
 * - 基于真实 SQLite execution_logs 时间分桶；
 * - 支持鼠标悬停精确查看各时间桶事件数、Owner 授权数、异常数与均耗 ms。
 */
export function ActivityTrendChart({
  buckets,
  range,
}: {
  buckets: ActivityBucketView[];
  range: ActivityRange;
}) {
  const gradId = useId().replace(/:/g, '');
  const stageRef = useRef<HTMLDivElement | null>(null);
  const [chartWidth, setChartWidth] = useState(960);
  const [hoverIdx, setHoverIdx] = useState<number | null>(null);

  // 实时监听容器真实像素宽度，确保 SVG 1:1 渲染，文字与圆点绝不发生拉伸畸变
  useEffect(() => {
    const el = stageRef.current;
    if (!el) return;
    const sync = () => {
      const next = Math.max(360, Math.floor(el.clientWidth));
      setChartWidth((prev) => (Math.abs(prev - next) >= 2 ? next : prev));
    };
    sync();
    const ro = new ResizeObserver(sync);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const W = chartWidth;
  const H = 152;
  const padL = 34;
  const padR = 12;
  const padT = 14;
  const padB = 24;
  const innerW = W - padL - padR;
  const innerH = H - padT - padB;

  const { maxVal, yTicks, coords, linePath, areaPath } = useMemo(() => {
    const rawMax = Math.max(...buckets.map((b) => b.events), 0);
    // 向上取整到舒展刻度，空数据时使用 4 作为基线刻度
    const ceilMax = rawMax <= 4 ? 4 : Math.ceil(rawMax / 4) * 4;
    const ticks = [ceilMax, Math.round(ceilMax * 0.5), 0];
    const count = Math.max(buckets.length, 1);
    const stepX = count > 1 ? innerW / (count - 1) : innerW;

    const pts = buckets.map((b, i) => ({
      x: padL + i * stepX,
      y: padT + innerH - (b.events / ceilMax) * innerH,
      bucket: b,
    }));

    // 使用平滑三次贝塞尔连接，且控制点严格锁在相邻节点高度内，防止曲线越界
    let line = '';
    if (pts.length === 1) {
      line = `M${pts[0]!.x.toFixed(1)},${pts[0]!.y.toFixed(1)}`;
    } else if (pts.length > 1) {
      line = `M${pts[0]!.x.toFixed(1)},${pts[0]!.y.toFixed(1)}`;
      for (let i = 1; i < pts.length; i++) {
        const prev = pts[i - 1]!;
        const curr = pts[i]!;
        const midX = (prev.x + curr.x) / 2;
        line += ` C${midX.toFixed(1)},${prev.y.toFixed(1)} ${midX.toFixed(1)},${curr.y.toFixed(1)} ${curr.x.toFixed(1)},${curr.y.toFixed(1)}`;
      }
    }

    const area =
      pts.length > 1
        ? `${line} L${pts[pts.length - 1]!.x.toFixed(1)},${(padT + innerH).toFixed(1)} L${pts[0]!.x.toFixed(1)},${(padT + innerH).toFixed(1)} Z`
        : '';

    return {
      maxVal: ceilMax,
      yTicks: ticks,
      coords: pts,
      linePath: line,
      areaPath: area,
    };
  }, [buckets, innerH, innerW]);

  const activePoint = hoverIdx !== null && coords[hoverIdx] ? coords[hoverIdx]! : null;
  const labelStep = Math.max(1, Math.floor(coords.length / 6));

  return (
    <div ref={stageRef} className="tsw-chart-stage" onMouseLeave={() => setHoverIdx(null)}>
      {activePoint ? (
        <div className="tsw-chart-tooltip">
          <span>{formatBucketTick(activePoint.bucket.startAt, range)}</span>
          <span>事件 {activePoint.bucket.events}</span>
          {activePoint.bucket.ownerEvents > 0 ? (
            <span>Owner +{activePoint.bucket.ownerEvents}</span>
          ) : null}
          {activePoint.bucket.errors > 0 ? (
            <span style={{ color: '#fca5a5' }}>异常 {activePoint.bucket.errors}</span>
          ) : null}
          {activePoint.bucket.avgLatencyMs > 0 ? (
            <span>均耗 {activePoint.bucket.avgLatencyMs}ms</span>
          ) : null}
        </div>
      ) : null}

      <svg
        width={W}
        height={H}
        viewBox={`0 0 ${W} ${H}`}
        style={{ display: 'block', width: '100%', height: '100%' }}
      >
        <defs>
          <linearGradient id={gradId} x1="0" y1="0" x2="0" y2="1">
            <stop offset="0%" stopColor="var(--tsw-text)" stopOpacity="0.13" />
            <stop offset="100%" stopColor="var(--tsw-text)" stopOpacity="0.01" />
          </linearGradient>
        </defs>

        {/* 水平参考虚线与 Y 轴刻度 */}
        {yTicks.map((val) => {
          const y = padT + innerH - (val / maxVal) * innerH;
          return (
            <g key={val}>
              <line
                x1={padL}
                y1={y}
                x2={W - padR}
                y2={y}
                stroke="var(--tsw-border)"
                strokeWidth={1}
                strokeDasharray={val === 0 ? undefined : '3 3'}
              />
              <text
                x={padL - 8}
                y={y + 3.5}
                textAnchor="end"
                fill="var(--tsw-muted)"
                fontSize={10.5}
                fontFamily="var(--tsw-font-mono)"
              >
                {val}
              </text>
            </g>
          );
        })}

        {/* 面积与主趋势线 */}
        {areaPath ? <path d={areaPath} fill={`url(#${gradId})`} /> : null}
        {linePath ? (
          <path
            d={linePath}
            fill="none"
            stroke="var(--tsw-text)"
            strokeWidth={1.65}
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        ) : null}

        {/* 存在异常的时间桶微型红点提示 */}
        {coords.map((pt, idx) =>
          pt.bucket.errors > 0 ? (
            <circle
              key={`err-${idx}`}
              cx={pt.x}
              cy={pt.y}
              r={2.8}
              fill="var(--tsw-cinnabar)"
            />
          ) : null,
        )}

        {/* 悬停垂线与高亮节点 */}
        {activePoint ? (
          <g>
            <line
              x1={activePoint.x}
              y1={padT}
              x2={activePoint.x}
              y2={padT + innerH}
              stroke="var(--tsw-border-strong)"
              strokeWidth={1}
              strokeDasharray="2.5 2.5"
            />
            <circle
              cx={activePoint.x}
              cy={activePoint.y}
              r={4}
              fill="var(--tsw-primary)"
              stroke="var(--tsw-bg)"
              strokeWidth={2}
            />
          </g>
        ) : null}

        {/* X 轴时间刻度 */}
        {coords.map((pt, idx) => {
          const isEdge = idx === 0 || idx === coords.length - 1;
          if (!isEdge && idx % labelStep !== 0) return null;
          return (
            <text
              key={`tick-${idx}`}
              x={pt.x}
              y={H - 6}
              textAnchor={idx === 0 ? 'start' : idx === coords.length - 1 ? 'end' : 'middle'}
              fill="var(--tsw-muted)"
              fontSize={10.5}
              fontFamily="var(--tsw-font-mono)"
            >
              {formatBucketTick(pt.bucket.startAt, range)}
            </text>
          );
        })}

        {/* 透明热区，确保鼠标滑过任意位置都能丝滑命中对应时间桶 */}
        {coords.map((pt, idx) => {
          const slotW = coords.length > 1 ? innerW / (coords.length - 1) : innerW;
          return (
            <rect
              key={`hit-${idx}`}
              x={Math.max(padL, pt.x - slotW / 2)}
              y={padT}
              width={slotW}
              height={innerH}
              fill="transparent"
              style={{ cursor: 'crosshair' }}
              onMouseEnter={() => setHoverIdx(idx)}
            />
          );
        })}
      </svg>
    </div>
  );
}
