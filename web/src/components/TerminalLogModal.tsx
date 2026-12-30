import { Button, Group, Modal, SegmentedControl, Text, TextInput } from '@mantine/core';
import { useEffect, useMemo, useRef, useState } from 'react';
import { api } from '../api';
import { copyToClipboard, formatClockMs, STAGE_LABELS } from '../shared/format';
import type { ExecutionLogView } from '../types';
import { Icon } from './Icons';
import type { LogTarget } from './LogDrawer';

/**
 * macOS 终端风格实时日志弹窗（对标 yhm-gpt--register TokenRefreshStudio 终端日志窗口）：
 * 支持按全部/告警错误/代理链路过滤、关键词检索、实时合并 SSE 日志、一键刷新与一键复制全文。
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
  const [keyword, setKeyword] = useState('');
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
    setKeyword('');
    setCopied(false);
    void load();
  }, [target?.runId, target?.motherId, target?.childId]);

  // 合并历史与实时 SSE 日志（未过滤全量，供精确展示各标签计数）
  const allMerged = useMemo(() => {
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
    return [...byId.values()].sort((a, b) => a.id - b.id);
  }, [history, liveLogs, target]);

  const counts = useMemo(() => {
    let errorWarn = 0;
    let proxy = 0;
    for (const i of allMerged) {
      if (i.level === 'error' || i.level === 'warn') errorWarn += 1;
      if (i.scope === 'proxy' || Boolean(i.proxyTag)) proxy += 1;
    }
    return { all: allMerged.length, errorWarn, proxy };
  }, [allMerged]);

  const merged = useMemo(() => {
    let list = allMerged;
    if (filter === 'error') {
      list = list.filter((i) => i.level === 'error' || i.level === 'warn');
    } else if (filter === 'proxy') {
      list = list.filter((i) => i.scope === 'proxy' || Boolean(i.proxyTag));
    }
    const q = keyword.trim().toLowerCase();
    if (q) {
      list = list.filter(
        (i) =>
          i.message.toLowerCase().includes(q) ||
          (i.childEmail ?? '').toLowerCase().includes(q) ||
          (i.proxyTag ?? '').toLowerCase().includes(q) ||
          (STAGE_LABELS[i.stage] ?? i.stage).toLowerCase().includes(q),
      );
    }
    return list;
  }, [allMerged, filter, keyword]);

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
      size={880}
      centered
      padding={0}
      withCloseButton={false}
      closeOnClickOutside={false}
      radius={12}
      zIndex={400}
      styles={{
        content: {
          overflow: 'hidden',
          border: '1px solid #26262c',
          background: '#0c0c0e',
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
          <Group gap={8} wrap="wrap">
            <TextInput
              size="xs"
              w={165}
              placeholder="过滤关键词..."
              leftSection={<Icon name="search" size={12} />}
              value={keyword}
              onChange={(e) => setKeyword(e.currentTarget.value)}
              styles={{
                input: {
                  background: '#18181b',
                  borderColor: '#27272a',
                  color: '#f4f4f5',
                  height: 28,
                  minHeight: 28,
                  fontSize: 12,
                },
              }}
            />
            <SegmentedControl
              size="xs"
              value={filter}
              onChange={(v) => setFilter(v as 'all' | 'error' | 'proxy')}
              data={[
                { value: 'all', label: `全部 (${counts.all})` },
                { value: 'error', label: `告警/错误 (${counts.errorWarn})` },
                { value: 'proxy', label: `通道 (${counts.proxy})` },
              ]}
              styles={{
                root: { background: '#18181b', border: '1px solid #27272a' },
                label: { color: '#d4d4d8' },
                indicator: { background: '#2e2e34' },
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
            merged.map((entry) => {
              const isHit =
                entry.level === 'info' &&
                /成功|所有者|已接受|发现空间|完成|就绪|确认/.test(entry.message);
              const lineClass =
                entry.level === 'error'
                  ? 'is-err'
                  : entry.level === 'warn'
                    ? 'is-warn'
                    : isHit
                      ? 'is-hit'
                      : '';
              const levelTag =
                entry.level === 'error' ? 'ERR' : entry.level === 'warn' ? 'WARN' : 'INFO';
              return (
                <div key={entry.id} className={`tsw-terminal-line ${lineClass}`}>
                  <span className="tsw-terminal-ts">{formatClockMs(entry.createdAt)}</span>
                  <span className="tsw-terminal-level">{levelTag}</span>
                  <span className="tsw-terminal-stage">
                    [{STAGE_LABELS[entry.stage] ?? entry.stage}]
                  </span>
                  {entry.proxyTag ? (
                    <span className="tsw-terminal-proxy">{entry.proxyTag}</span>
                  ) : null}
                  <span className="tsw-terminal-msg">
                    {entry.childEmail ? `(${entry.childEmail}) ` : ''}
                    {entry.message}
                  </span>
                  {entry.httpStatus || entry.durationMs != null ? (
                    <span className="tsw-terminal-right">
                      {entry.httpStatus ? (
                        <span className="tsw-terminal-meta">HTTP {entry.httpStatus}</span>
                      ) : null}
                      {entry.durationMs != null ? (
                        <span className="tsw-terminal-meta">{entry.durationMs}ms</span>
                      ) : null}
                    </span>
                  ) : null}
                </div>
              );
            })
          )}
        </div>

        <div className="tsw-terminal-footer">
          <Text size="xs" c="#a1a1aa" ff="monospace">
            显示 {merged.length} / 共 {counts.all} 行日志 · 实时同步中
          </Text>
          <Group gap={8}>
            <Button
              size="xs"
              variant="subtle"
              color="gray"
              c="#e4e4e7"
              leftSection={<Icon name="refresh" size={13} />}
              loading={loading}
              onClick={() => void load()}
            >
              刷新日志
            </Button>
            <Button
              size="xs"
              variant="filled"
              styles={{
                root: {
                  background: copied ? '#059669' : '#27272a',
                  color: '#fafafa',
                  border: '1px solid #3f3f46',
                },
              }}
              leftSection={<Icon name={copied ? 'check' : 'copy'} size={13} />}
              disabled={!merged.length}
              onClick={() => void handleCopy()}
            >
              {copied ? '已复制全文' : '复制全部日志'}
            </Button>
            <Button
              size="xs"
              variant="filled"
              styles={{
                root: {
                  background: '#fafafa',
                  color: '#09090b',
                },
              }}
              onClick={onClose}
            >
              关闭
            </Button>
          </Group>
        </div>
      </div>
    </Modal>
  );
}
