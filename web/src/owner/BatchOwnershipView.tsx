import { Button, Group, Paper, Stack, Table, Text } from '@mantine/core';
import AccountIdentity from './AccountIdentity';
import StatusBadge, { type StatusTone } from '../shared/StatusBadge';
import ActionNotice from '../shared/ActionNotice';
import type { BatchOwnershipState } from './useBatchOwnership';

const status: Record<string, { label: string; tone: StatusTone }> = {
  not_joined: { label: '尚未加入', tone: 'gray' }, pending_invite: { label: '等待接受邀请', tone: 'warning' },
  eligible: { label: '已加入，可授予所有者', tone: 'indigo' }, owner: { label: '已是所有者', tone: 'success' },
  queued: { label: '等待授权', tone: 'gray' }, running: { label: '正在授权', tone: 'indigo' },
  failed: { label: '授权未完成', tone: 'warning' }, unknown: { label: '授权结果待核对', tone: 'warning' },
};
const diagnostics: Record<string, string> = {
  invitation_accept_confirming: '正在自动核对邀请与入群状态，无需重复操作',
  recipient_login_retrying: '网页登录暂时受网络影响，正在自动重试',
  invitation_retrying: '正在恢复未完成步骤，无需重复操作',
  invitation_accept_unsent: '接受请求尚未发送，多次连接失败，请检查网络后重试',
  membership_unknown: '暂未读取到完整成员信息，请稍后重试',
  reconciliation_attempts_exhausted: '已多次自动核对，平台仍未确认入群，可稍后同步状态',
  recipient_login_failed: '网页登录尚未完成，请查看日志中的失败原因后重试',
  recipient_login_timeout: '网页登录超时，请检查网络后重试',
  recipient_logging_in: '正在登录子号；有效会话会直接复用',
  recipient_requesting_join: '已登录，正在申请加入目标空间',
  recipient_accepting_invitation: '已登录，正在接受空间邀请',
  recipient_login_invalid_credentials: '平台明确拒绝了密码或2FA，请修正账号资料后重试',
  recipient_login_missing_credentials: '账号的密码或2FA资料待补充，请在账号管理修正',
  recipient_login_browser_challenge: '平台浏览器验证未通过，请查看日志并检查代理后重试',
  recipient_identity_mismatch: '登录身份与所选子号不一致，已停止操作',
  invitation_accept_rejected: '平台拒绝接受邀请，请同步状态后核对邀请',
  invitation_accept_unconfirmed: '接受结果待核对，请先同步入群状态',
  owner_grant_authority_changed: '母号或空间权限已变化，请同步后重试',
  owner_grant_member_not_confirmed: '未确认当前成员身份，请同步入群状态',
  owner_grant_rejected: '平台拒绝角色变更，请在官方空间核对权限',
  owner_grant_permission_denied: '平台拒绝授权，请确认母号仍是所有者',
  owner_grant_verifying: '授权请求已发送，正在自动核对平台身份，无需重复操作',
  owner_grant_member_read_retry: '成员信息暂未读取成功，正在自动重试',
  owner_grant_member_read_failed: '多次读取成员信息失败，请检查母号连接后重试',
  owner_grant_unconfirmed: '已自动核对多次，平台仍未确认所有者身份，可稍后同步状态',
  owner_grant_egress_changed: '网络连接已变化，请同步状态后重试',
  owner_grant_waiting_egress: '等待代理验证或可用连接，授权请求尚未发出；可等待恢复或取消未发送项后重试',
  owner_grant_dispatch_error: '后台调度异常，授权请求尚未发出；可取消未发送项后重试并查看日志',
  owner_grant_cancelled: '已取消尚未发送的授权，可点击重试未完成授权',
};
const roles: Record<string, string> = { owner: '所有者', admin: '管理员', member: '成员', unknown: '未确认' };
const acceptanceProgress: Record<string, string> = { recipient_logging_in: '正在登录子号', recipient_requesting_join: '正在申请加入空间', recipient_accepting_invitation: '正在接受邀请', invitation_accept_confirming: '正在自动确认入群' };

