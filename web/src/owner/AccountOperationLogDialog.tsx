import { useEffect, useState } from 'react';
import createClient from 'openapi-fetch';
import { Badge, Button, Code, Group, Modal, Paper, Stack, Text } from '@mantine/core';
import type { paths } from '../generated/owner';
import StatusBadge from '../shared/StatusBadge';
import ActionNotice from '../shared/ActionNotice';
import ListPagination from '../shared/ListPagination';
import { useRecordCopy } from '../shared/useRecordCopy';
import { OwnerApiError, ownerProblem } from './auth';
import { formatAccountLogs, logDescription, logStage, logStatus, logTime, type AccountLogs, type AccountLogSelection } from './accountOperationLogs';

const api = createClient<paths>({ baseUrl: '', credentials: 'include' });
async function readLogs(selection: AccountLogSelection, page: number, signal?: AbortSignal) {
  const response = await api.GET('/api/owner/v1/batches/{batchId}/accounts/{accountId}/logs', { params: { path: { batchId: selection.batchId, accountId: selection.accountId }, query: { page, page_size: 100 } }, signal: signal ? AbortSignal.any([signal, AbortSignal.timeout(15000)]) : AbortSignal.timeout(15000) });
  if (!response.data) throw new OwnerApiError(response.response.status, response.error);
  return response.data;
}

export default function AccountOperationLogDialog({ selection, onClose }: { selection: AccountLogSelection | null; onClose: () => void }) {
  const [data, setData] = useState<AccountLogs | null>(null);
  const [page, setPage] = useState(1);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState('');
  const [revision, setRevision] = useState(0);
  const [downloading, setDownloading] = useState(false);
  const copier = useRecordCopy();
  const batchId = selection?.batchId; const accountId = selection?.accountId;
  useEffect(() => { setData(null); setPage(1); setError(''); }, [batchId, accountId]);
  useEffect(() => {
    if (!selection) return;
    const current = selection;
    const controller = new AbortController();
    let timer: number | undefined;
    setLoading(true);
    async function load() {
      try { const next = await readLogs(current, page, controller.signal); if (!controller.signal.aborted) { setData(next); setError(''); } }
      catch (error) { if (!controller.signal.aborted) setError(ownerProblem(error).status === 401 ? '登录已失效，请重新登录。' : '日志暂时无法读取，请稍后刷新重试。'); }
      finally { if (!controller.signal.aborted) { setLoading(false); if (page === 1) timer = window.setTimeout(() => void load(), 3000); } }
    }
    void load();
    return () => { controller.abort(); window.clearTimeout(timer); };
  }, [batchId, accountId, page, revision]);

  async function allLogs() {
    if (!selection) throw new Error('日志窗口已关闭');
    const first = await readLogs(selection, 1);
    const items = [...first.items];
    for (let next = 2; (next - 1) * first.pageSize < first.total; next++) {
      const result = await readLogs(selection, next); items.push(...result.items);
    }
    const seen = new Set<string>();
    return formatAccountLogs({ ...first, items: items.filter(item => { if (seen.has(item.id)) return false; seen.add(item.id); return true; }) });
  }
  async function download() {
    if (downloading || !selection) return;
    setDownloading(true);
    try {
      const text = await allLogs(); const url = URL.createObjectURL(new Blob([text], { type: 'text/plain;charset=utf-8' }));
      const link = document.createElement('a'); link.href = url; link.download = `操作日志-${selection.identifier.replace(/[^a-zA-Z0-9@._+-]/g, '_')}.txt`; link.click(); URL.revokeObjectURL(url);
    } catch { setError('日志下载失败，请重试。'); } finally { setDownloading(false); }
  }
  return <Modal opened={Boolean(selection)} onClose={onClose} title={`账号操作日志 · ${selection?.identifier ?? ''}`} size="xl" centered>
    <Stack gap="md">
      <ActionNotice message={error || copier.notice} onClose={() => { setError(''); copier.dismissNotice(); }} />
      <Group justify="space-between" align="flex-start"><Stack gap={3}>
        <Text size="sm">母号：{data?.motherIdentifier ?? '读取中…'}</Text><Text size="sm">空间：{data?.workspaceName ?? '—'} · 执行批次：{data?.batchName ?? '—'}</Text>
        <Text size="xs" c="dimmed">保留最近 {data?.retentionDays ?? 7} 天记录，最新在上；第一页自动刷新。早期任务仅展示已保存的信息。</Text>
      </Stack><Group gap={6}>
        <Button size="xs" variant="default" loading={loading} onClick={() => setRevision(value => value + 1)}>刷新日志</Button>
        <Button size="xs" variant="default" disabled={!data} loading={Boolean(copier.copyingId)} onClick={() => void copier.copy('account-operation-log', allLogs)}>{copier.copiedId ? '已复制' : '复制全部日志'}</Button>
        <Button size="xs" variant="light" disabled={!data} loading={downloading} onClick={() => void download()}>下载日志</Button>
      </Group></Group>
      {!data && loading ? <Text ta="center" py={30}>正在读取日志…</Text> : data?.items.length === 0 ? <Text ta="center" c="dimmed" py={30}>该账号本批次暂无保留中的操作日志。</Text> : null}
      {data?.items.map(item => <Paper key={item.id} withBorder p="sm" radius="md"><Stack gap={6}>
        <Group justify="space-between"><Group gap={8}><Text size="sm" fw={600}>{logStage(item.stage)}</Text><StatusBadge {...logStatus(item.status)} /></Group><Text size="xs" c="dimmed">{logTime(item.occurredAt)}</Text></Group>
        <Text size="sm">{logDescription(item)}</Text>
        <Group gap={6}>{item.httpStatus ? <Badge variant="light" color={item.httpStatus >= 400 ? 'orange' : 'gray'}>HTTP {item.httpStatus}</Badge> : null}{item.attemptNo !== undefined ? <Text size="xs">尝试 {item.attemptNo}{item.maxAttempts ? ` / ${item.maxAttempts}` : ''}</Text> : null}{item.durationMs !== undefined ? <Text size="xs">耗时 {item.durationMs} 毫秒</Text> : null}{item.requestSent !== undefined ? <Text size="xs">变更请求{item.requestSent ? '已发送' : '未发送'}</Text> : null}{item.nextRetryAt ? <Text size="xs">下次重试：{logTime(item.nextRetryAt)}</Text> : null}</Group>
        {item.diagnosticCode ? <Text size="xs">诊断码：<Code>{item.diagnosticCode}</Code></Text> : null}
        <Text size="xs" c="dimmed" style={{ overflowWrap: 'anywhere' }}>事件：{item.eventType} · 阶段：{item.stage}{item.taskId ? ` · 任务编号：${item.taskId}` : ''}{item.correlationId ? ` · 追踪编号：${item.correlationId}` : ''}</Text>
      </Stack></Paper>)}
      {data ? <ListPagination page={page} pageSize={100} total={data.total} disabled={loading} showPageSize={false} onPageChange={setPage} onPageSizeChange={() => {}} /> : null}
    </Stack>
  </Modal>;
}
