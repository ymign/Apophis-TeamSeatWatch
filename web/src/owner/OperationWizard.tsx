import { Box, Button, Group, Paper, Stack, Text, Title } from '@mantine/core';
import { useCallback, useEffect, useRef, useState } from 'react';
import ActionNotice from '../shared/ActionNotice';
import { useActionFeedback } from '../shared/useActionFeedback';
import WorkflowSteps from '../shared/WorkflowSteps';
import StatusBadge, { type StatusTone } from '../shared/StatusBadge';
import { useOperationSelection } from './useOperationSelection';
import { useBatchOperation } from './useBatchOperation';
import { useBatchOwnership } from './useBatchOwnership';
import type { OperationStep } from './operationWizardState';
import type { OperationStartContext } from './batchOperations';
import OwnerIcon from './OwnerIcon';
import BatchExecutionView from './BatchExecutionView';
import BatchOwnershipView from './BatchOwnershipView';
import AccountOperationLogDialog from './AccountOperationLogDialog';
import type { AccountLogSelection } from './accountOperationLogs';
import OperationSelectionView from './OperationSelectionView';
import OperationRecordsView from './OperationRecordsView';
import { seatTypeLabel } from './seatTypes';

type Props = { active?: boolean; onRepair: (tab: 'workspaces' | 'standby') => void; onOpenCards: (batchId: string) => void; onOpenRotation: (batchId: string) => void; startNextBatch?: OperationStartContext | null };
const steps = ['选择母号与账号', '发送邀请', '接受邀请入群', '授予所有者', '本轮结果'];