export default function BatchOwnershipView({ state, result = false, acceptance = false, onLogs }: { state: BatchOwnershipState; result?: boolean; acceptance?: boolean; onLogs: (accountId: string, identifier: string) => void }) {
  const { view, pending, loading } = state;
  const busy = Boolean(pending) || Boolean(view?.activeCount) || Boolean(view?.acceptanceActiveCount);
  const waiting = view?.queuedGrantCount ?? view?.targets.filter(item => item.status === 'queued').length ?? 0;
  const running = view?.runningGrantCount ?? view?.targets.filter(item => item.status === 'running').length ?? 0;
  const retry = view?.targets.some(item => ['failed', 'unknown'].includes(item.status) && item.role !== 'owner');
  return <Stack gap={16}>
    <ActionNotice message={state.error} tone={state.errorTone} onClose={state.refresh} />
    <Paper withBorder radius={12} p={20}><Stack gap={8}>
      <Group justify="space-between"><Text fw={600}>{result ? '本轮成员与权限结果' : acceptance ? '接受邀请加入空间' : '成员与所有者权限'}</Text><Group gap={8}>
        <Button variant="default" loading={pending === 'sync'} disabled={Boolean(pending)} onClick={() => void state.sync()}>同步入群状态</Button>
        {!acceptance && Boolean(view?.cancellableGrantCount) ? <Button variant="default" color="orange" loading={pending === 'cancel-grants'} disabled={Boolean(pending)} onClick={() => void state.cancelQueuedGrants()}>取消未发送授权（{view?.cancellableGrantCount}）</Button> : null}
        {acceptance ? <Button loading={pending === 'accept'} disabled={busy || loading || !view?.canAccept || !view.pendingCount} onClick={() => void state.accept()}>{view?.acceptanceActiveCount ? `正在加入 ${view.acceptanceActiveCount} 个账号` : '一键接受邀请并加入'}</Button> : <Button loading={pending === 'grant'} disabled={busy || loading || !view?.canGrant || !view.eligibleCount} onClick={() => void state.grant()}>{view?.activeCount ? `执行中 ${running} · 排队 ${waiting}` : `${retry ? '重试未完成授权' : '一键授予所有者'}${view?.eligibleCount ? `（${view.eligibleCount}）` : ''}`}</Button>}
      </Group></Group>
      <Text size="sm">已加入 {view?.joinedCount ?? 0} · 所有者 {view?.ownerCount ?? 0} · 待加入 {view?.pendingCount ?? 0}</Text>
      {view?.activeCount ? <Text size="sm" c="indigo" role="status">正在执行 {running} 个 · 等待执行 {waiting} 个。可同步查看最新权限，或取消尚未发送的授权后重试。</Text> : null}
      {acceptance && view?.acceptanceActiveCount ? <Text size="sm" c="indigo" role="status">正在接受邀请并自动核对 {view.acceptanceActiveCount} 个账号，页面会自动更新，无需手动同步。</Text> : null}
      <Text size="sm" c="dimmed">{acceptance ? '使用子号的网页登录会话接受邀请，入群后由母号核对成员身份。' : '母号为本轮已加入的子号批量授予所有者权限。'}</Text>
      <Text size="xs" c="dimmed">所有者可以管理空间成员与账单；已是所有者的账号会自动跳过。</Text>
      {view && view.motherRole !== 'owner' ? <Text size="sm" c="warning">当前母号必须是此空间的所有者，才能授予所有者权限。</Text> : null}
    </Stack></Paper>
    <Paper withBorder radius={12} className="management-list-panel"><Table.ScrollContainer minWidth={700}><Table className="management-table" aria-busy={loading}>
      <Table.Thead><Table.Tr><Table.Th>账号</Table.Th><Table.Th>当前身份</Table.Th><Table.Th>处理状态</Table.Th><Table.Th>处理结果</Table.Th><Table.Th>操作</Table.Th></Table.Tr></Table.Thead>
      <Table.Tbody>{view?.targets.map(item => <Table.Tr key={item.accountId}>
        <Table.Td className="account-identity-cell"><AccountIdentity identifier={item.identifier} /></Table.Td>
        <Table.Td><StatusBadge tone={item.role === 'owner' ? 'success' : 'gray'} label={roles[item.role] ?? '未确认'} /></Table.Td>
        <Table.Td>{acceptance ? <StatusBadge tone={item.memberId ? 'success' : item.acceptanceStatus === 'running' ? 'indigo' : 'warning'} label={item.memberId ? '已加入' : item.acceptanceStatus === 'running' ? acceptanceProgress[item.acceptanceDiagnostic ?? ''] ?? '正在接受邀请' : item.acceptanceStatus === 'failed' ? '入群待处理' : '待接受邀请'} /> : ['queued', 'running'].includes(item.status) && item.diagnosticCode === 'owner_grant_verifying' ? <StatusBadge tone="indigo" label="正在自动确认权限" /> : item.status === 'queued' && item.diagnosticCode === 'owner_grant_waiting_egress' ? <StatusBadge tone="warning" label="等待可用连接" /> : <StatusBadge {...(status[item.status] ?? status.not_joined!)} />}{!acceptance && item.status === 'queued' && item.ownerGrantQueuedAt ? <Text size="xs" c="dimmed">已等 {Math.max(0, Math.floor((Date.now() - Date.parse(item.ownerGrantQueuedAt)) / 1000))} 秒</Text> : null}</Table.Td>
        <Table.Td><Text size="sm">{acceptance ? item.memberId ? '成员身份已核对' : item.acceptanceDiagnostic ? diagnostics[item.acceptanceDiagnostic] ?? '请同步入群状态后核对' : '—' : item.status === 'owner' ? '所有者身份已核对' : item.diagnosticCode ? diagnostics[item.diagnosticCode] ?? '请同步状态后核对结果' : item.status === 'pending_invite' ? '子号接受邀请后可授予权限' : '—'}</Text></Table.Td>
        <Table.Td><Button variant="subtle" size="xs" aria-label={`查看 ${item.identifier} 的操作日志`} onClick={() => onLogs(item.accountId, item.identifier)}>日志</Button></Table.Td>
      </Table.Tr>)}{!view ? <Table.Tr><Table.Td colSpan={5}><Text ta="center" py={32} c="dimmed">{loading ? '正在读取成员与权限…' : '请先同步入群状态'}</Text></Table.Td></Table.Tr> : null}</Table.Tbody>
    </Table></Table.ScrollContainer></Paper>
  </Stack>;
}
