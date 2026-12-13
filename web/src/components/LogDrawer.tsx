import { Badge, Button, Drawer, Group, Loader, ScrollArea, SegmentedControl, Stack, Text } from '@mantine/core';
import { useEffect, useMemo, useState } from 'react';
import { api } from '../api';
import type { ExecutionLogView } from '../types';
import { Icon } from './Icons';

export interface LogTarget {
  title: string;
  runId?: string;
  motherId?: string;
  childId?: string;
}

const SCOPE_LABELS: Record<string, { label: string; color: string }> = {
  mother: { label: '母号', color: 'jade' },
  child: { label: '子号', color: 'celadon' },
  proxy: { label: '代理', color: 'amber' },
  system: { label: '系统', color: 'gray' },
};

const STAGE_LABELS: Record<string, string> = {
  login: '登录认证',
  discover: '发现空间',
  invite: '发送邀请',
  accept: '接受邀请',
  grant_owner: '授予所有者',
  done: '流程完结',
  retry: '单号重试',
  replace: '补位换号',
};

function formatTimeMs(iso: string): string {
  const dt = new Date(iso);
  if (Number.isNaN(dt.getTime())) return iso;
  const pad = (n: number, len = 2) => String(n).padStart(len, '0');
  return `${pad(dt.getHours())}:${pad(dt.getMinutes())}:${pad(dt.getSeconds())}.${pad(dt.getMilliseconds(), 3)}`;
}

export function LogDrawer({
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
    void load();
  }, [target?.runId, target?.motherId, target?.childId]);

  // 合并历史拉取日志与 SSE 实时推送的新日志（按 id 去重并保持时间倒序）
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
    let list = [...byId.values()].sort((a, b) => b.id - a.id);
    if (filter === 'error') {
      list = list.filter((i) => i.level === 'error' || i.level === 'warn');
    } else if (filter === 'proxy') {
      list = list.filter((i) => i.scope === 'proxy' || Boolean(i.proxyTag));
    }
    return list;
  }, [history, liveLogs, target, filter]);

  return (
    <Drawer
      opened={target !== null}
      onClose={onClose}
      position="right"
      size="lg"
      title={
        <Group gap={10}>
          <Icon name="logs" size={18} />
          <div>
            <Text fw={600} size="sm">
              执行日志时间线
            </Text>
            <Text size="xs" c="dimmed">
              {target?.title}
            </Text>
          </div>
        </Group>
      }
    >
      <Stack gap="md" h="calc(100vh - 96px)">
        <Group justify="space-between">
          <SegmentedControl
            size="xs"
            value={filter}
            onChange={(v) => setFilter(v as 'all' | 'error' | 'proxy')}
            data={[
              { value: 'all', label: `全部 (${merged.length})` },
              { value: 'error', label: '告警与错误' },
              { value: 'proxy', label: '代理链路' },
            ]}
          />
          <Button
            variant="default"
            size="xs"
            leftSection={<Icon name="refresh" size={14} />}
            loading={loading}
            onClick={() => void load()}
          >
            刷新
          </Button>
        </Group>

        <ScrollArea style={{ flex: 1 }} offsetScrollbars>
          {loading && !merged.length ? (
            <Group justify="center" py="xl">
              <Loader size="sm" />
              <Text size="sm" c="dimmed">
                正在加载结构化日志...
              </Text>
            </Group>
          ) : !merged.length ? (
            <Text ta="center" c="dimmed" py="xl" size="sm">
              暂无匹配日志记录
            </Text>
          ) : (
            <Stack gap={10} pr={6}>
              {merged.map((entry) => {
                const scopeInfo = SCOPE_LABELS[entry.scope] ?? { label: '系统', color: 'gray' };
                const levelColor =
                  entry.level === 'error' ? 'cinnabar' : entry.level === 'warn' ? 'amber' : 'bamboo';
                return (
                  <div key={entry.id} className={`tsw-log-entry tsw-log-${entry.level}`}>
                    <Group justify="space-between" gap={8} mb={4} wrap="wrap">
                      <Group gap={6} wrap="wrap">
                        <Text size="xs" ff="monospace" c="dimmed">
                          {formatTimeMs(entry.createdAt)}
                        </Text>
                        <Badge size="xs" color={scopeInfo.color} variant="light">
                          {scopeInfo.label}
                        </Badge>
                        <Badge size="xs" color={levelColor} variant="dot">
                          {STAGE_LABELS[entry.stage] ?? entry.stage}
                        </Badge>
                        {entry.proxyTag ? (
                          <Badge size="xs" color="gray" variant="outline" style={{ fontFamily: 'var(--mantine-font-family-monospace)' }}>
                            {entry.proxyTag}
                          </Badge>
                        ) : null}
                      </Group>
                      <Group gap={6}>
                        {entry.httpStatus ? (
                          <Text size="xs" ff="monospace" c={entry.httpStatus >= 400 ? 'red' : 'dimmed'}>
                            HTTP {entry.httpStatus}
                          </Text>
                        ) : null}
                        {entry.durationMs != null ? (
                          <Text size="xs" ff="monospace" c="dimmed">
                            {entry.durationMs}ms
                          </Text>
                        ) : null}
                      </Group>
                    </Group>
                    <Text size="sm" style={{ lineHeight: 1.5, wordBreak: 'break-word' }}>
                      {entry.message}
                    </Text>
                    {entry.childEmail ? (
                      <Text size="xs" c="dimmed" mt={2} ff="monospace">
                        子号：{entry.childEmail}
                        {entry.diagnosticCode ? ` · 诊断码：${entry.diagnosticCode}` : ''}
                      </Text>
                    ) : entry.diagnosticCode ? (
                      <Text size="xs" c="dimmed" mt={2} ff="monospace">
                        诊断码：{entry.diagnosticCode}
                      </Text>
                    ) : null}
                  </div>
                );
              })}
            </Stack>
          )}
        </ScrollArea>
      </Stack>
    </Drawer>
  );
}
