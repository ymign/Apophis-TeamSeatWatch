import { Tooltip } from '@mantine/core';

/**
 * 极简 5px 分段席位进度条（复刻参考图「可用 / 在池」胶囊细条）：
 * - 翠绿段：当前在籍成员占比；
 * - 琥珀段：暂缓席位（已发待接受邀请）占比；
 * - 浅灰底轨：剩余可用空位。
 */
export function SeatProgressBar({
  occupied,
  pending,
  limit,
  showText = true,
  width = 66,
}: {
  occupied: number;
  pending: number;
  limit: number;
  showText?: boolean;
  width?: number;
}) {
  const safeLimit = Math.max(0, limit);
  const safeOccupied = Math.max(0, Math.min(occupied, safeLimit || occupied));
  const safePending = Math.max(0, pending);
  const remaining = Math.max(0, safeLimit - safeOccupied - safePending);

  const occupiedPct = safeLimit > 0 ? Math.min(100, (safeOccupied / safeLimit) * 100) : 0;
  const pendingPct =
    safeLimit > 0 ? Math.min(Math.max(0, 100 - occupiedPct), (safePending / safeLimit) * 100) : 0;

  return (
    <Tooltip
      label={`在籍 ${safeOccupied} · 暂缓 ${safePending} · 可用空位 ${remaining} / 总上限 ${safeLimit}`}
      withArrow
      openDelay={120}
    >
      <span className="tsw-seat-bar-wrap">
        {showText ? (
          <span className="tsw-seat-bar-num">
            {safeOccupied}/{safeLimit}
          </span>
        ) : null}
        <span className="tsw-seat-bar-track" style={{ width }}>
          {occupiedPct > 0 ? (
            <span className="tsw-seat-bar-seg is-occupied" style={{ width: `${occupiedPct}%` }} />
          ) : null}
          {pendingPct > 0 ? (
            <span className="tsw-seat-bar-seg is-pending" style={{ width: `${pendingPct}%` }} />
          ) : null}
        </span>
      </span>
    </Tooltip>
  );
}
