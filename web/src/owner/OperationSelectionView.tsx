import { Box, Button, Checkbox, Group, Paper, Select, SimpleGrid, Stack, Table, Text, TextInput } from '@mantine/core';
import AccountIdentity from './AccountIdentity';
import AccountWorkspaceAssignment from './AccountWorkspaceAssignment';
import { togglePage } from './childSelection';
import type { OperationSelectionState } from './useOperationSelection';
import StatusBadge from '../shared/StatusBadge';
import ListPagination from '../shared/ListPagination';
import ListSelectionBar from '../shared/ListSelectionBar';

type Props = { selection: OperationSelectionState; onRepair: (tab: 'workspaces' | 'standby') => void };
export default function OperationSelectionView({ selection: state, onRepair }: Props) {
  const { draft, mother, mothers, source, batches, selected, selection, rows, pending, loading } = state;
  const motherOptions = new Map(mothers.filter(item => item.status === 'active').map(item => [item.id, { value: item.id, label: item.loginIdentifier }]));
  if (mother) motherOptions.set(mother.id, { value: mother.id, label: mother.loginIdentifier });
  const batchOptions = new Map<string, { value: string; label: string }>([['__all__', { value: '__all__', label: '全部已导入账号（可跨批次勾选）' }], ...batches.filter(item => item.id !== draft?.excludedSourceBatchId).map(item => [item.id, { value: item.id, label: `${item.name} · ${item.memberCount} 个账号` }] as const)]);
  if (source) batchOptions.set(source.id, { value: source.id, label: `${source.name} · ${source.memberCount} 个账号` });
  const exact = new Set(selection?.members.map(item => item.accountId));
  const pageIds = rows.filter(item => item.canInvite !== false && (state.allAccounts || exact.has(item.id))).map(item => item.id);
  const selectedOnPage = pageIds.filter(id => selected.has(id)).length;
  return <Stack gap={20}>
    <Paper withBorder radius={12} p={24}><Stack gap={20}>
      <SimpleGrid cols={{ base: 1, sm: 2 }} spacing={20}>
        <Box><Select label="母号" placeholder="搜索并选择母号" searchable searchValue={state.motherSearch} onSearchChange={state.setMotherSearch} filter={({ options }) => options} data={[...motherOptions.values()]} value={draft?.motherAccountId ?? null} disabled={pending || loading} nothingFoundMessage="没有匹配的母号" onChange={value => { if (value) void state.chooseMother(value); }} />
          <Group gap={8} mt={8}><Button variant="light" size="xs" loading={pending} disabled={!draft?.motherAccountId || loading} onClick={() => void state.connectMother()}>连接并发现空间</Button>{state.motherOptionPage * 20 < state.motherTotal ? <Button variant="subtle" size="xs" onClick={state.moreMothers}>加载更多母号</Button> : null}</Group>
        </Box>
        <Box><Select label="目标空间" placeholder={draft?.motherAccountId ? '选择此母号下的空间' : '先选择母号'} data={state.discovery?.workspaces.map(item => ({ value: item.id, label: item.displayName, disabled: item.accessStatus !== 'readable' })) ?? []} value={draft?.workspaceId ?? null} disabled={pending || loading || !draft?.motherAccountId} nothingFoundMessage="尚未发现空间，请先连接母号" onChange={value => { if (value) void state.chooseWorkspace(value); }} />
          <Group gap={8} mt={8}>{state.workspaceStatus ? <Text size="xs" c={state.workspaceReady ? 'success' : 'warning'} role="status">{state.workspaceStatus}</Text> : <Text size="xs" c="dimmed">选择后自动同步成员与席位信息</Text>}{draft?.workspaceId ? <Button variant="subtle" size="xs" disabled={pending || loading} onClick={() => void state.chooseWorkspace(draft.workspaceId!, true)}>同步空间</Button> : null}</Group>
        </Box>
      </SimpleGrid>
      <Text size="sm" c="dimmed">选择母号和空间，再勾选已导入的子号。普通席位、长期使用。</Text>
    </Stack></Paper>
    <Paper withBorder radius={12} className="management-list-panel">
      <Group className="management-toolbar" justify="space-between"><Text fw={600}>选择要邀请的账号</Text><Button variant="subtle" size="sm" onClick={() => onRepair('standby')}>管理导入账号</Button></Group>
      <SimpleGrid cols={{ base: 1, sm: 2 }} p={20}>
        <Select label="账号范围" searchable searchValue={state.batchSearch} onSearchChange={state.setBatchSearch} filter={({ options }) => options} data={[...batchOptions.values()]} value={source?.id ?? '__all__'} disabled={pending || loading} onChange={value => void state.chooseBatch(value === '__all__' ? '' : value ?? '')} />
        <TextInput label="搜索账号" placeholder="输入邮箱筛选，勾选可跨页保留" value={state.accountSearch} onChange={event => state.setAccountSearch(event.currentTarget.value)} disabled={pending} />
      </SimpleGrid>
      {state.batchOptionPage * 20 < state.batchTotal ? <Button variant="subtle" size="xs" mx={20} onClick={state.moreBatches}>加载更多批次</Button> : null}
      <Group px={20} pb={12} justify="space-between"><Text size="xs" c="dimmed">自动过滤已邀请、已入群和正在处理的账号，避免重复分配空间。</Text><Checkbox label="显示已分配账号" checked={state.showAssigned} onChange={event => state.setShowAssigned(event.currentTarget.checked)} /></Group>
      <ListSelectionBar count={selected.size} total={state.rowTotal} disabled={pending || state.rowsLoading} onSelectAll={() => { void state.selectEntireBatch().catch(() => state.reload()); }} onClear={() => state.setSelected(new Set())} />
      <Table.ScrollContainer minWidth={600}><Table className="management-table" aria-busy={state.rowsLoading}>
        <Table.Thead><Table.Tr><Table.Th w={56}><Checkbox aria-label="选择本页账号" checked={pageIds.length > 0 && selectedOnPage === pageIds.length} indeterminate={selectedOnPage > 0 && selectedOnPage < pageIds.length} disabled={!pageIds.length || pending || state.rowsLoading} onChange={() => state.setSelected(togglePage(selected, pageIds))} /></Table.Th><Table.Th className="account-identity-cell">账号</Table.Th><Table.Th>登录资料</Table.Th><Table.Th>来源批次</Table.Th><Table.Th>空间与执行批次</Table.Th></Table.Tr></Table.Thead>
        <Table.Tbody>{rows.length ? rows.map(item => <Table.Tr key={item.id} data-selected={selected.has(item.id) || undefined}><Table.Td><Checkbox aria-label={`选择 ${item.identifier}`} checked={selected.has(item.id)} disabled={item.canInvite === false || !state.allAccounts && !exact.has(item.id) || pending || state.rowsLoading} onChange={() => { const next = new Set(selected); if (next.has(item.id)) next.delete(item.id); else next.add(item.id); state.setSelected(next); }} /></Table.Td><Table.Td className="account-identity-cell"><AccountIdentity identifier={item.identifier} /></Table.Td><Table.Td><StatusBadge tone={item.materialStatus === 'complete' ? 'success' : 'warning'} label={item.materialStatus === 'complete' ? '资料完整' : '需补充验证码密钥'} /></Table.Td><Table.Td><Text size="sm">{item.standbyBatch?.name ?? '未分批'}</Text></Table.Td><Table.Td><AccountWorkspaceAssignment account={item} /></Table.Td></Table.Tr>) : <Table.Tr><Table.Td colSpan={5}><Text ta="center" py={32} c="dimmed" role="status">{state.rowsLoading ? '正在读取账号…' : '暂无匹配的已导入账号'}</Text></Table.Td></Table.Tr>}</Table.Tbody>
      </Table></Table.ScrollContainer>
      <ListPagination page={state.page} pageSize={state.pageSize} total={state.rowTotal} disabled={pending || state.rowsLoading} onPageChange={state.setPage} onPageSizeChange={state.setPageSize} />
    </Paper>
  </Stack>;
}
