import { Badge, Button, Group, Modal, Paper, ScrollArea, Stack, Text } from '@mantine/core';
import {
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
 * 母号空间与子号明细弹窗（从母号管理页点击「明细」打开）：
 * 直观展示该母号全部已发现空间、席位占用与剩余空位，并内嵌每个空间下的子号 4 步进度与单号异常处理操作。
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
      size={960}
      centered
      radius={12}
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
              发现空间 {mother.workspaceCount} 个 · 已成 Owner 子号 {mother.ownerChildrenCount} 个 · 更新于 {formatShortTime(mother.updatedAt)}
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
              leftSection={<Icon name="compass" size={13} />}
              onClick={() => {
                onClose();
                onLaunchDiscover(mother.id);
              }}
            >
              重新发现空间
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

        <ScrollArea.Autosize mah="64vh" offsetScrollbars>
          {!motherRuns.length ? (
            <Paper withBorder p="lg" radius={10} ta="center">
              <Text size="sm" c="dimmed">
                该母号尚未执行过空间发现或邀请任务，可点击上方「重新发现空间」或「邀请并设 Owner」。
              </Text>
            </Paper>
          ) : (
            <Stack gap="sm" pr={4}>
              {motherRuns.map((run) => {
                const rem = workspaceRemainingSeats(run);
                const rMeta = RUN_STATUS_META[run.status] ?? {
                  label: run.status,
                  colorVar: 'var(--tsw-muted)',
                  badgeColor: 'gray',
                };
                return (
                  <Paper key={run.id} withBorder radius={10} p="sm">
                    <Group justify="space-between" align="center" mb={8} wrap="wrap" gap={8}>
                      <Group gap={8} wrap="wrap">
                        <Text fw={700} size="sm">
                          {run.workspaceName || '尚未扫描到 Team 空间'}
                        </Text>
                        {run.motherRole ? (
                          <Badge size="xs" variant="light" color={run.motherRole === 'owner' ? 'teal' : 'gray'}>
                            {run.motherRole === 'owner' ? 'Owner' : run.motherRole}
                          </Badge>
                        ) : null}
                        {run.seatLimit != null && run.seatUsed != null ? (
                          <Badge
                            size="xs"
                            variant="light"
                            color={rem && rem > 0 ? 'blue' : 'gray'}
                            style={{ fontFamily: 'var(--mantine-font-family-monospace)' }}
                          >
                            席位 {run.seatUsed}/{run.seatLimit} · {rem && rem > 0 ? `余 ${rem}` : '已满'}
                          </Badge>
                        ) : null}
                        <Badge size="xs" variant="outline" color="teal">
                          Owner {run.ownerCount}/{run.children.length || run.targetCount}
                        </Badge>
                        <span className="tsw-status-dot" style={{ color: rMeta.colorVar, fontSize: 12 }}>
                          {rMeta.label}
                        </span>
                      </Group>
                      <Button
                        size="compact-xs"
                        variant="subtle"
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

                    {run.errorMsg ? (
                      <Text size="xs" c={run.status === 'failed' ? 'red' : 'orange'} mb={8}>
                        诊断：{run.errorMsg}
                      </Text>
                    ) : null}

                    <ChildSeatsPanel
                      run={run}
                      onMutated={onMutated}
                      onOpenLogs={onOpenLogs}
                      onEditMaterial={onEditMaterial}
                    />
                  </Paper>
                );
              })}
            </Stack>
          )}
        </ScrollArea.Autosize>
      </Stack>
    </Modal>
  );
}
