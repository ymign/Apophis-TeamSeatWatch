export type ProxyMode =
  | 'direct'
  | 'cliproxy'
  | 'b2proxy'
  | 'proxy1024'
  | 'custom_template'
  | 'static_list';

export interface AppSettings {
  defaultSeatsPerWorkspace: number;
  motherConcurrency: number;
  childConcurrency: number;
  proxyMaxRetries: number;
  remoteAuthEnabled: boolean;
  remotePasswordSet: boolean;
  autoSub2AfterOwner: boolean;
  autoRefreshSub2Enabled: boolean;
  logRetentionDays: number;
  autoBackupEnabled: boolean;
  sub2ExportNamePrefix: string;
  sub2ExportConcurrency: number;
  sub2ExportPriority: number;
  sub2ExportRateMultiplier: number;
  sub2ExportPrivacyMode: string;
  sub2ExportProxyUrl: string;
  sub2ExportGroupIds: string;
  sub2ApiBaseUrl: string;
  sub2ApiTokenSet: boolean;
}

export type MotherProxyMode = 'direct' | 'local_proxy' | 'same_as_child';

export interface ProxyConfigView {
  motherMode: MotherProxyMode;
  motherLocalProxy: string;
  motherFallbackProxies: string[];
  mode: ProxyMode;
  label: string;
  host: string;
  port: number;
  protocol: 'socks5h' | 'http' | 'https';
  country: string;
  state: string;
  city: string;
  sessionMinutes: number;
  username: string;
  passwordSet: boolean;
  templateMasked: string;
  templateSet: boolean;
  staticCount: number;
  updatedAt: string;
}

export interface SaveProxyConfigPayload {
  motherMode?: MotherProxyMode | undefined;
  motherLocalProxy?: string | undefined;
  motherFallbackProxiesText?: string | undefined;
  mode: ProxyMode;
  label?: string | undefined;
  host?: string | undefined;
  port?: number | undefined;
  protocol?: string | undefined;
  country?: string | undefined;
  state?: string | undefined;
  city?: string | undefined;
  sessionMinutes?: number | undefined;
  username?: string | undefined;
  password?: string | undefined;
  templateUrl?: string | undefined;
  staticProxiesText?: string | undefined;
}

export interface ProxyTestResult {
  ok: boolean;
  mode: string;
  sessionTag: string;
  exitFingerprint?: string | null;
  publicIpMasked?: string | null;
  latencyMs: number;
  message: string;
}

export interface ActiveProxyLeaseView {
  leaseId: string;
  ownerKind: 'mother' | 'child';
  accountEmail: string;
  runId?: string | null;
  mode: string;
  sessionTag: string;
  exitFingerprint: string;
  startedAt: string;
  expiresAt?: string | null;
}

export type MotherStep = 'pending' | 'login' | 'discover' | 'invite' | 'accept' | 'grant_owner' | 'done';
export type RunStatus = 'queued' | 'running' | 'completed' | 'partial' | 'failed' | 'skipped' | 'paused' | 'discovered';
export type ChildStep = 'assigned' | 'invited' | 'accepting' | 'joined' | 'owner';
export type ChildRunStatus = 'pending' | 'running' | 'succeeded' | 'failed' | 'replaced';
export type Sub2Status = 'none' | 'authorizing' | 'ready' | 'failed';
export type Sub2AuthMode = 'auto' | 'refresh_only' | 'full';
export type ChildHealthStatus =
  | 'unknown'
  | 'healthy_team'
  | 'dropped_free'
  | 'banned'
  | 'phone_required'
  | 'invalid_cred'
  | 'error';
export type Sub2Step =
  | 'idle'
  | 'proxy'
  | 'login'
  | 'authorize'
  | 'workspace'
  | 'exchange'
  | 'done'
  | 'failed';

export interface WorkspaceMemberSummary {
  memberId: string;
  email: string;
  role: string;
  seatType: string;
  status: string;
}

export interface WorkspaceSnapshotCache {
  syncedAt: string;
  subscriptionActive: boolean;
  activeUntil?: string | null;
  seatLimit: number;
  seatUsed: number;
  heldSeatsDefault?: number;
  pendingInvitesDefault: number;
  remainingDefaultSeats: number;
  members: WorkspaceMemberSummary[];
  invites: WorkspaceMemberSummary[];
}

