import type {
  ActiveProxyLeaseView,
  ActivityRange,
  ActivityTelemetryView,
  AppSettings,
  AuthorizeChildrenSub2Response,
  BackupFileView,
  BatchTaskDetailView,
  BatchTaskSummaryView,
  CheckChildrenHealthResponse,
  ChildAccountView,
  ChildMaterialLineResponse,
  ChildSub2PreviewResponse,
  CreateBatchPayload,
  DashboardResponse,
  DirectInviteChildrenResponse,
  ExecutionLogView,
  ImportAccountsResult,
  MotherAccountView,
  ProxyConfigView,
  ProxyTestResult,
  PushSub2Response,
  SaveProxyConfigPayload,
  SseEvent,
  Sub2AuthMode,
  SystemInfoView,
  TestSub2ApiResponse,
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
    stage?: string | undefined;
    limit?: number | undefined;
  }) => {
    const qs = new URLSearchParams();
    if (params?.runId) qs.set('runId', params.runId);
    if (params?.motherId) qs.set('motherId', params.motherId);
    if (params?.childId) qs.set('childId', params.childId);
    if (params?.level) qs.set('level', params.level);
    if (params?.stage) qs.set('stage', params.stage);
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

  importMothers: (content: string, autoStart: boolean, updateExisting = false) =>
    request<ImportAccountsResult>('/mothers/import', {
      method: 'POST',
      body: JSON.stringify({ content, autoStart, updateExisting }),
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
      boundProxyUrl?: string | undefined;
      clearBoundProxy?: boolean | undefined;
    },
  ) =>
    request<{ ok: boolean }>(`/mothers/${encodeURIComponent(id)}`, {
      method: 'PATCH',
      body: JSON.stringify(payload),
    }),

  inviteMotherChildren: (
    motherId: string,
    payload: {
      content: string;
      runId?: string | undefined;
      childConcurrency?: number | undefined;
      autoSub2?: boolean | undefined;
    },
  ) =>
    request<DirectInviteChildrenResponse>(`/mothers/${encodeURIComponent(motherId)}/invite-children`, {
      method: 'POST',
      body: JSON.stringify(payload),
    }),

  authorizeMotherSub2: (
    motherId: string,
    payload?: { workspaceId?: string | undefined; mode?: Sub2AuthMode | undefined },
  ) =>
    request<{ ok: boolean }>(`/mothers/${encodeURIComponent(motherId)}/sub2/authorize`, {
      method: 'POST',
      body: JSON.stringify(payload ?? {}),
    }),

  pushMotherSub2: (motherId: string) =>
    request<PushSub2Response>(`/mothers/${encodeURIComponent(motherId)}/sub2/push`, {
      method: 'POST',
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

  importChildren: (content: string, updateExisting = false) =>
    request<ImportAccountsResult>('/children/import', {
      method: 'POST',
      body: JSON.stringify({ content, autoStart: false, updateExisting }),
    }),

  updateChild: (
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
    mode?: Sub2AuthMode | undefined;
  }) =>
    request<AuthorizeChildrenSub2Response>('/children/sub2/authorize', {
      method: 'POST',
      body: JSON.stringify(payload),
    }),

  stopChildrenSub2: () =>
    request<{ stopped: number }>('/children/sub2/stop', {
      method: 'POST',
    }),

  pushChildrenSub2: (payload: {
    childIds?: string[] | undefined;
    runId?: string | undefined;
    motherId?: string | undefined;
  }) =>
    request<PushSub2Response>('/children/sub2/push', {
      method: 'POST',
      body: JSON.stringify(payload),
    }),

  checkChildrenHealth: (childIds: string[]) =>
    request<CheckChildrenHealthResponse>('/children/health/check', {
      method: 'POST',
      body: JSON.stringify({ childIds }),
    }),

  stopChildrenHealth: () =>
    request<{ stopped: number }>('/children/health/stop', {
      method: 'POST',
    }),

  getChildrenHealthStatus: () =>
    request<{ activeCount: number }>('/children/health/status'),

  getChildMaterialLine: (id: string) =>
    request<ChildMaterialLineResponse>(`/children/${encodeURIComponent(id)}/material`),

  previewChildSub2Json: (id: string) =>
    request<ChildSub2PreviewResponse>(`/children/${encodeURIComponent(id)}/sub2/preview`),

  evictChildFromWorkspace: (id: string) =>
    request<WorkspaceRunView>(`/children/${encodeURIComponent(id)}/evict-workspace`, {
      method: 'POST',
    }),

  testSub2ApiConnection: (payload?: {
    baseUrl?: string | undefined;
    adminToken?: string | undefined;
  }) =>
    request<TestSub2ApiResponse>('/settings/sub2api/test', {
      method: 'POST',
      body: JSON.stringify(payload ?? {}),
    }),

  getSettings: () => request<AppSettings>('/settings'),
  updateSettings: (payload: {
    defaultSeatsPerWorkspace: number;
    motherConcurrency: number;
    childConcurrency: number;
    proxyMaxRetries: number;
    remoteAuthEnabled?: boolean | undefined;
    remotePassword?: string | undefined;
    autoSub2AfterOwner?: boolean | undefined;
    autoRefreshSub2Enabled?: boolean | undefined;
    logRetentionDays?: number | undefined;
    autoBackupEnabled?: boolean | undefined;
    sub2ExportNamePrefix?: string | undefined;
    sub2ExportConcurrency?: number | undefined;
    sub2ExportPriority?: number | undefined;
    sub2ExportRateMultiplier?: number | undefined;
    sub2ExportPrivacyMode?: string | undefined;
    sub2ExportProxyUrl?: string | undefined;
    sub2ExportGroupIds?: string | undefined;
    sub2ApiBaseUrl?: string | undefined;
    sub2ApiToken?: string | undefined;
    clearSub2ApiToken?: boolean | undefined;
  }) =>
    request<AppSettings>('/settings', {
      method: 'PUT',
      body: JSON.stringify(payload),
    }),

  getSystemInfo: () => request<SystemInfoView>('/system/info'),
  cleanupSystemLogs: (retentionDays?: number) =>
    request<{ deleted: number; remaining: number; retentionDays: number }>('/system/logs/cleanup', {
      method: 'POST',
      body: JSON.stringify({ retentionDays }),
    }),
  createHotBackup: () =>
    request<BackupFileView>('/system/backups/create', {
      method: 'POST',
    }),
  restoreBackupBundle: (payload: { passphrase: string; bundleBase64: string }) =>
    request<{ ok: boolean; message: string }>('/system/backups/restore-bundle', {
      method: 'POST',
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