export default function OperationWizard({ active = true, onRepair, startNextBatch = null }: Props) {
  const [step, setStep] = useState<OperationStep>(0);
  const [view, setView] = useState<'run' | 'records'>('run');
  const [notice, setFeedback, dismissNotice] = useActionFeedback('');
  const [noticeTone, setNoticeTone] = useState<StatusTone>('error');
  const setNotice = useCallback((message: string, tone: StatusTone = 'error') => { setNoticeTone(tone); setFeedback(message); }, [setFeedback]);
  const [historical, setHistorical] = useState(false);
  const [logSelection, setLogSelection] = useState<AccountLogSelection | null>(null);
  const task = useBatchOperation(active && view === 'run', setNotice);
  const batch = task.operationBatch;
  const openLogs = (accountId: string, identifier: string) => { if (batch) setLogSelection({ batchId: batch.id, accountId, identifier }); };
  const frozen = Boolean(task.joinOperation || historical || (batch && !['planned', 'draft'].includes(batch.status)));
  const selection = useOperationSelection(active && view === 'run' && step === 0 && !frozen, setNotice, task.open);
  const ownership = useBatchOwnership(active && view === 'run' && step >= 2, batch, setNotice);
  const restored = useRef('');
  const nextBatchHandled = useRef(0);
  const selectionLoading = !frozen && selection.loading;
  const busy = Boolean(task.pending) || selection.pending || Boolean(ownership.pending);
  const frontier = selection.dirty && !frozen ? 0 : !batch ? 0 : !task.progress.invited ? 1 : ownership.view?.joinedCount ? 4 : 2;

  useEffect(() => {
    if (!batch || restored.current === batch.id) return;
    restored.current = batch.id; setStep(task.progress.invited ? 2 : 1);
  }, [batch?.id, task.progress.invited]);
  useEffect(() => {
    if (!active || !startNextBatch || startNextBatch.requestId <= nextBatchHandled.current || busy) return;
    nextBatchHandled.current = startNextBatch.requestId;
    void selection.newOperation(startNextBatch).then(saved => { if (saved) { setHistorical(false); restored.current = ''; setStep(0); setView('run'); } });
  }, [active, startNextBatch, busy]);

  async function next() {
    if (busy || task.loading || selectionLoading) return;
    setNotice('');
    if (step === 0 && !frozen) {
      const prepared = await selection.prepare();
      if (!prepared) return;
      restored.current = prepared.id; task.accept(prepared); setStep(1);
    } else if (step < frontier) { setStep((step + 1) as OperationStep); task.setPage(1); }
  }
  async function newOperation() {
    if (busy || !await selection.newOperation()) return;
    restored.current = ''; setHistorical(false); setView('run'); setStep(0); setNotice('');
  }
  function changeStep(value: number) {
    if (!busy && value <= frontier && value !== step) { setStep(value as OperationStep); task.setPage(1); setNotice(''); }
  }
  const motherName = frozen || step > 0 ? batch?.motherAccountName : selection.mother?.loginIdentifier;
  const workspaceName = frozen || step > 0 ? batch?.workspaceName : selection.discovery?.workspaces.find(item => item.id === selection.draft?.workspaceId)?.displayName;
  const sourceName = frozen || step > 0 ? batch?.sourceBatchName : selection.source?.name ?? (selection.selected.size ? '自选账号' : undefined);
  const count = frozen || step > 0 ? batch?.targetCount ?? 0 : selection.selected.size;
  const allJoined = count > 0 && ownership.view?.joinedCount === count;
  const allOwners = count > 0 && ownership.view?.ownerCount === count;
  const complete = [Boolean(batch && (frozen || !selection.dirty)), task.progress.allInvited, allJoined, allOwners, allOwners];
  const cannotNext = step === 0 && !frozen ? Boolean(selection.nextBlocker) : step >= frontier;
  const nextReason = step === 0 && !frozen ? selection.nextBlocker : step === 2 ? `已加入 ${ownership.view?.joinedCount ?? 0} / ${count}` : step >= 3 ? `所有者 ${ownership.view?.ownerCount ?? 0} / ${count}` : '';

  return <section aria-label="开始操作" className="management-page operation-page"><AccountOperationLogDialog selection={active ? logSelection : null} onClose={() => setLogSelection(null)} /><Stack gap={24}>
    <Group className="management-subheader" justify="space-between"><Group gap={12}><Box className="management-page-icon"><OwnerIcon name="operation" size={20} /></Box><Title order={2}>开始操作</Title></Group><Group gap={8}>
      <Button variant="default" disabled={busy} onClick={() => { setView(view === 'records' ? 'run' : 'records'); setNotice(''); }}>{view === 'records' ? '返回本轮操作' : '操作记录'}</Button>
      <Button variant="default" disabled={busy} onClick={() => void newOperation()}>新建操作</Button>
      {view === 'run' ? <Button variant="default" disabled={busy || task.loading || selectionLoading} leftSection={<OwnerIcon name="refresh" size={16} />} onClick={() => { setNotice(''); if (step === 0 && !frozen) selection.reload(); else { task.refresh(); ownership.refresh(); } }}>刷新</Button> : null}
    </Group></Group>
    <ActionNotice message={notice} tone={noticeTone} onClose={dismissNotice} />
    {view === 'records' ? <OperationRecordsView active={active} onOpen={id => { restored.current = ''; setHistorical(id !== selection.draft?.executionBatchId); task.open(id); setStep(1); setView('run'); setNotice(''); }} /> : <>
      <WorkflowSteps steps={steps.map((label, index) => ({ label, complete: Boolean(complete[index]), available: index <= frontier, status: complete[index] ? '已完成' : index === 1 && task.joinOperation?.activeTaskCount || index === 2 && ownership.view?.acceptanceActiveCount || index === 3 && ownership.view?.activeCount ? '进行中' : index === step ? '待处理' : '待开始' }))} current={step} onChange={changeStep} />
      <Paper withBorder radius={12} className="operation-context">
        <Box className="operation-context-item"><Text size="xs" c="dimmed">母号</Text><Text size="sm" fw={600} title={motherName}>{motherName ?? '待选择'}</Text></Box>
        <Box className="operation-context-item"><Text size="xs" c="dimmed">目标空间</Text><Group gap={8}><Text size="sm" fw={600}>{workspaceName ?? '待选择'}</Text><StatusBadge tone="indigo" label={seatTypeLabel(task.joinOperation?.targetSeatType ?? task.joinPreview?.targetSeatType ?? 'default')} /></Group></Box>
        <Box className="operation-context-item"><Text size="xs" c="dimmed">来源批次</Text><Text size="sm" fw={600}>{sourceName ?? '待选择'}{sourceName ? ` · ${count} 个账号` : ''}</Text></Box>
        <Box className="operation-context-item"><Text size="xs" c="dimmed">使用期限</Text><Text size="sm" fw={600}>长期使用</Text></Box>
      </Paper>
      {step === 0 && !frozen ? <OperationSelectionView selection={selection} onRepair={onRepair} /> : step >= 2 ? <BatchOwnershipView state={ownership} acceptance={step === 2} result={step === 4} onLogs={openLogs} /> : <BatchExecutionView task={task} step={step} onLogs={openLogs} onReturnToOAuth={() => changeStep(2)} onOpenOriginal={id => { restored.current=''; setHistorical(true); task.open(id); setStep(1); setNotice(''); }} />}
      <Group className="operation-footer" justify="space-between"><Group gap={12}><Button variant="default" disabled={step === 0 || busy} onClick={() => changeStep(step - 1)}>上一步</Button><Text size="sm" c="dimmed">第 {step + 1} / 5 步</Text></Group><Group gap={12}>
        {nextReason ? <Text size="sm" c="dimmed" role="status">{nextReason}</Text> : null}
        {step < 4 ? <Button disabled={busy || task.loading || selectionLoading || cannotNext} loading={step === 0 && selection.pending} onClick={() => void next()}>{step === 0 && !frozen ? '核对并下一步' : step === 1 ? '接受邀请并入群' : step === 2 ? '继续授予所有者' : '查看本轮结果'}</Button> : null}
      </Group></Group>
    </>}
  </Stack></section>;
}
