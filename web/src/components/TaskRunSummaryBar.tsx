import { useEffect, useMemo, useState } from 'react';
import { formatDurationMs } from '../shared/format';

/**
 * 紧凑任务进度汇总条（对标 yhm-gpt--register TaskRunSummary.vue）：
 * 实时展示进度百分比、总耗时、处理速率、运行中与排队中数量。
 */
export function TaskRunSummaryBar({
  label,
  total,
  done,
  runningCount,
  queuedCount,
  isRunning,
  startedAt,
  finishedAt,
  tone = 'primary',
}: {
  label: string;
  total: number;
  done: number;
  runningCount: number;
  queuedCount: number;
  isRunning: boolean;
  startedAt?: string | null;
  finishedAt?: string | null;
  tone?: 'primary' | 'success' | 'danger';
}) {
  const [nowMs, setNowMs] = useState(() => Date.now());

  useEffect(() => {
    if (!isRunning) return;
    const id = window.setInterval(() => setNowMs(Date.now()), 1000);
    return () => window.clearInterval(id);
  }, [isRunning]);

  const percent = total > 0 ? Math.min(100, Math.round((done / total) * 100)) : 0;

  const { elapsedText, paceText } = useMemo(() => {
    if (!startedAt) return { elapsedText: '0s', paceText: '—' };
    const startMs = new Date(startedAt).getTime();
    if (Number.isNaN(startMs)) return { elapsedText: '0s', paceText: '—' };
    const endMs = !isRunning && finishedAt ? new Date(finishedAt).getTime() : nowMs;
    const diffMs = Math.max(0, endMs - startMs);
    const elapsed = formatDurationMs(diffMs);
    const pace =
      done > 0 && diffMs >= 2000
        ? `${((done / diffMs) * 60000).toFixed(1)} 个/分`
        : '—';
    return { elapsedText: elapsed, paceText: pace };
  }, [startedAt, finishedAt, isRunning, nowMs, done]);

  const barClass =
    tone === 'success'
      ? 'tsw-studio-bar-fill is-success'
      : tone === 'danger'
        ? 'tsw-studio-bar-fill is-danger'
        : 'tsw-studio-bar-fill';

  return (
    <div className="tsw-run-summary">
      <div className="tsw-run-summary-top">
        <div className="tsw-run-summary-left">
          {isRunning ? <span className="tsw-live-dot" aria-hidden="true" /> : null}
          <span className="tsw-run-summary-label">{label}</span>
          <span className="tsw-run-summary-pct">{percent}%</span>
          <span className="tsw-run-summary-sep">·</span>
          <span className="tsw-run-summary-meta">
            已处理 <b>{done}</b> / {total}
          </span>
          {runningCount > 0 || queuedCount > 0 ? (
            <>
              <span className="tsw-run-summary-sep">·</span>
              <span className="tsw-run-summary-meta">
                执行中 <b>{runningCount}</b> · 排队 <b>{queuedCount}</b>
              </span>
            </>
          ) : null}
        </div>
        <div className="tsw-run-summary-right">
          <span>耗时 <b>{elapsedText}</b></span>
          <span>速率 <b>{paceText}</b></span>
        </div>
      </div>
      <div className="tsw-studio-bar-track" role="progressbar" aria-valuenow={percent} aria-valuemin={0} aria-valuemax={100}>
        <div className={barClass} style={{ width: `${percent}%` }} />
      </div>
    </div>
  );
}