export interface MotherWorkspaceSummary {
  runId: string;
  platformWorkspaceId: string;
  name: string;
  role: string;
  seatUsed?: number | null;
  seatLimit?: number | null;
  memberCount?: number | null;
  pendingInvitesCount?: number | null;
  heldSeatsCount?: number | null;
  remainingSeats?: number | null;
  subscriptionActive?: boolean | null;
  activeUntil?: string | null;
  syncedAt?: string | null;
  ownerCount: number;
  targetCount: number;
  invitedCount: number;
  failedCount: number;
  status: string;
  errorCode?: string | null;
  errorMsg?: string | null;
}

export interface MotherAccountView {
  id: string;
  email: string;
  remark: string;
  hasTotp: boolean;
  hasPickupUrl: boolean;
  hasValidSession: boolean;
  sessionExpiresAt?: string | null;
  status: string;
  currentStep: MotherStep;
  workspaceCount: number;
  ownerChildrenCount: number;
  workspaces: MotherWorkspaceSummary[];
  lastErrorCode?: string | null;
  lastErrorMsg?: string | null;
  boundProxyMasked?: string | null;
  hasBoundProxy: boolean;
  sub2Status: Sub2Status;
  sub2Step: Sub2Step;
  hasSub2Json: boolean;
  sub2WorkspaceId?: string | null;
  sub2ExpiresAt?: string | null;
  sub2UpdatedAt?: string | null;
  sub2Error?: string | null;
  sub2ErrorCode?: string | null;
  sub2PushedAt?: string | null;
  createdAt: string;
  updatedAt: string;
}

export interface ChildAccountView {
  id: string;
  email: string;
  remark: string;
  hasTotp: boolean;
  hasPickupUrl: boolean;
  hasValidSession: boolean;
  poolStatus: 'idle' | 'assigned' | 'owner' | 'invalid';
  healthStatus: ChildHealthStatus;
  healthPlanType?: string | null;
  healthCheckedAt?: string | null;
  healthError?: string | null;
  runId?: string | null;
  motherEmail?: string | null;
  workspaceName?: string | null;
  platformWorkspaceId?: string | null;
  childStep?: ChildStep | null;
  childRunStatus?: ChildRunStatus | null;
  errorCode?: string | null;
  errorMsg?: string | null;
  sub2Status: Sub2Status;
  sub2Step: Sub2Step;
  hasSub2Json: boolean;
  sub2WorkspaceId?: string | null;
  sub2ExpiresAt?: string | null;
  sub2UpdatedAt?: string | null;
  sub2Error?: string | null;
  sub2ErrorCode?: string | null;
  sub2PushedAt?: string | null;
  createdAt: string;
  updatedAt: string;
}

export interface WorkspaceRunChildView {
  id: string;
  runId: string;
  childId: string;
  email: string;
  hasTotp: boolean;
  hasPickupUrl: boolean;
  ordinal: number;
  step: ChildStep;
  status: ChildRunStatus;
  platformMemberId?: string | null;
  role: string;
  activeProxyTag?: string | null;
  errorCode?: string | null;
  errorMsg?: string | null;
  sub2Status: Sub2Status;
  sub2Step: Sub2Step;
  hasSub2Json: boolean;
  sub2WorkspaceId?: string | null;
  sub2ExpiresAt?: string | null;
  sub2UpdatedAt?: string | null;
  sub2Error?: string | null;
  sub2ErrorCode?: string | null;
  sub2PushedAt?: string | null;
  updatedAt: string;
}

export interface WorkspaceRunView {
  id: string;
  motherId: string;
  motherEmail: string;
  platformWorkspaceId?: string | null;
  workspaceName?: string | null;
  motherRole?: string | null;
  seatLimit?: number | null;
  seatUsed?: number | null;
  targetCount: number;
  seatMode: SeatMode;
  runMode: 'full' | 'discover_only';
  autoSub2?: boolean;
  step: MotherStep;
  status: RunStatus;
  activeProxyTag?: string | null;
  errorCode?: string | null;
  errorMsg?: string | null;
  startedAt?: string | null;
  finishedAt?: string | null;
  updatedAt: string;
  invitedCount: number;
  joinedCount: number;
  ownerCount: number;
  failedCount: number;
  snapshot?: WorkspaceSnapshotCache | null;
  children: WorkspaceRunChildView[];
}

export interface ExecutionLogView {
  id: number;
  runId?: string | null;
  motherId?: string | null;
  motherEmail?: string | null;
  childId?: string | null;
  childEmail?: string | null;
  scope: 'mother' | 'child' | 'proxy' | 'system';
  stage: string;
  level: 'info' | 'warn' | 'error';
  proxyTag?: string | null;
  httpStatus?: number | null;
  durationMs?: number | null;
  diagnosticCode?: string | null;
  message: string;
  createdAt: string;
}

