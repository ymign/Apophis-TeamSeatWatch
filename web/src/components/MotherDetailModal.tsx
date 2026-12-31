import {
  Alert,
  Button,
  Group,
  Menu,
  Modal,
  Paper,
  ScrollArea,
  SegmentedControl,
  Stack,
  Table,
  Text,
  TextInput,
} from '@mantine/core';
import { useEffect, useState } from 'react';
import { api, downloadFile } from '../api';
import {
  copyToClipboard,
  formatDateOnly,
  formatShortTime,
  formatWorkspaceRole,
  RUN_STATUS_META,
  workspaceRemainingSeats,
} from '../shared/format';
import type { MotherAccountView, WorkspaceMemberSummary, WorkspaceRunView } from '../types';
import { ChildSeatsPanel } from './ChildSeatsPanel';
import type { EditMaterialTarget } from './EditMaterialModal';
import { Icon } from './Icons';
import type { LogTarget } from './LogDrawer';
import { Sub2StatusCell } from './Sub2StatusCell';
import { pushToast } from './ToastHost';

const ROLE_OPTIONS: {
  value: 'owner' | 'admin' | 'member';
  label: string;
  desc: string;
  color: string;
}[] = [
  {
    value: 'owner',
    label: '设为所有者 (Owner)',
    desc: '空间最高权限 · 账单与全局管理',
    color: 'teal',
  },
  {
    value: 'admin',
    label: '设为管理员 (Admin)',
    desc: '成员邀请与日常空间管理',
    color: 'blue',
  },
  {
    value: 'member',
    label: '设为普通成员 (Member)',
    desc: '常规席位使用权限',
    color: 'gray',
  },
];

type PendingAdminAction =
  | { kind: 'remove_member'; member: WorkspaceMemberSummary }
  | { kind: 'revoke_invite'; email: string };

/**
 * 单个已发现空间的完整信息与成员管理卡片（免联网秒开，持久化直显）：
 * - 展示空间状态（订阅/到期）、总席位、当前成员、可用席位、暂缓席位；
 * - 完整列出当前母号下的所有其他席位账号，并支持一键移除成员与撤回暂缓邀请（实时同步最新快照）。
 */
