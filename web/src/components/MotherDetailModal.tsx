import {
  Alert,
  Badge,
  Button,
  Group,
  Modal,
  Paper,
  ScrollArea,
  SegmentedControl,
  Stack,
  Table,
  Text,
} from '@mantine/core';
import { useState } from 'react';
import {
  copyToClipboard,
  formatShortTime,
  RUN_STATUS_META,
  workspaceRemainingSeats,
} from '../shared/format';
import type { MotherAccountView, WorkspaceRunView } from '../types';
import { ChildSeatsPanel } from './ChildSeatsPanel';
import type { EditMaterialTarget } from './EditMaterialModal';
import { Icon } from './Icons';
import type { LogTarget } from './LogDrawer';

/**
 * 单个已发现空间的完整信息卡片（免联网秒开，持久化直显）：
 * 展示空间 ID、母号角色、订阅状态、5 格席位统计、上次同步时间，并支持在「空间成员与邀请」与「我方子号明细」间切换。
 */
function WorkspaceSnapshotCard({
  mother,
  run,
  onMutated,
  onSyncLatest,
  onOpenLogs,
  onEditMaterial,
}: {
  mother: MotherAccountView;
  run: WorkspaceRunView;
  onMutated: () => void;
  onSyncLatest: () => void;
  onOpenLogs: (target: LogTarget) => void;
  onEditMaterial: (target: EditMaterialTarget) => void;
}) {
  const [subTab, setSubTab] = useState<'members' | 'children'>(
    run.snapshot && (run.snapshot.members.length > 0 || run.snapshot.invites.length > 0)
      ? 'members'
      : 'children',
  );
  const [copiedKey, setCopiedKey] = useState<string | null>(null);

  const snap = run.snapshot ?? null;
  const rem = snap ? snap.remainingDefaultSeats : workspaceRemainingSeats(run);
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
              <Badge size="xs" variant="light" color={run.motherRole === 'owner' ? 'teal' : 'gray'}>
                {run.motherRole === 'owner' ? '母号=Owner' : `母号=${run.motherRole}`}
              </Badge>
            ) : null}
            {snap ? (
              <Badge size="xs" variant="light" color={snap.subscriptionActive ? 'teal' : 'red'}>
                {snap.subscriptionActive ? '订阅正常' : '订阅异常'}
              </Badge>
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

      {/* 5 格席位与成员概览 */}
      <div className="tsw-ws-metrics-grid">
        <div className="tsw-ws-metric">
          <span className="m-label">总席位上限</span>
          <span className="m-val">{run.seatLimit ?? snap?.seatLimit ?? '—'}</span>
        </div>
        <div className="tsw-ws-metric">
          <span className="m-label">当前已占席位</span>
          <span className="m-val">{run.seatUsed ?? snap?.seatUsed ?? '—'}</span>
        </div>
        <div className="tsw-ws-metric">
          <span className="m-label">待接受邀请</span>
          <span className="m-val">{snap?.pendingInvitesDefault ?? '—'}</span>
        </div>
        <div className="tsw-ws-metric" data-highlight={rem != null && rem > 0 ? 'blue' : undefined}>
          <span className="m-label">剩余可用空位</span>
          <span className="m-val">{rem != null ? (rem > 0 ? rem : '0 (已满)') : '—'}</span>
        </div>
        <div className="tsw-ws-metric" data-highlight={run.ownerCount > 0 ? 'teal' : undefined}>
          <span className="m-label">已设 Owner 子号</span>
          <span className="m-val">
            {run.ownerCount} / {run.children.length || run.targetCount}
          </span>
        </div>
      </div>

      {run.errorMsg ? (
        <Alert color={run.status === 'failed' ? 'red' : 'orange'} variant="light" py={5} my={8}>
          <Text size="xs">最近诊断：{run.errorMsg}</Text>
        </Alert>
      ) : null}

      {/* 双视图切换：空间真实成员清单 vs 我方邀请子号明细 */}
      <Group justify="space-between" align="center" mt={10} mb={8} wrap="wrap" gap={8}>
        <SegmentedControl
          size="xs"
          value={subTab}
          onChange={(v) => setSubTab(v as 'members' | 'children')}
          data={[
            {
              value: 'members',
              label: `空间成员与邀请 (${(snap?.members.length ?? 0) + (snap?.invites.length ?? 0)})`,
            },
            {
              value: 'children',
              label: `我方子号明细 (${run.children.length})`,
            },
          ]}
        />
        <Text size="xs" c="dimmed">
          {subTab === 'members'
            ? '以下为本地已保存的空间成员快照，无需联网即可直接查阅'
            : '支持对单个失败子号直接重试、改密或从空闲池换号'}
        </Text>
      </Group>

      {subTab === 'members' ? (
        snap && (snap.members.length > 0 || snap.invites.length > 0) ? (
          <Stack gap={8}>
            {snap.members.length > 0 ? (
              <Table verticalSpacing={6} horizontalSpacing={10} highlightOnHover>
                <Table.Thead>
                  <Table.Tr>
                    <Table.Th>成员邮箱</Table.Th>
                    <Table.Th w={110}>身份归属</Table.Th>
                    <Table.Th w={100}>空间角色</Table.Th>
                    <Table.Th w={96}>席位类型</Table.Th>
                    <Table.Th w={86}>状态</Table.Th>
                  </Table.Tr>
                </Table.Thead>
                <Table.Tbody>
                  {snap.members.map((mem, idx) => {
                    const emailLc = mem.email.toLowerCase();
                    const isMother = emailLc === mother.email.toLowerCase();
                    const isOurChild = ourChildEmails.has(emailLc);
                    return (
                      <Table.Tr key={`${mem.email}-${idx}`}>
                        <Table.Td>
                          <button
                            type="button"
                            className="tsw-email-copy-btn"
                            title={`点击复制 ${mem.email}`}
                            onClick={() => void copyVal(`mem-${idx}`, mem.email)}
                          >
                            <span className="tsw-mono-ellipsis">{mem.email}</span>
                            <Icon name={copiedKey === `mem-${idx}` ? 'check' : 'copy'} size={12} />
                          </button>
                        </Table.Td>
                        <Table.Td>
                          <Badge
                            size="xs"
                            variant="light"
                            color={isMother ? 'blue' : isOurChild ? 'teal' : 'gray'}
                          >
                            {isMother ? '当前母号' : isOurChild ? '我方子号' : '原有成员'}
                          </Badge>
                        </Table.Td>
                        <Table.Td>
                          <Badge
                            size="xs"
                            variant={mem.role === 'owner' ? 'filled' : 'light'}
                            color={mem.role === 'owner' ? 'teal' : mem.role === 'admin' ? 'blue' : 'gray'}
                          >
                            {mem.role === 'owner' ? 'Owner' : mem.role}
                          </Badge>
                        </Table.Td>
                        <Table.Td>
                          <Text size="xs" c="dimmed" ff="monospace">
                            {mem.seatType}
                          </Text>
                        </Table.Td>
                        <Table.Td>
                          <Text size="xs" c={mem.status === 'listed' ? 'teal' : 'dimmed'}>
                            {mem.status === 'listed' ? '在籍' : mem.status}
                          </Text>
                        </Table.Td>
                      </Table.Tr>
                    );
                  })}
                </Table.Tbody>
              </Table>
            ) : null}

            {snap.invites.length > 0 ? (
              <div>
                <Text size="xs" fw={600} c="dimmed" mb={4}>
                  待接受邀请 ({snap.invites.length})
                </Text>
                <Table verticalSpacing={5} horizontalSpacing={10}>
                  <Table.Tbody>
                    {snap.invites.map((inv, idx) => (
                      <Table.Tr key={`inv-${inv.email}-${idx}`}>
                        <Table.Td>
                          <Text size="xs" ff="monospace">
                            {inv.email}
                          </Text>
                        </Table.Td>
                        <Table.Td w={100}>
                          <Badge size="xs" variant="light" color="orange">
                            待接受
                          </Badge>
                        </Table.Td>
                        <Table.Td w={100}>
                          <Text size="xs" c="dimmed">
                            {inv.role}
                          </Text>
                        </Table.Td>
                      </Table.Tr>
                    ))}
                  </Table.Tbody>
                </Table>
              </div>
            ) : null}
          </Stack>
        ) : (
          <Alert color="blue" variant="light" py={8}>
            <Group justify="space-between" align="center" wrap="wrap" gap={8}>
              <Text size="xs">
                当前空间已保存基本席位摘要（{run.seatUsed ?? '—'}/{run.seatLimit ?? '—'}），但尚未缓存完整成员清单（旧版本发现记录）；点击右侧按钮同步一次即可永久保存全部成员与邀请信息。
              </Text>
              <Button size="compact-xs" variant="light" color="cyan" onClick={onSyncLatest}>
                立即同步一次
              </Button>
            </Group>
          </Alert>
        )
      ) : (
        <ChildSeatsPanel
          run={run}
          onMutated={onMutated}
          onOpenLogs={onOpenLogs}
          onEditMaterial={onEditMaterial}
        />
      )}
    </Paper>
  );
}

