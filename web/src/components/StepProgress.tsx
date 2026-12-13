import { Tooltip } from '@mantine/core';
import type { ChildRunStatus, ChildStep, MotherStep, RunStatus } from '../types';
import { Icon } from './Icons';

type NodeState = 'done' | 'active' | 'error' | 'warn' | 'idle';

const MOTHER_STAGES: { key: MotherStep; label: string }[] = [
  { key: 'login', label: '登录' },
  { key: 'discover', label: '发现' },
  { key: 'invite', label: '邀请' },
  { key: 'accept', label: '入群' },
  { key: 'grant_owner', label: '所有者' },
];

const MOTHER_ORDER: Record<MotherStep, number> = {
  pending: -1,
  login: 0,
  discover: 1,
  invite: 2,
  accept: 3,
  grant_owner: 4,
  done: 5,
};

/**
 * 母号 / 空间 5 步水平步骤条：
 * 直观展示「登录 → 发现 → 邀请 → 入群 → 所有者」每个阶段的实时进度与失败/跳过定位。
 */
export function MotherStepBar({
  step,
  status,
  targetCount = 0,
  invitedCount = 0,
  joinedCount = 0,
  ownerCount = 0,
  compact = false,
}: {
  step: MotherStep;
  status: RunStatus | string;
  targetCount?: number;
  invitedCount?: number;
  joinedCount?: number;
  ownerCount?: number;
  compact?: boolean;
}) {
  const currentIdx = MOTHER_ORDER[step] ?? -1;

  function resolveState(idx: number): NodeState {
    if (status === 'completed' || step === 'done') {
      return 'done';
    }
    if (status === 'discovered' && idx <= 1) {
      return 'done';
    }
    if (idx < currentIdx) {
      return 'done';
    }
    if (idx === currentIdx) {
      if (status === 'running') return 'active';
      if (status === 'failed') return 'error';
      if (status === 'partial' || status === 'skipped' || status === 'paused') return 'warn';
      if (status === 'queued') return 'active';
    }
    return 'idle';
  }

  function stageLabel(stageKey: MotherStep, base: string): string {
    if (compact || targetCount <= 0) return base;
    if (stageKey === 'invite' && (invitedCount > 0 || currentIdx >= 2)) {
      return `${base} ${invitedCount}/${targetCount}`;
    }
    if (stageKey === 'accept' && (joinedCount > 0 || currentIdx >= 3)) {
      return `${base} ${joinedCount}/${targetCount}`;
    }
    if (stageKey === 'grant_owner' && (ownerCount > 0 || currentIdx >= 4)) {
      return `${base} ${ownerCount}/${targetCount}`;
    }
    return base;
  }

  return (
    <div className={`tsw-stepper ${compact ? 'tsw-stepper-compact' : ''}`} role="list" aria-label="母号流水线步骤">
      {MOTHER_STAGES.map((stage, idx) => {
        const state = resolveState(idx);
        const label = stageLabel(stage.key, stage.label);
        return (
          <div key={stage.key} className="tsw-step-item" role="listitem">
            {idx > 0 ? <span className={`tsw-step-line tsw-step-line-${state === 'idle' ? 'idle' : state}`} /> : null}
            <Tooltip label={`${idx + 1}. ${label}`} withArrow openDelay={250}>
              <span className={`tsw-step-pill tsw-step-${state}`}>
                <span className="tsw-step-dot">
                  {state === 'done' ? (
                    <Icon name="check" size={10} />
                  ) : state === 'error' ? (
                    <Icon name="x" size={10} />
                  ) : (
                    <span>{idx + 1}</span>
                  )}
                </span>
                <span className="tsw-step-text">{label}</span>
              </span>
            </Tooltip>
          </div>
        );
      })}
    </div>
  );
}

const CHILD_STAGES: { key: ChildStep; label: string }[] = [
  { key: 'assigned', label: '分配' },
  { key: 'invited', label: '邀请' },
  { key: 'joined', label: '入群' },
  { key: 'owner', label: '所有者' },
];

function childStageIndex(step: ChildStep): number {
  switch (step) {
    case 'assigned':
      return 0;
    case 'invited':
      return 1;
    case 'accepting':
      return 2;
    case 'joined':
      return 2;
    case 'owner':
      return 3;
    default:
      return 0;
  }
}

/**
 * 单子号 4 步微步骤条：
 * 直观展示每个子号当前卡在哪一步（「分配 → 邀请 → 入群 → 所有者」）。
 */
export function ChildStepBar({
  step,
  status,
}: {
  step: ChildStep;
  status: ChildRunStatus | string;
}) {
  const currentIdx = childStageIndex(step);

  function resolveState(idx: number): NodeState {
    if (step === 'owner' && status === 'succeeded') {
      return 'done';
    }
    if (idx < currentIdx) {
      return 'done';
    }
    if (idx === currentIdx) {
      if (status === 'failed') return 'error';
      if (status === 'running') return 'active';
      // 已完成本步等待下一步触发（例如 invited / joined 且 pending）
      if (step === 'invited' || step === 'joined') return 'done';
      if (step === 'accepting') return 'active';
      return 'warn';
    }
    // 当 step === 'invited' 且非失败时，下一步(入群)尚未开始；step === 'joined' 时，下一步(所有者)尚未开始
    return 'idle';
  }

  return (
    <div className="tsw-stepper tsw-stepper-child" role="list" aria-label="子号状态步骤">
      {CHILD_STAGES.map((stage, idx) => {
        const state = resolveState(idx);
        return (
          <div key={stage.key} className="tsw-step-item" role="listitem">
            {idx > 0 ? <span className={`tsw-step-line tsw-step-line-${state === 'idle' ? 'idle' : state}`} /> : null}
            <span className={`tsw-step-pill tsw-step-${state}`}>
              <span className="tsw-step-dot">
                {state === 'done' ? (
                  <Icon name="check" size={9} />
                ) : state === 'error' ? (
                  <Icon name="x" size={9} />
                ) : (
                  <span>{idx + 1}</span>
                )}
              </span>
              <span className="tsw-step-text">{stage.label}</span>
            </span>
          </div>
        );
      })}
    </div>
  );
}