function WorkspaceSnapshotCard({
  mother,
  run,
  onMutated,
  onSyncLatest,
  onOpenInvite,
  onOpenLogs,
  onEditMaterial,
}: {
  mother: MotherAccountView;
  run: WorkspaceRunView;
  onMutated: () => void;
  onSyncLatest: () => void;
  onOpenInvite: (runId: string) => void;
  onOpenLogs: (target: LogTarget) => void;
  onEditMaterial: (target: EditMaterialTarget) => void;
}) {
  const [subTab, setSubTab] = useState<'members' | 'children'>(
    run.snapshot && (run.snapshot.members.length > 0 || run.snapshot.invites.length > 0)
      ? 'members'
      : 'children',
  );
  const [copiedKey, setCopiedKey] = useState<string | null>(null);
  const [confirmAction, setConfirmAction] = useState<PendingAdminAction | null>(null);
  const [actingKey, setActingKey] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);

  const snap = run.snapshot ?? null;
  const rem = snap ? snap.remainingDefaultSeats : workspaceRemainingSeats(run);
  const heldSeats = snap?.heldSeatsDefault ?? 0;
  const totalDeferredSeats = snap ? heldSeats + snap.pendingInvitesDefault : null;
  const listedMembers = snap ? snap.members.filter((m) => m.status === 'listed') : [];
  const pendingInvites = snap?.invites ?? [];
  const runIsActive = run.status === 'running';
  const rMeta = RUN_STATUS_META[run.status] ?? {
    label: run.status,
    colorVar: 'var(--tsw-muted)',
    badgeColor: 'gray',
  };
  const ourChildEmails = new Set(run.children.map((c) => c.email.toLowerCase()));

  async function copyVal(key: string, text: string) {
    if (await copyToClipboard(text)) {
      setCopiedKey(key);
      window.setTimeout(() => setCopiedKey(null), 1200);
    }
  }

  async function handleChangeRole(
    member: WorkspaceMemberSummary,
    nextRole: 'owner' | 'admin' | 'member',
  ) {
    const key = `role-${member.email}`;
    setActingKey(key);
    setActionError(null);
    try {
      await api.updateRunMemberRole(run.id, {
        memberId: member.memberId || '',
        email: member.email,
        role: nextRole,
      });
      const roleInfo = formatWorkspaceRole(nextRole);
      pushToast(
        'ok',
        `已确认 ${member.email} 的空间角色为「${roleInfo.fullLabel}」，最新成员快照已同步`,
      );
      onMutated();
    } catch (err) {
      setActionError(err instanceof Error ? err.message : '修改成员角色失败');
    } finally {
      setActingKey(null);
    }
  }

  async function executeAdminAction() {
    if (!confirmAction) return;
    const action = confirmAction;
    setConfirmAction(null);
    setActionError(null);

    if (action.kind === 'remove_member') {
      const key = `rm-${action.member.email}`;
      setActingKey(key);
      try {
        await api.removeRunMember(run.id, {
          memberId: action.member.memberId || '',
          email: action.member.email,
        });
        pushToast('ok', `已成功移除成员 ${action.member.email}，空间席位快照已实时更新`);
        onMutated();
      } catch (err) {
        setActionError(err instanceof Error ? err.message : '移除成员失败');
      } finally {
        setActingKey(null);
      }
    } else {
      const key = `rev-${action.email}`;
      setActingKey(key);
      try {
        await api.revokeRunInvite(run.id, { email: action.email });
        pushToast('ok', `已撤回暂缓邀请 ${action.email}，席位已释放并刷新快照`);
        onMutated();
      } catch (err) {
        setActionError(err instanceof Error ? err.message : '撤回暂缓邀请失败');
      } finally {
        setActingKey(null);
      }
    }
  }

  return (
    <Paper withBorder radius={10} p="sm">
      {/* 空间头部信息 */}
      <Group justify="space-between" align="flex-start" mb={10} wrap="wrap" gap={8}>
        <Stack gap={4}>
          <Group gap={8} wrap="wrap">
            <Text fw={700} size="sm">
              {run.workspaceName || '尚未扫描到 Team 空间'}
            </Text>
            {run.motherRole ? (
              <span
                className="tsw-subtle-tag"
                data-tone={run.motherRole === 'owner' ? 'ok' : undefined}
              >
                母号：{formatWorkspaceRole(run.motherRole).label}
              </span>
            ) : null}
            {snap ? (
              <span
                className="tsw-subtle-tag"
                data-tone={snap.subscriptionActive ? 'ok' : undefined}
                style={
                  !snap.subscriptionActive
                    ? { color: 'var(--tsw-cinnabar-text)' }
                    : undefined
                }
              >
                {snap.subscriptionActive ? '订阅正常' : '订阅异常'}
              </span>
            ) : null}
            {snap?.activeUntil ? (
              <span className="tsw-subtle-tag" style={{ fontFamily: 'var(--tsw-font-mono)' }}>
                有效期至 {formatDateOnly(snap.activeUntil)}
              </span>
            ) : null}
            <span className="tsw-status-dot" style={{ color: rMeta.colorVar, fontSize: 12 }}>
              {rMeta.label}
            </span>
          </Group>

          <Group gap={10} wrap="wrap">
            {run.platformWorkspaceId ? (
              <button
                type="button"
                className="tsw-ws-id-copy"
                title="点击复制空间 ID"
                onClick={() => void copyVal(`ws-${run.id}`, run.platformWorkspaceId!)}
              >
                <span>空间 ID：{run.platformWorkspaceId}</span>
                <Icon name={copiedKey === `ws-${run.id}` ? 'check' : 'copy'} size={11} />
              </button>
            ) : null}
            <Text size="xs" c="dimmed" ff="monospace">
              上次同步：{formatShortTime(snap?.syncedAt ?? run.updatedAt)}
            </Text>
          </Group>
        </Stack>

        <Group gap={6}>
          <Button
            size="compact-xs"
            disabled={runIsActive}
            leftSection={<Icon name="play" size={11} />}
            onClick={() => onOpenInvite(run.id)}
          >
            邀请子号
          </Button>
          <Button
            size="compact-xs"
            variant="default"
            leftSection={<Icon name="terminal" size={12} />}
            onClick={() =>
              onOpenLogs({
                title: `${mother.email} · ${run.workspaceName ?? '空间任务'}`,
                runId: run.id,
              })
            }
          >
            空间日志
          </Button>
        </Group>
      </Group>

      {/* 5 格空间状态与席位核心指标 */}
      <div className="tsw-ws-metrics-grid">
        <div className="tsw-ws-metric">
          <span className="m-label">总席位上限</span>
          <span className="m-val">{run.seatLimit ?? snap?.seatLimit ?? '—'}</span>
        </div>
        <div className="tsw-ws-metric">
          <span className="m-label">当前成员</span>
          <span className="m-val">{snap ? listedMembers.length : (run.seatUsed ?? '—')}</span>
        </div>
        <div className="tsw-ws-metric" data-highlight={rem != null && rem > 0 ? 'blue' : undefined}>
          <span className="m-label">可用席位</span>
          <span className="m-val">{rem != null ? (rem > 0 ? rem : '0 (已满)') : '—'}</span>
        </div>
        <div
          className="tsw-ws-metric"
          data-highlight={totalDeferredSeats != null && totalDeferredSeats > 0 ? 'amber' : undefined}
          title={
            heldSeats > 0
              ? `总暂缓席位 ${totalDeferredSeats}（其中平台暂缓锁定 ${heldSeats} 个 + 待接受邀请 ${snap?.pendingInvitesDefault ?? 0} 个）`
              : undefined
          }
        >
          <span className="m-label">暂缓席位</span>
          <span className="m-val">{totalDeferredSeats ?? '—'}</span>
        </div>
        <div className="tsw-ws-metric" data-highlight={run.ownerCount > 0 ? 'teal' : undefined}>
          <span className="m-label">我方已设 Owner</span>
          <span className="m-val">
            {run.ownerCount} / {run.children.length || run.targetCount}
          </span>
        </div>
      </div>

      {actionError ? (
        <Alert
          color="red"
          variant="light"
          py={6}
          my={8}
          withCloseButton
          onClose={() => setActionError(null)}
        >
          <Text size="xs">{actionError}</Text>
        </Alert>
      ) : null}

      {run.errorMsg ? (
        <Alert color={run.status === 'failed' ? 'red' : 'orange'} variant="light" py={5} my={8}>
          <Text size="xs">最近诊断：{run.errorMsg}</Text>
        </Alert>
      ) : null}

      {/* 双视图切换：空间成员与暂缓席位（含移除成员/撤回邀请） vs 我方邀请子号进度 */}
      <Group justify="space-between" align="center" mt={10} mb={8} wrap="wrap" gap={8}>
        <SegmentedControl
          size="xs"
          value={subTab}
          onChange={(v) => setSubTab(v as 'members' | 'children')}
          data={[
            {
              value: 'members',
              label: `空间成员与暂缓席位 (${listedMembers.length + pendingInvites.length})`,
            },
            {
              value: 'children',
              label: `我方邀请子号 (${run.children.length})`,
            },
          ]}
        />
        <Text size="xs" c="dimmed">
          {subTab === 'members'
            ? '右侧下拉直接显示当前角色，点击可随时切换所有者 / 管理员 / 普通成员，或移除成员'
            : '查看本系统定向导入邀请的子号执行进度与导出凭据'}
        </Text>
      </Group>

      {subTab === 'members' ? (
        snap && (snap.members.length > 0 || pendingInvites.length > 0) ? (
          <Stack gap={10}>
            {snap.members.length > 0 ? (
              <div style={{ overflowX: 'auto' }}>
                <Table className="tsw-data-table" verticalSpacing={8} horizontalSpacing={12} highlightOnHover>
                  <Table.Thead>
                    <Table.Tr>
                      <Table.Th>成员邮箱</Table.Th>
                      <Table.Th>身份归属</Table.Th>
                      <Table.Th>当前角色</Table.Th>
                      <Table.Th>席位 / 状态</Table.Th>
                      <Table.Th className="is-actions">权限与操作</Table.Th>
                    </Table.Tr>
                  </Table.Thead>
                  <Table.Tbody>
                    {snap.members.map((mem, idx) => {
                      const emailLc = mem.email.toLowerCase();
                      const isMother = emailLc === mother.email.toLowerCase();
                      const isOurChild = ourChildEmails.has(emailLc);
                      const isRemoving = actingKey === `rm-${mem.email}`;
                      const isChangingRole = actingKey === `role-${mem.email}`;
                      const canManage =
                        !isMother && mem.status === 'listed' && run.motherRole === 'owner' && !runIsActive;
                      const roleMeta = formatWorkspaceRole(mem.role);

                      return (
                        <Table.Tr key={`${mem.memberId || mem.email}-${idx}`}>
                          <Table.Td>
                            <button
                              type="button"
                              className="tsw-email-copy-btn"
                              title={`点击复制 ${mem.email}`}
                              onClick={() => void copyVal(`mem-${idx}`, mem.email)}
                            >
                              <span className="tsw-email-full">{mem.email}</span>
                              <Icon name={copiedKey === `mem-${idx}` ? 'check' : 'copy'} size={12} />
                            </button>
                          </Table.Td>
                          <Table.Td>
                            <span
                              className="tsw-subtle-tag"
                              data-tone={isOurChild ? 'ok' : undefined}
                            >
                              {isMother ? '当前母号' : isOurChild ? '我方邀请子号' : '其他席位账号'}
                            </span>
                          </Table.Td>
                          <Table.Td>
                            <span
                              className="tsw-dot-chip"
                              data-tone={mem.role === 'owner' ? 'ok' : 'muted'}
                              style={{ padding: '1px 8px', fontSize: 11.5 }}
                            >
                              <span
                                className="tsw-micro-dot"
                                data-tone={mem.role === 'owner' ? 'ok' : 'muted'}
                              />
                              {roleMeta.label}
                            </span>
                          </Table.Td>
                          <Table.Td>
                            <Group gap={6} justify="flex-start" wrap="nowrap">
                              <Text size="xs" c="dimmed" ff="monospace">
                                {mem.seatType}
                              </Text>
                              <Text size="xs" c={mem.status === 'listed' ? 'teal' : 'dimmed'}>
                                {mem.status === 'listed' ? '在籍' : mem.status}
                              </Text>
                            </Group>
                          </Table.Td>
                          <Table.Td className="is-actions">
                            {isMother ? (
                              <Text size="xs" c="dimmed">
                                母号本人（不可变更）
                              </Text>
                            ) : (
                              <Group gap={6} justify="flex-end" wrap="nowrap">
                                <Menu shadow="md" width={276} position="bottom-end" zIndex={340}>
                                  <Menu.Target>
                                    <Button
                                      size="compact-xs"
                                      variant="default"
                                      disabled={!canManage || (actingKey !== null && !isChangingRole)}
                                      loading={isChangingRole}
                                      rightSection={<Icon name="chevron-down" size={11} />}
                                      title={`当前为「${roleMeta.fullLabel}」，点击可切换为所有者 / 管理员 / 普通成员`}
                                    >
                                      {roleMeta.label}
                                    </Button>
                                  </Menu.Target>
                                  <Menu.Dropdown>
                                    <Menu.Label>
                                      切换空间角色（当前：{roleMeta.fullLabel}）
                                    </Menu.Label>
                                    {ROLE_OPTIONS.map((opt) => {
                                      const isCurrent = mem.role === opt.value;
                                      return (
                                        <Menu.Item
                                          key={opt.value}
                                          onClick={() => void handleChangeRole(mem, opt.value)}
                                          rightSection={
                                            isCurrent ? (
                                              <span className="tsw-subtle-tag" data-tone="ok">
                                                当前
                                              </span>
                                            ) : null
                                          }
                                        >
                                          <div>
                                            <Text size="xs" fw={isCurrent ? 700 : 500} lh={1.35}>
                                              {opt.label}
                                            </Text>
                                            <Text size="11px" c="dimmed" lh={1.3}>
                                              {opt.desc}
                                            </Text>
                                          </div>
                                        </Menu.Item>
                                      );
                                    })}
                                  </Menu.Dropdown>
                                </Menu>
                                <Button
                                  size="compact-xs"
                                  variant="subtle"
                                  color="red"
                                  disabled={!canManage || (actingKey !== null && !isRemoving)}
                                  loading={isRemoving}
                                  onClick={() =>
                                    setConfirmAction({ kind: 'remove_member', member: mem })
                                  }
                                >
                                  移除
                                </Button>
                              </Group>
                            )}
                          </Table.Td>
                        </Table.Tr>
                      );
                    })}
                  </Table.Tbody>
                </Table>
              </div>
            ) : null}

            {heldSeats > 0 ? (
              <div className="tsw-modal-hint-bar">
                <Text size="xs">
                  当前空间存在 <strong>{heldSeats} 个平台暂缓席位</strong>（OpenAI held seat，常见于曾移除/封禁成员或计划变更后的临时锁定），不可直接分配给新子号；需等待平台释放，或先移除现有在籍成员以腾出新的可用席位。
                </Text>
              </div>
            ) : null}

            {pendingInvites.length > 0 ? (
              <div>
                <Text size="xs" fw={600} c="orange" mb={4}>
                  暂缓席位 / 待接受邀请 ({pendingInvites.length})
                </Text>
                <Table verticalSpacing={5} horizontalSpacing={10} highlightOnHover>
                  <Table.Tbody>
                    {pendingInvites.map((inv, idx) => {
                      const isBusy = actingKey === `rev-${inv.email}`;
                      return (
                        <Table.Tr key={`inv-${inv.email}-${idx}`}>
                          <Table.Td>
                            <Text size="xs" ff="monospace">
                              {inv.email}
                            </Text>
                          </Table.Td>
                          <Table.Td w={100}>
                            <span className="tsw-subtle-tag" data-tone="warn">
                              暂缓席位
                            </span>
                          </Table.Td>
                          <Table.Td w={90}>
                            <Text size="xs" c="dimmed">
                              {formatWorkspaceRole(inv.role).label}
                            </Text>
                          </Table.Td>
                          <Table.Td w={110} ta="right">
                            <Button
                              size="compact-xs"
                              variant="subtle"
                              color="orange"
                              disabled={
                                runIsActive ||
                                run.motherRole !== 'owner' ||
                                (actingKey !== null && !isBusy)
                              }
                              loading={isBusy}
                              onClick={() =>
                                setConfirmAction({ kind: 'revoke_invite', email: inv.email })
                              }
                            >
                              撤回邀请
                            </Button>
                          </Table.Td>
                        </Table.Tr>
                      );
                    })}
                  </Table.Tbody>
                </Table>
              </div>
            ) : null}
          </Stack>
        ) : (
          <div className="tsw-modal-hint-bar">
            <Group justify="space-between" align="center" wrap="wrap" gap={8}>
              <span>
                当前空间已保存基本席位摘要（{run.seatUsed ?? '—'}/{run.seatLimit ?? '—'}），尚未缓存完整成员与暂缓席位清单；点击右侧同步一次即可永久保存。
              </span>
              <Button size="compact-xs" variant="default" onClick={onSyncLatest}>
                立即同步一次
              </Button>
            </Group>
          </div>
        )
      ) : (
        <ChildSeatsPanel
          run={run}
          onMutated={onMutated}
          onOpenLogs={onOpenLogs}
          onEditMaterial={onEditMaterial}
        />
      )}

      {/* 移除成员 / 撤回暂缓邀请二次确认弹窗 */}
      <Modal
        opened={confirmAction !== null}
        onClose={() => setConfirmAction(null)}
        size={440}
        centered
        radius={12}
        zIndex={360}
        title={
          <Text fw={700} size="sm" c={confirmAction?.kind === 'remove_member' ? 'red' : 'orange'}>
            {confirmAction?.kind === 'remove_member' ? '确认移除空间成员' : '确认撤回暂缓邀请'}
          </Text>
        }
      >
        <Stack gap="md">
          {confirmAction?.kind === 'remove_member' ? (
            <Text size="sm" style={{ lineHeight: 1.6 }}>
              确定要从空间 <b>「{run.workspaceName || run.platformWorkspaceId}」</b> 移除成员{' '}
              <code style={{ fontWeight: 600 }}>{confirmAction.member.email}</code>（当前角色：
              {formatWorkspaceRole(confirmAction.member.role).fullLabel}）？
              <br />
              <Text span size="xs" c="dimmed">
                将通过母号专属通道实时执行官方移除接口，并立即回读更新成员清单与可用席位。
              </Text>
            </Text>
          ) : confirmAction?.kind === 'revoke_invite' ? (
            <Text size="sm" style={{ lineHeight: 1.6 }}>
              确定撤回发往 <code style={{ fontWeight: 600 }}>{confirmAction.email}</code> 的待接受邀请？
              <br />
              <Text span size="xs" c="dimmed">
                撤回后将立即释放该暂缓席位并刷新空间快照。
              </Text>
            </Text>
          ) : null}
          <Group justify="flex-end" gap={8}>
            <Button size="xs" variant="default" onClick={() => setConfirmAction(null)}>
              取消
            </Button>
            <Button
              size="xs"
              color={confirmAction?.kind === 'remove_member' ? 'red' : 'orange'}
              onClick={() => void executeAdminAction()}
            >
              {confirmAction?.kind === 'remove_member' ? '确认移除成员' : '确认撤回邀请'}
            </Button>
          </Group>
        </Stack>
      </Modal>
    </Paper>
  );
}

