import { Stack, Text } from '@mantine/core';
import type { components } from '../generated/owner';
import StatusBadge from '../shared/StatusBadge';

export default function AccountWorkspaceAssignment({ account }: { account: components['schemas']['TargetAccount'] }) {
  const assignments = account.workspaceAssignments ?? [];
  if (!assignments.length) return <Text size="xs" c="dimmed">未分配空间</Text>;
  return <Stack gap={4}>{assignments.map(item => <Stack gap={2} key={`${item.batchId}:${item.state}`}>
    <Text size="sm" title={item.workspaceId}>{item.workspaceName}</Text>
    <Text size="xs" c="dimmed">{item.batchName}</Text>
    <StatusBadge tone={item.state === 'joined' ? 'success' : 'warning'} label={item.state === 'joined' ? '已加入' : item.state === 'invited' ? '已邀请，待接受' : '正在处理，已占用'} />
  </Stack>)}</Stack>;
}