/**
 * 母号空间与子号明细弹窗（从母号管理页点击空间标签或「空间信息」直接打开）：
 * 直接展示已持久化的完整空间信息（名称、ID、角色、席位、真实成员表、待接受邀请及我方子号进度），无需重新同步即可查看。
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
  onLaunchInvite: (motherId: string) => void;
  onOpenLogs: (target: LogTarget) => void;
  onEditMaterial: (target: EditMaterialTarget) => void;
}) {
  if (!mother) return null;

  const motherRuns = runs.filter((r) => r.motherId === mother.id);
  const st = RUN_STATUS_META[mother.status] ?? {
    label: mother.status,
    colorVar: 'var(--tsw-muted)',
    badgeColor: 'gray',
  };

  return (
    <Modal
      opened
      onClose={onClose}
      size={980}
      centered
      radius={12}
      zIndex={260}
      title={
        <Group gap={10} wrap="wrap">
          <span className="tsw-studio-title-icon">
            <Icon name="mothers" size={16} />
          </span>
          <div>
            <Group gap={8}>
              <Text fw={700} size="sm" ff="monospace">
                {mother.email}
              </Text>
              <Badge size="xs" variant="light" color={mother.hasTotp ? 'teal' : 'gray'}>
                {mother.hasTotp ? '已配 2FA' : '无 2FA'}
              </Badge>
              <Badge size="xs" variant="light" color={mother.hasValidSession ? 'blue' : 'gray'}>
                {mother.hasValidSession ? '会话有效' : '需重新登录'}
              </Badge>
              <span className="tsw-status-dot" style={{ color: st.colorVar, fontSize: 12 }}>
                {st.label}
              </span>
            </Group>
            <Text size="xs" c="dimmed" mt={2}>
              已发现空间 {mother.workspaceCount} 个 · 已成 Owner 子号 {mother.ownerChildrenCount} 个 · 更新于 {formatShortTime(mother.updatedAt)}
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
              variant="light"
              color="cyan"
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
                onLaunchInvite(mother.id);
              }}
            >
              邀请并设 Owner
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
                  hasTotp: mother.hasTotp,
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

        <ScrollArea.Autosize mah="66vh" offsetScrollbars>
          {!motherRuns.length ? (
            <Paper withBorder p="lg" radius={10} ta="center">
              <Text size="sm" c="dimmed">
                该母号尚未发现过空间，点击上方「同步最新空间信息」即可纯协议登录扫描其 Team 空间与成员席位。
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
