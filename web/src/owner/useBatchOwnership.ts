import { useEffect, useRef, useState } from 'react';
import createClient from 'openapi-fetch';
import type { components, paths } from '../generated/owner';
import { exchangeSelectedWorkspaceToken, getSelectedWorkspaceAccess, mutationHeaders, ownerProblem, OwnerApiError, verifySelectedWorkspace } from './auth';
import { acknowledgeOperationIntent, operationIntent } from './operationIntent';
import type { Batch } from './batchOperations';
import type { StatusTone } from '../shared/StatusBadge';

const api = createClient<paths>({ baseUrl: '', credentials: 'include' });
type Ownership = components['schemas']['BatchMemberOwnership'];

function describe(error: unknown): string {
  const problem = ownerProblem(error);
  const messages: Record<string, string> = {
    workspace_sync_required: '请点击“同步入群状态”，读取最新成员信息。',
    workspace_owner_required: '当前母号必须是空间所有者，管理员无法授予所有者权限。',
    owner_grant_running: '此空间的所有者授权正在执行，请等待结果。',
    owner_grant_member_required: '部分账号尚未确认加入空间，请先同步入群状态。',
    workspace_selection_changed: '成员信息已更新，请同步后重新授予权限。',
    idempotency_conflict: '授权范围已变化，请先刷新原处理结果。',
    acceptance_running: '本轮正在处理邀请或入群，请等待完成。',
  };
  return problem.status === 401 ? '登录已失效，请重新登录。' : messages[problem.code ?? ''] ?? '成员信息处理失败，请刷新后重试。';
}

