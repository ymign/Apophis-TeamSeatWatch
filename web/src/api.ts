import type {
  ActiveProxyLeaseView,
  ActivityRange,
  ActivityTelemetryView,
  AppSettings,
  AuthorizeChildrenSub2Response,
  BatchTaskDetailView,
  BatchTaskSummaryView,
  ChildAccountView,
  ChildMaterialLineResponse,
  CreateBatchPayload,
  DashboardResponse,
  DirectInviteChildrenResponse,
  ExecutionLogView,
  ImportAccountsResult,
  MotherAccountView,
  ProxyConfigView,
  ProxyTestResult,
  SaveProxyConfigPayload,
  SseEvent,
  WorkspaceRunView,
} from './types';

const REMOTE_PASSWORD_KEY = 'tsw2-remote-password';

export function getSavedRemotePassword(): string {
  return sessionStorage.getItem(REMOTE_PASSWORD_KEY) ?? '';
}

export function setSavedRemotePassword(password: string) {
  if (password) {
    sessionStorage.setItem(REMOTE_PASSWORD_KEY, password);
  } else {
    sessionStorage.removeItem(REMOTE_PASSWORD_KEY);
  }
}

export class ApiError extends Error {
  status: number;
  code: string;

  constructor(status: number, code: string, message: string) {
    super(message);
    this.status = status;
    this.code = code;
  }
}

async function request<T>(path: string, init?: RequestInit): Promise<T> {
  const headers = new Headers(init?.headers);
  if (init?.body && !headers.has('Content-Type')) {
    headers.set('Content-Type', 'application/json');
  }
  const pw = getSavedRemotePassword();
  if (pw) {
    headers.set('X-TSW-Password', pw);
  }

  const resp = await fetch(`/api/v1${path}`, { ...init, headers });
  if (!resp.ok) {
    let code = 'request_failed';
    let message = `请求失败 (HTTP ${resp.status})`;
    try {
      const err = (await resp.json()) as { code?: string; message?: string };
      if (err.code) code = err.code;
      if (err.message) message = err.message;
    } catch {
      // ignore parse errors
    }
    throw new ApiError(resp.status, code, message);
  }
  return (await resp.json()) as T;
}

export async function downloadFile(path: string, filename: string, init?: RequestInit) {
  const headers = new Headers(init?.headers);
  if (init?.body && !headers.has('Content-Type')) {
    headers.set('Content-Type', 'application/json');
  }
  const pw = getSavedRemotePassword();
  if (pw) {
    headers.set('X-TSW-Password', pw);
  }

  const resp = await fetch(`/api/v1${path}`, { ...init, headers });
  if (!resp.ok) {
    throw new ApiError(resp.status, 'download_failed', `导出失败 (HTTP ${resp.status})`);
  }
  const blob = await resp.blob();
  const url = URL.createObjectURL(blob);
  const link = document.createElement('a');
  link.href = url;
  link.download = filename;
  link.click();
  window.setTimeout(() => URL.revokeObjectURL(url), 1000);
}

