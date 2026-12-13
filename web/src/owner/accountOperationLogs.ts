import type { components } from '../generated/owner';
import type { StatusTone } from '../shared/StatusBadge';

export type AccountLogs = components['schemas']['BatchAccountLogs'];
export type AccountLog = components['schemas']['BatchAccountLogEntry'];
export type AccountLogSelection = { batchId: string; accountId: string; identifier: string };

const stages: Record<string, string> = { send_invitation: '发送邀请', recipient_login: '子号网页登录', request_join: '申请加入', accept_join: '接受邀请', accept_invitation: '接受邀请入群', membership_reconcile: '核对邀请与成员', before_platform_request: '任务准备', owner_grant: '授予所有者', owner_grant_reconcile: '核对所有者权限', oauth_login: '历史授权步骤', crash_recovery: '中断恢复' };
const statuses: Record<string, { label: string; tone: StatusTone }> = {
  queued: { label: '等待执行', tone: 'gray' }, running: { label: '执行中', tone: 'indigo' }, retry_wait: { label: '等待自动重试', tone: 'indigo' },
  succeeded: { label: '已确认', tone: 'success' }, invited: { label: '邀请已确认', tone: 'success' }, already_owner: { label: '已是所有者', tone: 'success' },
  failed: { label: '未完成', tone: 'error' }, blocked: { label: '已暂停', tone: 'warning' }, unknown: { label: '结果待确认', tone: 'warning' }, interrupted: { label: '任务中断', tone: 'warning' },
};
const diagnostics: Record<string, string> = {
  owner_grant_waiting_egress: '等待代理验证或可用连接，授权请求尚未发送', owner_grant_dispatch_error: '后台队列调度异常，授权请求尚未发送', owner_grant_cancelled: '已取消尚未发送的授权，可以重新核对并重试',
  invitation_confirming: '邀请已发送，正在核对平台结果', invitation_unconfirmed: '尚未确认邀请结果', invitation_rejected: '平台拒绝邀请', invitation_retrying: '连接或读取失败，准备重试未发送步骤',
  invitation_accept_confirming: '正在自动核对入群状态', invitation_accept_unsent: '接受请求尚未发送，多次连接失败', invitation_accept_rejected: '平台拒绝接受邀请', invitation_accept_unconfirmed: '接受请求结果尚未确认',
  membership_unknown: '成员名单读取不完整', member_not_confirmed: '尚未确认目标成员', seat_type_mismatch: '实际席位与选择的席位不符', reconciliation_attempts_exhausted: '已达到本轮自动核对次数，仍未确认结果',
  recipient_login_failed: '子号网页登录失败', recipient_login_timeout: '子号网页登录超时', recipient_login_retrying: '网页登录遇到临时网络错误，等待重试', recipient_identity_mismatch: '登录身份与所选子号不一致',
  recipient_logging_in: '正在登录子号或复用有效会话', recipient_requesting_join: '已登录，正在申请加入空间', recipient_accepting_invitation: '已登录，正在接受邀请',
  recipient_login_invalid_credentials: '平台明确拒绝了密码或2FA', recipient_login_missing_credentials: '密码或2FA资料缺失', recipient_login_browser_challenge: '平台浏览器验证未通过',
  network_timeout: '网络请求超时', network_error: '网络连接失败', platform_browser_challenge: '平台要求浏览器验证', platform_access_denied: '平台拒绝访问', platform_rate_limited: '平台限制请求频率', platform_unavailable: '平台暂时不可用', login_request_failed: '网页登录请求未完成',
  owner_grant_verifying: '角色变更已发送，正在核对所有者身份', owner_grant_unconfirmed: '多次核对后仍未确认所有者身份', owner_grant_rejected: '平台拒绝角色变更', owner_grant_permission_denied: '母号无权授予所有者', owner_grant_authority_changed: '母号或空间凭据已变化', owner_grant_member_not_confirmed: '成员身份未通过核对', owner_grant_member_read_retry: '成员列表暂不可读，等待自动重试', owner_grant_member_read_failed: '多次读取成员列表失败', owner_grant_transport_unknown: '授权响应未返回，结果不确定', owner_grant_response_incomplete: '授权响应不完整', owner_grant_egress_changed: '授权期间网络出口变化',
  seat_capacity_exceeded: '普通席位已满，邀请未发送', premium_capacity_exceeded: '高级席位已满，邀请未发送', seat_capacity_unknown: '尚未读取到普通席位容量', premium_capacity_unknown: '尚未读取到高级席位容量', workspace_subscription_delinquent: '空间订阅账单逾期', workspace_authority_changed: '母号或空间连接已变化', proxy_egress_drift: '网络出口发生变化', transport_failure: '请求未取得完整响应', incomplete_response: '响应不完整', lease_lost: '任务租约失效，需恢复或核对', credential_invalid: '账号登录资料不可用', platform_credential_unavailable: '账号凭据无法读取',
};