export function useBatchOwnership(active: boolean, batch: Batch | null, onNotice: (message: string, tone?: StatusTone) => void) {
  const [view, setView] = useState<Ownership | null>(null);
  const [loading, setLoading] = useState(false);
  const [pending, setPending] = useState('');
  const [error, setError] = useState('');
  const [errorTone, setErrorTone] = useState<StatusTone>('error');
  const [revision, setRevision] = useState(0);
  const lock = useRef(false);
  const notice = useRef(onNotice); notice.current = onNotice;
  const batchId = batch?.id;
  async function read(id: string, signal?: AbortSignal) {
    const response = await api.GET('/api/owner/v1/batches/{batchId}/member-ownership', { signal: signal ? AbortSignal.any([signal, AbortSignal.timeout(15000)]) : AbortSignal.timeout(15000), params: { path: { batchId: id } } });
    if (!response.data) throw new OwnerApiError(response.response.status, response.error);
    return response.data;
  }
  useEffect(() => { setView(null); setError(''); }, [batchId]);
  useEffect(() => {
    if (!active || !batchId || pending) return;
    const controller = new AbortController();
    setLoading(true);
    let timer: number | undefined;
    const load = async () => {
      try {
        const value = await read(batchId, controller.signal);
        if (!controller.signal.aborted) { setView(value); setError(''); }
      } catch (error) {
        if (!controller.signal.aborted) {
          const problem = ownerProblem(error);
          const temporary = problem.status !== 401 && problem.code !== 'workspace_sync_required';
          setErrorTone(temporary ? 'warning' : 'error');
          setError(temporary ? '成员进度暂时无法读取，系统会自动重试。' : describe(error));
        }
      } finally {
        if (!controller.signal.aborted) { setLoading(false); timer = window.setTimeout(() => void load(), 3000); }
      }
    };
    void load();
    return () => { controller.abort(); window.clearInterval(timer); };
  }, [active, batchId, pending, revision]);

  async function action(kind: string, execute: () => Promise<void>) {
    if (lock.current || !batch) return;
    lock.current = true; setPending(kind); setError(''); setErrorTone('error'); notice.current('');
    try { await execute(); setRevision(value => value + 1); }
    catch (error) { setError(describe(error)); }
    finally { lock.current = false; setPending(''); }
  }
  async function syncWorkspace(current: Batch) {
      if (!current.motherAccountId) throw new OwnerApiError(409, { code: 'workspace_sync_required' });
      let access = await getSelectedWorkspaceAccess(current.workspaceId, current.motherAccountId!);
      if (access.status !== 'ready' || !access.expiresAt || Date.parse(access.expiresAt) <= Date.now()) access = await exchangeSelectedWorkspaceToken(current.workspaceId, current.motherAccountId!);
      if (access.status !== 'ready') throw new OwnerApiError(409, { code: 'workspace_sync_required' });
      await verifySelectedWorkspace(current.workspaceId, current.motherAccountId!);
      const next = await read(current.id); setView(next); return next;
  }
  async function sync() {
    if (!batch?.motherAccountId) return;
    const current = batch;
    await action('sync', async () => {
      await syncWorkspace(current); notice.current('入群状态与成员权限已同步。', 'success');
    });
  }
  async function grant() {
    if (!batch || view?.batchId !== batch.id || !view.canGrant || !view.verificationId || view.activeCount) return;
    const current = batch;
    await action('grant', async () => {
      const latest = await syncWorkspace(current);
      if (latest.activeCount) throw new OwnerApiError(409, { code: 'owner_grant_running' });
      if (!latest.canGrant || !latest.verificationId) throw new OwnerApiError(409, { code: 'workspace_owner_required' });
      const ids = latest.targets.filter(target => target.memberId && ['member', 'admin'].includes(target.role) && !['queued', 'running'].includes(target.status)).map(target => target.accountId);
      if (!ids.length) { notice.current('当前成员权限已核对，无需重复授权。', 'success'); return; }
      const intent = `owner-grant:${current.id}`;
      const response = await api.POST('/api/owner/v1/batches/{batchId}/owner-grants', {
        params: { path: { batchId: current.id }, header: await mutationHeaders() },
        body: { requestId: operationIntent(intent), confirmed: true, verificationId: latest.verificationId, targetAccountIds: ids },
      });
      if (!response.data) throw new OwnerApiError(response.response.status, response.error);
      acknowledgeOperationIntent(intent); setView(await read(current.id));
      notice.current(`已开始为 ${response.data.queuedCount} 个成员授予所有者权限，系统会自动核对结果。`, 'success');
    });
  }
  async function cancelQueuedGrants() {
    if (!batch || !view?.cancellableGrantCount) return;
    const current = batch;
    await action('cancel-grants', async () => {
      const response = await api.POST('/api/owner/v1/batches/{batchId}/owner-grants/cancel-pending', { params: { path: { batchId: current.id }, header: await mutationHeaders() }, body: { confirmed: true } });
      if (!response.data) throw new OwnerApiError(response.response.status, response.error);
      acknowledgeOperationIntent(`owner-grant:${current.id}`);
      setView(await read(current.id));
      notice.current(`已取消 ${response.data.cancelled} 个尚未发送的授权，可重新核对后重试。`, 'success');
    });
  }
  async function accept() {
    if (!batch || view?.batchId !== batch.id || !view.canAccept || view.acceptanceActiveCount) return;
    const current = batch;
    await action('accept', async () => {
      const intent = `accept-invitations:${current.id}`;
      const response = await api.POST('/api/owner/v1/batches/{batchId}/accept-invitations', {
        params: { path: { batchId: current.id }, header: await mutationHeaders() },
        body: { idempotencyKey: operationIntent(intent), concurrency: 3 },
      });
      if (!response.data) throw new OwnerApiError(response.response.status, response.error);
      acknowledgeOperationIntent(intent);setView(await read(current.id));
      notice.current(`已开始接受 ${response.data.queued} 个账号的邀请。`, 'success');
    });
  }
  return { view, loading, pending, error, errorTone, sync, grant, accept, cancelQueuedGrants, refresh: () => setRevision(value => value + 1) };
}

export type BatchOwnershipState = ReturnType<typeof useBatchOwnership>;