/**
 * 母号空间状态、席位与成员管理弹窗（从母号管理页点击空间状态或「空间成员」直接秒开）。
 */
export function MotherDetailModal({
  mother,
  runs,
  onClose,
  onMutated,
  onLaunchDiscover,
  onLaunchInvite,
  onOpenLogs,
  onEditMaterial,
}: {
  mother: MotherAccountView | null;
  runs: WorkspaceRunView[];
  onClose: () => void;
  onMutated: () => void;
  onLaunchDiscover: (motherId: string) => void;
  onLaunchInvite: (mother: MotherAccountView, runId?: string) => void;
  onOpenLogs: (target: LogTarget) => void;
  onEditMaterial: (target: EditMaterialTarget) => void;
}) {
  const [motherSub2Busy, setMotherSub2Busy] = useState<'auth' | 'push' | null>(null);
  const [motherError, setMotherError] = useState<string | null>(null);
  const [editingProxy, setEditingProxy] = useState(false);
  const [boundProxyInput, setBoundProxyInput] = useState('');
  const [savingProxy, setSavingProxy] = useState(false);

  useEffect(() => {
    setEditingProxy(false);
    setBoundProxyInput('');
    setMotherError(null);
  }, [mother?.id]);

  if (!mother) return null;

  const motherRuns = runs.filter((r) => r.motherId === mother.id);
  const primaryWsId =
    motherRuns.find((r) => r.platformWorkspaceId && r.motherRole === 'owner')
      ?.platformWorkspaceId ??
    motherRuns.find((r) => r.platformWorkspaceId)?.platformWorkspaceId ??
    undefined;

  async function handleAuthorizeMotherSub2(mode: 'auto' | 'full' = 'auto') {
    if (!mother) return;
    setMotherSub2Busy('auth');
    setMotherError(null);
    try {
      await api.authorizeMotherSub2(mother.id, { workspaceId: primaryWsId, mode });
      pushToast('ok', '已启动母号纯协议 Sub2API OAuth 授权，进度与日志将实时更新');
      onMutated();
    } catch (err) {
      setMotherError(err instanceof Error ? err.message : '启动母号 Sub2 授权失败');
    } finally {
      setMotherSub2Busy(null);
    }
  }

  async function handleDownloadMotherSub2() {
    if (!mother) return;
    setMotherError(null);
    try {
      const safeEmail = mother.email.replace(/[^a-zA-Z0-9@._+-]/g, '_');
      await downloadFile(
        `/mothers/${encodeURIComponent(mother.id)}/sub2.json`,
        `${safeEmail}-mother-sub2api-import-oauth.json`,
      );
      pushToast('ok', `已开始下载母号 ${mother.email} 的 Sub2API JSON`);
    } catch (err) {
      setMotherError(err instanceof Error ? err.message : '导出母号 Sub2 JSON 失败');
    }
  }

  async function handlePushMotherSub2() {
    if (!mother) return;
    setMotherSub2Busy('push');
    setMotherError(null);
    try {
      const res = await api.pushMotherSub2(mother.id);
      pushToast('ok', `已直推 Sub2API：${res.message}`);
      onMutated();
    } catch (err) {
      setMotherError(err instanceof Error ? err.message : '直推 Sub2API 失败');
    } finally {
      setMotherSub2Busy(null);
    }
  }

  async function handleSaveBoundProxy(clear = false) {
    if (!mother) return;
    setSavingProxy(true);
    setMotherError(null);
    try {
      await api.updateMother(mother.id, {
        boundProxyUrl: clear ? undefined : boundProxyInput.trim(),
        clearBoundProxy: clear,
      });
      setEditingProxy(false);
      setBoundProxyInput('');
      pushToast(
        'ok',
        clear ? '已解绑专属代理，恢复沿用全局母号通道' : '单母号专属固定代理已加密保存',
      );
      onMutated();
    } catch (err) {
      setMotherError(err instanceof Error ? err.message : '保存母号专属代理失败');
    } finally {
      setSavingProxy(false);
    }
  }

  const st = RUN_STATUS_META[mother.status] ?? {
    label: mother.status,
    colorVar: 'var(--tsw-muted)',
    badgeColor: 'gray',
  };

  return (
    <Modal
      opened
      onClose={onClose}
      size={1020}
      centered
      radius={12}
      zIndex={260}
      title={
        <Group gap={10} wrap="wrap">
          <span className="tsw-studio-title-icon">
            <Icon name="mothers" size={16} />
          </span>
          <div>
            <Group gap={8} wrap="wrap">
              {mother.remark ? (
                <span className="tsw-remark-pill" style={{ cursor: 'default' }}>
                  {mother.remark}
                </span>
              ) : null}
              <Text fw={700} size="sm" ff="monospace">
                {mother.email}
              </Text>
              <span className="tsw-subtle-tag" data-tone={mother.hasTotp ? 'ok' : undefined}>
                {mother.hasTotp ? '已配 2FA' : '无 2FA'}
              </span>
              {mother.hasPickupUrl ? (
                <span className="tsw-subtle-tag">已配取件 URL</span>
              ) : null}
              <span className="tsw-subtle-tag" data-tone={mother.hasValidSession ? 'ok' : undefined}>
                {mother.hasValidSession ? '会话有效' : '需重新登录'}
              </span>
              <span className="tsw-status-dot" style={{ color: st.colorVar, fontSize: 12 }}>
                {st.label}
              </span>
            </Group>
            <Text size="xs" c="dimmed" mt={2}>
              已发现空间 {mother.workspaceCount} 个 · 已成 Owner 子号 {mother.ownerChildrenCount} 个 · 更新于{' '}
              {formatShortTime(mother.updatedAt)}
            </Text>
          </div>
        </Group>
      }
    >
      <Stack gap="sm">
        {/* 快捷操作条 */}
        <Group justify="space-between" wrap="wrap" gap={8}>
          <Group gap={8}>
            <Button
              size="xs"
              variant="default"
              leftSection={<Icon name="refresh" size={13} />}
              onClick={() => {
                onClose();
                onLaunchDiscover(mother.id);
              }}
            >
              同步最新空间信息
            </Button>
            <Button
              size="xs"
              leftSection={<Icon name="play" size={13} />}
              onClick={() => {
                onClose();
                onLaunchInvite(mother);
              }}
            >
              导入子号并邀请
            </Button>
          </Group>
          <Group gap={8}>
            <Button
              size="xs"
              variant="default"
              leftSection={<Icon name="edit" size={13} />}
              onClick={() =>
                onEditMaterial({
                  kind: 'mother',
                  id: mother.id,
                  email: mother.email,
                  remark: mother.remark,
                  hasTotp: mother.hasTotp,
                  hasPickupUrl: mother.hasPickupUrl,
                })
              }
            >
              修正凭据
            </Button>
            <Button
              size="xs"
              variant="default"
              leftSection={<Icon name="terminal" size={13} />}
              onClick={() =>
                onOpenLogs({
                  title: `母号 ${mother.email}`,
                  motherId: mother.id,
                })
              }
            >
              查看母号日志
            </Button>
          </Group>
        </Group>

        {/* 母号本人 Sub2 授权与专属代理绑定条 */}
        <Paper withBorder radius={9} p="xs" bg="var(--tsw-surface-subtle)">
          <Group justify="space-between" align="center" wrap="wrap" gap={10}>
            <Group gap={10} wrap="wrap">
              <Text size="xs" fw={500}>
                母号 Sub2 JSON
              </Text>
              <Sub2StatusCell
                status={mother.sub2Status}
                step={mother.sub2Step}
                hasJson={mother.hasSub2Json}
                expiresAt={mother.sub2ExpiresAt}
                updatedAt={mother.sub2UpdatedAt}
                workspaceId={mother.sub2WorkspaceId}
                error={mother.sub2Error}
              />
              {mother.sub2PushedAt ? (
                <span className="tsw-subtle-tag" data-tone="ok">
                  已推送 Sub2API
                </span>
              ) : null}
              <Group gap={4}>
                <button
                  type="button"
                  className={mother.hasSub2Json ? 'tsw-ghost-action' : 'tsw-soft-action'}
                  disabled={mother.sub2Status === 'authorizing' || motherSub2Busy !== null}
                  onClick={() => void handleAuthorizeMotherSub2('auto')}
                >
                  {mother.sub2Status === 'authorizing'
                    ? '授权中...'
                    : mother.hasSub2Json
                      ? '续期 / 重获 JSON'
                      : '授权母号 Sub2'}
                </button>
                {mother.hasSub2Json ? (
                  <>
                    <button
                      type="button"
                      className="tsw-soft-action"
                      onClick={() => void handleDownloadMotherSub2()}
                    >
                      导出 JSON
                    </button>
                    <button
                      type="button"
                      className="tsw-ghost-action"
                      disabled={motherSub2Busy === 'push'}
                      onClick={() => void handlePushMotherSub2()}
                    >
                      {motherSub2Busy === 'push' ? '推送中...' : '直推 Sub2API'}
                    </button>
                  </>
                ) : null}
              </Group>
            </Group>

            {/* 单母号专属代理绑定 */}
            <Group gap={6} wrap="wrap">
              {!editingProxy ? (
                <>
                  <span className="tsw-meta-line">
                    <span>专属代理：</span>
                    <span style={{ fontFamily: 'var(--tsw-font-mono)' }}>
                      {mother.hasBoundProxy
                        ? (mother.boundProxyMasked ?? '已绑定')
                        : '沿用全局母号通道'}
                    </span>
                  </span>
                  <button
                    type="button"
                    className="tsw-ghost-action"
                    onClick={() => {
                      setBoundProxyInput('');
                      setEditingProxy(true);
                    }}
                  >
                    {mother.hasBoundProxy ? '更换代理' : '绑定固定 IP'}
                  </button>
                  {mother.hasBoundProxy ? (
                    <button
                      type="button"
                      className="tsw-ghost-action"
                      disabled={savingProxy}
                      onClick={() => void handleSaveBoundProxy(true)}
                    >
                      解绑
                    </button>
                  ) : null}
                </>
              ) : (
                <Group gap={4} wrap="nowrap">
                  <TextInput
                    size="xs"
                    w={230}
                    placeholder="http://127.0.0.1:10809 或 socks5h://..."
                    value={boundProxyInput}
                    onChange={(e) => setBoundProxyInput(e.currentTarget.value)}
                    styles={{ input: { fontFamily: 'var(--tsw-font-mono)', fontSize: 11.5 } }}
                  />
                  <Button
                    size="compact-xs"
                    loading={savingProxy}
                    disabled={!boundProxyInput.trim()}
                    onClick={() => void handleSaveBoundProxy(false)}
                  >
                    保存
                  </Button>
                  <Button
                    size="compact-xs"
                    variant="default"
                    disabled={savingProxy}
                    onClick={() => setEditingProxy(false)}
                  >
                    取消
                  </Button>
                </Group>
              )}
            </Group>
          </Group>
        </Paper>

        {motherError ? (
          <Alert
            color="red"
            variant="light"
            py={5}
            withCloseButton
            onClose={() => setMotherError(null)}
          >
            <Text size="xs">{motherError}</Text>
          </Alert>
        ) : null}

        <ScrollArea.Autosize mah="68vh" offsetScrollbars>
          {!motherRuns.length ? (
            <Paper withBorder p="lg" radius={10} ta="center">
              <Text size="sm" c="dimmed">
                该母号尚未发现过空间，点击上方「同步最新空间信息」即可纯协议登录扫描其 Team 空间状态、成员名单、可用席位与暂缓席位。
              </Text>
            </Paper>
          ) : (
            <Stack gap="sm" pr={4}>
              {motherRuns.map((run) => (
                <WorkspaceSnapshotCard
                  key={run.id}
                  mother={mother}
                  run={run}
                  onMutated={onMutated}
                  onSyncLatest={() => {
                    onClose();
                    onLaunchDiscover(mother.id);
                  }}
                  onOpenInvite={(runId) => {
                    onClose();
                    onLaunchInvite(mother, runId);
                  }}
                  onOpenLogs={onOpenLogs}
                  onEditMaterial={onEditMaterial}
                />
              ))}
            </Stack>
          )}
        </ScrollArea.Autosize>
      </Stack>
    </Modal>
  );
}