export function logStage(stage: string) { return stages[stage] ?? '其他处理步骤'; }
export function logStatus(status: string) { return statuses[status] ?? { label: '过程记录', tone: 'gray' as const }; }
export function logTime(value: string) { const date = new Date(value); return Number.isNaN(date.getTime()) ? '时间未知' : new Intl.DateTimeFormat('zh-CN', { year: 'numeric', month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit', second: '2-digit', fractionalSecondDigits: 3, hour12: false }).format(date); }

export function logDescription(item: AccountLog): string {
  const messages: string[] = [];
  if (item.eventType === 'operation.current_state') messages.push('当前保存的处理状态');
  else if (item.eventType === 'operation.queued' || item.eventType === 'join.operation_authorized') messages.push('任务已进入队列');
  else if (item.eventType === 'task.started') messages.push('任务开始执行');
  else if (item.eventType === 'operation.invitation_confirmed') messages.push('已确认空间中存在邀请');
  else if (item.eventType === 'operation.member_confirmed') messages.push('已确认账号加入空间');
  if (item.diagnosticCode) messages.push(diagnostics[item.diagnosticCode] ?? '请结合诊断码和请求回执排查');
  if (item.membershipComplete !== undefined) messages.push(item.membershipComplete ? '成员名单已完整读取' : '成员名单未完整读取');
  if (item.memberPresent !== undefined) messages.push(item.memberPresent ? '已找到目标成员' : '未找到目标成员');
  if (item.invitationPresent !== undefined) messages.push(item.invitationPresent ? '目标邀请仍存在' : '未读取到目标邀请');
  if (item.recipientRequestSent !== undefined) messages.push(`申请加入：${item.recipientRequestConfirmed ? '已收到成功回执' : item.recipientRequestSent ? '已发送，回执未确认' : '未发送'}`);
  if (item.recipientAcceptSent !== undefined) messages.push(`接受邀请：${item.recipientAcceptSent ? '已发送' : '未发送'}`);
  if (!messages.length) messages.push(item.status === 'succeeded' || item.status === 'already_owner' ? '本阶段已完成核对' : item.status === 'retry_wait' ? '等待下一次自动核对' : '阶段处理记录');
  return messages.join('；');
}

export function formatAccountLogs(view: AccountLogs): string {
  const lines = [`账号：${view.identifier}`, `母号：${view.motherIdentifier}`, `空间：${view.workspaceName}`, `执行批次：${view.batchName}`, `批次编号：${view.batchId}`, `账号编号：${view.accountId}`, `程序数据版本：${view.schemaVersion}`, `日志：${view.items.length} / ${view.total} 条`, ''];
  for (const item of view.items) {
    lines.push(`[${logTime(item.occurredAt)}] ${logStage(item.stage)} · ${logStatus(item.status).label}`, logDescription(item));
    const details: string[] = [`日志编号=${item.id}`, `事件=${item.eventType}`, `阶段=${item.stage}`, `状态=${item.status}`];
    if (item.httpStatus) details.push(`HTTP=${item.httpStatus}`);
    if (item.attemptNo !== undefined) details.push(`尝试=${item.attemptNo}${item.maxAttempts ? `/${item.maxAttempts}` : ''}`);
    if (item.durationMs !== undefined) details.push(`耗时=${item.durationMs}毫秒`);
    if (item.diagnosticCode) details.push(`诊断码=${item.diagnosticCode}`);
    if (item.requestSent !== undefined) details.push(`变更请求已发送=${item.requestSent ? '是' : '否'}`);
    if (item.requestMayHaveEffect !== undefined) details.push(`变更可能已生效=${item.requestMayHaveEffect ? '是' : '否'}`);
    if (item.nextRetryAt) details.push(`下次重试=${logTime(item.nextRetryAt)}`);
    if (item.taskId) details.push(`任务编号=${item.taskId}`);
    if (item.correlationId) details.push(`追踪编号=${item.correlationId}`);
    lines.push(details.join(' · '), '');
  }
  return lines.join('\n');
}