export const api = {
  authStatus: () => request<{ remoteAuthEnabled: boolean }>('/auth/status'),

  dashboard: (params?: { status?: string | undefined; search?: string | undefined }) => {
    const qs = new URLSearchParams();
    if (params?.status) qs.set('status', params.status);
    if (params?.search) qs.set('search', params.search);
    const suffix = qs.toString() ? `?${qs.toString()}` : '';
    return request<DashboardResponse>(`/dashboard${suffix}`);
  },

  telemetryActivity: (params?: { range?: ActivityRange | undefined; motherId?: string | undefined }) => {
    const qs = new URLSearchParams();
    if (params?.range) qs.set('range', params.range);
    if (params?.motherId) qs.set('motherId', params.motherId);
    const suffix = qs.toString() ? `?${qs.toString()}` : '';
    return request<ActivityTelemetryView>(`/telemetry/activity${suffix}`);
  },

  listBatches: (limit = 80) => request<BatchTaskSummaryView[]>(`/batches?limit=${limit}`),

  createBatch: (payload: CreateBatchPayload) =>
    request<BatchTaskDetailView>('/batches', {
      method: 'POST',
      body: JSON.stringify(payload),
    }),

  getBatch: (batchId: string) =>
    request<BatchTaskDetailView>(`/batches/${encodeURIComponent(batchId)}`),

  stopBatch: (batchId: string) =>
    request<BatchTaskDetailView>(`/batches/${encodeURIComponent(batchId)}/stop`, {
      method: 'POST',
    }),

  retryBatchFailed: (batchId: string) =>
    request<BatchTaskDetailView>(`/batches/${encodeURIComponent(batchId)}/retry-failed`, {
      method: 'POST',
    }),

  startPipeline: (payload: { scope: 'all_pending' | 'selected'; mode: 'full' | 'discover_only'; motherIds?: string[] }) =>
    request<{ queuedCount: number; runIds: string[] }>('/pipeline/start', {
      method: 'POST',
      body: JSON.stringify(payload),
    }),

  pausePipeline: () => request<{ paused: boolean }>('/pipeline/pause', { method: 'POST' }),
  resumePipeline: () => request<{ paused: boolean }>('/pipeline/resume', { method: 'POST' }),

  retryRun: (runId: string) =>
    request<WorkspaceRunView>(`/runs/${encodeURIComponent(runId)}/retry`, { method: 'POST' }),

  removeRunMember: (runId: string, payload: { memberId: string; email: string }) =>
    request<WorkspaceRunView>(`/runs/${encodeURIComponent(runId)}/members/remove`, {
      method: 'POST',
      body: JSON.stringify(payload),
    }),

  updateRunMemberRole: (
    runId: string,
    payload: { memberId: string; email: string; role: 'owner' | 'admin' | 'member' },
  ) =>
    request<WorkspaceRunView>(`/runs/${encodeURIComponent(runId)}/members/role`, {
      method: 'POST',
      body: JSON.stringify(payload),
    }),

  revokeRunInvite: (runId: string, payload: { email: string }) =>
    request<WorkspaceRunView>(`/runs/${encodeURIComponent(runId)}/invites/revoke`, {
      method: 'POST',
      body: JSON.stringify(payload),
    }),

  retryChild: (runId: string, childId: string) =>
    request<WorkspaceRunView>(`/runs/${encodeURIComponent(runId)}/children/${encodeURIComponent(childId)}/retry`, {
      method: 'POST',
    }),

  replaceChild: (runId: string, childId: string) =>
    request<WorkspaceRunView>(`/runs/${encodeURIComponent(runId)}/children/${encodeURIComponent(childId)}/replace`, {
      method: 'POST',
    }),

  listLogs: (params?: {
    runId?: string | undefined;
    motherId?: string | undefined;
    childId?: string | undefined;
    level?: string | undefined;
    limit?: number | undefined;
  }) => {
    const qs = new URLSearchParams();
    if (params?.runId) qs.set('runId', params.runId);
    if (params?.motherId) qs.set('motherId', params.motherId);
    if (params?.childId) qs.set('childId', params.childId);
    if (params?.level) qs.set('level', params.level);
    if (params?.limit) qs.set('limit', String(params.limit));
    const suffix = qs.toString() ? `?${qs.toString()}` : '';
    return request<ExecutionLogView[]>(`/logs${suffix}`);
  },

  listMothers: (params?: { search?: string | undefined; status?: string | undefined }) => {
    const qs = new URLSearchParams();
    if (params?.search) qs.set('search', params.search);
    if (params?.status) qs.set('status', params.status);
    const suffix = qs.toString() ? `?${qs.toString()}` : '';
    return request<MotherAccountView[]>(`/mothers${suffix}`);
  },

  importMothers: (content: string, autoStart: boolean) =>
    request<ImportAccountsResult>('/mothers/import', {
      method: 'POST',
      body: JSON.stringify({ content, autoStart }),
    }),

  updateMother: (
    id: string,
    payload: {
      password?: string | undefined;
      totpSecret?: string | undefined;
      clearTotp?: boolean | undefined;
      pickupUrl?: string | undefined;
      clearPickupUrl?: boolean | undefined;
      remark?: string | undefined;
    },
  ) =>
    request<{ ok: boolean }>(`/mothers/${encodeURIComponent(id)}`, {
      method: 'PATCH',
      body: JSON.stringify(payload),
    }),

  inviteMotherChildren: (
    motherId: string,
    payload: { content: string; runId?: string | undefined; childConcurrency?: number | undefined },
  ) =>
    request<DirectInviteChildrenResponse>(`/mothers/${encodeURIComponent(motherId)}/invite-children`, {
      method: 'POST',
      body: JSON.stringify(payload),
    }),

  deleteMothers: (ids: string[]) =>
    request<{ deleted: number }>('/mothers', {
      method: 'DELETE',
      body: JSON.stringify({ ids }),
    }),

  listChildren: (params?: { search?: string | undefined; status?: string | undefined }) => {
    const qs = new URLSearchParams();
    if (params?.search) qs.set('search', params.search);
    if (params?.status) qs.set('status', params.status);
    const suffix = qs.toString() ? `?${qs.toString()}` : '';
    return request<ChildAccountView[]>(`/children${suffix}`);
  },

  importChildren: (content: string) =>
    request<ImportAccountsResult>('/children/import', {
      method: 'POST',
      body: JSON.stringify({ content, autoStart: false }),
    }),

  updateChild: (
    id: string,
    payload: {
      password?: string | undefined;
      totpSecret?: string | undefined;
      clearTotp?: boolean | undefined;
      pickupUrl?: string | undefined;
      clearPickupUrl?: boolean | undefined;
    },
  ) =>
    request<{ ok: boolean }>(`/children/${encodeURIComponent(id)}`, {
      method: 'PATCH',
      body: JSON.stringify(payload),
    }),

  deleteChildren: (ids: string[]) =>
    request<{ deleted: number }>('/children', {
      method: 'DELETE',
      body: JSON.stringify({ ids }),
    }),

  authorizeChildrenSub2: (payload: {
    childIds: string[];
    runId?: string | undefined;
    workspaceId?: string | undefined;
  }) =>
    request<AuthorizeChildrenSub2Response>('/children/sub2/authorize', {
      method: 'POST',
      body: JSON.stringify(payload),
    }),

  stopChildrenSub2: () =>
    request<{ stopped: number }>('/children/sub2/stop', {
      method: 'POST',
    }),

  getChildMaterialLine: (id: string) =>
    request<ChildMaterialLineResponse>(`/children/${encodeURIComponent(id)}/material`),

  getSettings: () => request<AppSettings>('/settings'),
  updateSettings: (payload: {
    defaultSeatsPerWorkspace: number;
    motherConcurrency: number;
    childConcurrency: number;
    proxyMaxRetries: number;
    remoteAuthEnabled?: boolean | undefined;
    remotePassword?: string | undefined;
  }) =>
    request<AppSettings>('/settings', {
      method: 'PUT',
      body: JSON.stringify(payload),
    }),

  getProxyConfig: () => request<ProxyConfigView>('/proxy/config'),
  saveProxyConfig: (payload: SaveProxyConfigPayload) =>
    request<ProxyConfigView>('/proxy/config', {
      method: 'PUT',
      body: JSON.stringify(payload),
    }),
  testProxy: (target?: 'mother' | 'child') =>
    request<ProxyTestResult>(target ? `/proxy/test?target=${target}` : '/proxy/test', {
      method: 'POST',
    }),
  activeProxies: () => request<ActiveProxyLeaseView[]>('/proxy/active'),
};

/** 订阅服务端 SSE 实时事件流，自动重连。 */
export function subscribeEvents(onEvent: (event: SseEvent) => void): () => void {
  const pw = getSavedRemotePassword();
  const url = pw ? `/api/v1/events?token=${encodeURIComponent(pw)}` : '/api/v1/events';
  const es = new EventSource(url);
  es.onmessage = (msg) => {
    try {
      const parsed = JSON.parse(msg.data) as SseEvent;
      onEvent(parsed);
    } catch {
      // ignore keepalive comments
    }
  };
  return () => {
    es.close();
  };
}
