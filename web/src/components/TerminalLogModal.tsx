import { Button, Group, Modal, SegmentedControl, Text } from '@mantine/core';
import { useEffect, useMemo, useRef, useState } from 'react';
import { api } from '../api';
import { copyToClipboard, formatClockMs, STAGE_LABELS } from '../shared/format';
import type { ExecutionLogView } from '../types';
import { Icon } from './Icons';
import type { LogTarget } from './LogDrawer';

/**
 * macOS 终端风格实时日志弹窗（对标 yhm-gpt--register TokenRefreshStudio 终端日志窗口）：
 * 支持按全部/告警错误/代理链路过滤、实时合并 SSE 日志、一键刷新与一键复制全文。
 */
export function TerminalLogModal({
  target,
  liveLogs,
  onClose,
}: {
  target: LogTarget | null;
  liveLogs: ExecutionLogView[];
  onClose: () => void;
}) {
  const [filter, setFilter] = useState<'all' | 'error' | 'proxy'>('all');
  const [history, setHistory] = useState<ExecutionLogView[]>([]);
  const [loading, setLoading] = useState(false);
  const [copied, setCopied] = useState(false);
  const bodyRef = useRef<HTMLDivElement | null>(null);

  async function load() {
    if (!target) return;
    setLoading(true);
    try {
      const items = await api.listLogs({
        runId: target.runId,
        motherId: target.motherId,
        childId: target.childId,
        limit: 300,
      });
      setHistory(items);
    } finally {
      setLoading(false);
    }
  }

  useEffect(() => {
    if (!target) return;
    setFilter('all');
    setCopied(false);
    void load();
  }, [target?.runId, target?.motherId, target?.childId]);

  const merged = useMemo(() => {
    if (!target) return [];
    const byId = new Map<number, ExecutionLogView>();
    for (const item of history) byId.set(item.id, item);
    for (const item of liveLogs) {
      const matchRun = !target.runId || item.runId === target.runId;
      const matchMother = !target.motherId || item.motherId === target.motherId;
      const matchChild = !target.childId || item.childId === target.childId;
      if (matchRun && matchMother && matchChild) {
        byId.set(item.id, item);
      }
    }
    // 终端视角按时间正序从上往下阅读
    let list = [...byId.values()].sort((a, b) => a.id - b.id);
    if (filter === 'error') {
      list = list.filter((i) => i.level === 'error' || i.level === 'warn');
    } else if (filter === 'proxy') {
      list = list.filter((i) => i.scope === 'proxy' || Boolean(i.proxyTag));
    }
    return list;
  }, [history, liveLogs, target, filter]);

  useEffect(() => {
    if (!bodyRef.current) return;
    bodyRef.current.scrollTop = bodyRef.current.scrollHeight;
  }, [merged.length]);

  const plainLines = useMemo(
    () =>
      merged.map((e) => {
        const parts = [
          `[${formatClockMs(e.createdAt)}]`,
          `[${e.level.toUpperCase()}]`,
          `[${STAGE_LABELS[e.stage] ?? e.stage}]`,
          e.proxyTag ? `[${e.proxyTag}]` : null,
          e.httpStatus ? `[HTTP ${e.httpStatus}]` : null,
          e.durationMs != null ? `[${e.durationMs}ms]` : null,
          e.childEmail ? `(${e.childEmail})` : null,
          e.message,
        ].filter(Boolean);
        return parts.join(' ');
      }),
    [merged],
  );

  async function handleCopy() {
    const ok = await copyToClipboard(plainLines.join('\n'));
    if (ok) {
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1800);
    }
  }

  return (
    <Modal
      opened={target !== null}
      onClose={onClose}
      size={820}
      centered
      padding={0}
      withCloseButton={false}
      closeOnClickOutside={false}
      radius={12}
      zIndex={400}
      styles={{
        content: {
          overflow: 'hidden',
          border: '1px solid #2b3548',
          background: '#0f1623',
        },
        body: {
          padding: 0,
        },
      }}
    >
      <div className="tsw-terminal-shell">
        <div className="tsw-terminal-header">
          <div className="tsw-terminal-title-row">
            <div className="tsw-window-dots" aria-hidden="true">
              <span className="dot-red" />
              <span className="dot-yellow" />
              <span className="dot-green" />
            </div>
            <span className="tsw-terminal-email">{target?.title ?? '运行日志'}</span>
            <span className="tsw-terminal-badge">执行日志终端</span>
          </div>
          <Group gap={8}>
            <SegmentedControl
              size="xs"
              value={filter}
              onChange={(v) => setFilter(v as 'all' | 'error' | 'proxy')}
              data={[
                { value: 'all', label: `全部 (${merged.length})` },
                { value: 'error', label: '告警/错误' },
                { value: 'proxy', label: '代理链路' },
              ]}
              styles={{
                root: { background: '#1c2536' },
                label: { color: '#cbd5e1' },
                indicator: { background: '#2563eb' },
              }}
            />
          </Group>
        </div>

        <div ref={bodyRef} className="tsw-terminal-body">
          {!merged.length ? (
            <div className="tsw-terminal-empty">
              {loading ? '正在加载结构化日志...' : '暂无匹配的执行日志'}
            </div>
          ) : (
            merged.map((entry, idx) => {
              const isHit =
                entry.level === 'info' &&
                /成功|所有者|已接受|发现空间|完成|就绪/.test(entry.message);
              const lineClass =
                entry.level === 'error'
                  ? 'is-err'
                  : entry.level === 'warn'
                    ? 'is-warn'
                    : isHit
                      ? 'is-hit'
                      : '';
              return (
                <div key={entry.id} className={`tsw-terminal-line ${lineClass}`}>
                  <span className="tsw-terminal-ts">{formatClockMs(entry.createdAt)}</span>
                  <span className="tsw-terminal-stage">
                    [{STAGE_LABELS[entry.stage] ?? entry.stage}]
                  </span>
                  {entry.proxyTag ? (
                    <span className="tsw-terminal-proxy">{entry.proxyTag}</span>
                  ) : null}
                  <span>{plainLines[idx]?.split('] ').slice(-1)[0] ?? entry.message}</span>
                  {entry.httpStatus ? (
                    <span className="tsw-terminal-meta">HTTP {entry.httpStatus}</span>
                  ) : null}
                  {entry.durationMs != null ? (
                    <span className="tsw-terminal-meta">{entry.durationMs}ms</span>
                  ) : null}
                </div>
              );
            })
          )}
        </div>

        <div className="tsw-terminal-footer">
          <Text size="xs" c="#94a3b8" ff="monospace">
            共 {merged.length} 行日志 · 实时同步中
          </Text>
          <Group gap={8}>
            <Button
              size="xs"
              variant="subtle"
              color="gray"
              c="#e2e8f0"
              leftSection={<Icon name="refresh" size={13} />}
              loading={loading}
              onClick={() => void load()}
            >
              刷新日志
            </Button>
            <Button
              size="xs"
              variant="light"
              color={copied ? 'teal' : 'blue'}
              leftSection={<Icon name={copied ? 'check' : 'copy'} size={13} />}
              disabled={!merged.length}
              onClick={() => void handleCopy()}
            >
              {copied ? '已复制全文' : '复制全部日志'}
            </Button>
            <Button size="xs" onClick={onClose}>
              关闭
            </Button>
          </Group>
        </div>
      </div>
    </Modal>
  );
}