export interface DashboardStats {
  totalMothers: number;
  pendingMothers: number;
  runningRuns: number;
  completedRuns: number;
  attentionRuns: number;
  idleChildren: number;
  ownerChildren: number;
  totalChildren: number;
  sub2ReadyChildren: number;
  sub2ExpiringChildren: number;
  healthWarnChildren: number;
  expiringMothers: number;
  paused: boolean;
  proxyMode: ProxyMode;
  activeProxyCount: number;
}

export interface DashboardResponse {
  stats: DashboardStats;
  settings: AppSettings;
  runs: WorkspaceRunView[];
}

export interface ImportRowOutcome {
  line: number;
  email: string;
  hasTotp: boolean;
  hasPickupUrl: boolean;
  status: 'imported' | 'updated' | 'duplicate' | 'invalid';
  reason?: string | null;
}

export interface ImportAccountsResult {
  imported: number;
  updated?: number;
  duplicate: number;
  invalid: number;
  withoutTotp: number;
  withPickupUrl: number;
  importedIds: string[];
  rows: ImportRowOutcome[];
}

export interface DirectInviteChildrenResponse {
  batch: BatchTaskDetailView;
  importResult: ImportAccountsResult;
}

export type BatchKind = 'discover' | 'invite_owner';
export type SeatMode = 'cap' | 'fill_all' | 'explicit';

export interface StepTrailEntry {
  stage: string;
  level: 'info' | 'warn' | 'error';
  message: string;
  proxyTag?: string | null;
  durationMs?: number | null;
  createdAt: string;
}

export interface BatchTaskSummaryView {
  id: string;
  kind: BatchKind;
  title: string;
  status: 'running' | 'completed' | 'stopped';
  seatMode: SeatMode;
  targetSeats: number;
  motherConcurrency: number;
  childConcurrency: number;
  totalCount: number;
  runningCount: number;
  queuedCount: number;
  doneCount: number;
  succeededCount: number;
  partialCount: number;
  skippedCount: number;
  failedCount: number;
  availableSeatMothers: number;
  fullSeatMothers: number;
  createdAt: string;
  finishedAt?: string | null;
  updatedAt: string;
}

export interface BatchTaskItemView {
  itemId: string;
  ordinal: number;
  motherId: string;
  run: WorkspaceRunView;
  trail: StepTrailEntry[];
}

export interface BatchTaskDetailView {
  summary: BatchTaskSummaryView;
  items: BatchTaskItemView[];
}

export interface CreateBatchPayload {
  kind: BatchKind;
  title?: string | undefined;
  motherIds: string[];
  seatMode?: SeatMode | undefined;
  targetSeats?: number | undefined;
  motherConcurrency?: number | undefined;
  childConcurrency?: number | undefined;
}

export type SseEvent =
  | { type: 'run_updated'; payload: { run_id: string } }
  | { type: 'log_appended'; payload: ExecutionLogView }
  | { type: 'stats_changed' }
  | { type: 'proxy_changed' };

export type ActivityRange = '1h' | '24h' | '7d';

export interface ActivityBucketView {
  startAt: string;
  events: number;
  errors: number;
  ownerEvents: number;
  avgLatencyMs: number;
}

export interface MotherTelemetryBrief {
  events: number;
  errors: number;
  avgLatencyMs: number;
  lastLatencyMs?: number | null;
  sparkline: number[];
}

export interface ActivityTelemetryView {
  range: ActivityRange;
  motherId?: string | null;
  totalEvents: number;
  errorEvents: number;
  ownerEvents: number;
  avgLatencyMs: number;
  buckets: ActivityBucketView[];
  motherSparklines: Record<string, MotherTelemetryBrief>;
}

export interface AuthorizeChildrenSub2Response {
  startedIds: string[];
  skippedIds: string[];
}

export interface PushSub2Response {
  pushedCount: number;
  endpoint: string;
  message: string;
}

export interface TestSub2ApiResponse {
  ok: boolean;
  endpoint: string;
  latencyMs: number;
  message: string;
}

export interface ChildSub2PreviewResponse {
  email: string;
  json: string;
  workspaceId?: string | null;
  expiresAt?: string | null;
  updatedAt?: string | null;
}

export interface CheckChildrenHealthResponse {
  startedIds: string[];
  skippedIds: string[];
}

export interface BackupFileView {
  filename: string;
  sizeBytes: number;
  createdAt: string;
}

export interface SystemInfoView {
  version: string;
  dataDir: string;
  dbSizeBytes: number;
  logCount: number;
  backups: BackupFileView[];
}

export interface ChildMaterialLineResponse {
  email: string;
  line: string;
}
