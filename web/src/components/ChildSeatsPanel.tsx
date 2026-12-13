import { ActionIcon, Alert, Badge, Button, Group, Table, Text, Tooltip } from '@mantine/core';
import { useState } from 'react';
import { api } from '../api';
import { copyToClipboard } from '../shared/format';
import type { WorkspaceRunChildView, WorkspaceRunView } from '../types';
import type { EditMaterialTarget } from './EditMaterialModal';
import { Icon } from './Icons';
import type { LogTarget } from './LogDrawer';
import { ChildStepBar } from './StepProgress';

const CHILD_STATUS_LABEL: Record<string, { label: string; colorVar: string }> = {
  pending: { label: '排队中', colorVar: 'var(--tsw-muted)' },
  running: { label: '执行中', colorVar: 'var(--tsw-primary)' },
  succeeded: { label: '已成Owner', colorVar: 'var(--tsw-bamboo)' },
  failed: { label: '异常失败', colorVar: 'var(--tsw-cinnabar)' },
  replaced: { label: '已替换', colorVar: 'var(--tsw-muted)' },
};

/**
 * 单空间下的子号明细与单号异常处理子表：
 * 同时复用于「邀请并设 Owner Studio 弹窗展开行」与「母号管理详情弹窗」。
 * 支持查看每个子号的 4 步进度、独立粘性代理标签、失败诊断，并一键执行单号重试 / 改密重试 / 空闲池换号 / 日志查看。
 */
export function ChildSeatsPanel({
  run,
  onMutated,
  onOpenLogs,
  onEditMaterial,
}: {
  run: WorkspaceRunView;
  onMutated: () => void;
  onOpenLogs: (target: LogTarget) => void;
  onEditMaterial: (target: EditMaterialTarget) => void;
}) {
  const [busyChildId, setBusyChildId] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [copiedId, setCopiedId] = useState<string | null>(null);

  const runIsActive = run.status === 'running';

  async function handleRetry(child: WorkspaceRunChildView) {
    setBusyChildId(child.childId);
    setError(null);
    try {
      await api.retryChild(run.id, child.childId);
      onMutated();
    } catch (err) {
      setError(err instanceof Error ? err.message : '子号重试失败');
    } finally {
      setBusyChildId(null);
    }
  }

  async function handleReplace(child: WorkspaceRunChildView) {
    setBusyChildId(child.childId);
    setError(null);
    try {
      await api.replaceChild(run.id, child.childId);
      onMutated();
    } catch (err) {
      setError(err instanceof Error ? err.message : '空闲池换号失败');
    } finally {
      setBusyChildId(null);
    }
  }

  async function handleCopyEmail(child: WorkspaceRunChildView) {
    const ok = await copyToClipboard(child.email);
    if (ok) {
      setCopiedId(child.id);
      window.setTimeout(() => setCopiedId(null), 1200);
    }
  }

  if (!run.children.length) {
    return (
      <div className="tsw-child-subpanel">
        <Text size="xs" c="dimmed">
          当前空间尚未分配子号（可先启动「邀请并设 Owner」自动从空闲子号池锁定并邀请）。
        </Text>
      </div>
    );
  }

  return (
    <div className="tsw-child-subpanel">
      {error ? (
        <Alert color="red" variant="light" py={5} mb={8} withCloseButton onClose={() => setError(null)}>
          {error}
        </Alert>
      ) : null}

      <Table verticalSpacing={6} horizontalSpacing={10} highlightOnHover>
        <Table.Thead>
          <Table.Tr>
            <Table.Th w={44}>#</Table.Th>
            <Table.Th>子号邮箱</Table.Th>
            <Table.Th w={96}>状态</Table.Th>
            <Table.Th>4 步进度（邀→登→入→Owner）</Table.Th>
            <Table.Th w={156}>独立代理 / 诊断</Table.Th>
            <Table.Th w={230} ta="right">
              单号操作
            </Table.Th>
          </Table.Tr>
        </Table.Thead>
        <Table.Tbody>
          {run.children.map((child) => {
            const st = CHILD_STATUS_LABEL[child.status] ?? {
              label: child.status,
              colorVar: 'var(--tsw-muted)',
            };
            const isOwner = child.step === 'owner' && child.status === 'succeeded';
            const isBusy = busyChildId === child.childId;

            return (
              <Table.Tr key={child.id}>
                <Table.Td>
                  <Text size="xs" ff="monospace" c="dimmed">
                    {child.ordinal}
                  </Text>
                </Table.Td>
                <Table.Td>
                  <Group gap={6} wrap="nowrap">
                    <button
                      type="button"
                      className="tsw-email-copy-btn"
                      title="点击复制子号邮箱"
                      onClick={() => void handleCopyEmail(child)}
                    >
                      <span className="tsw-mono-ellipsis">{child.email}</span>
                      <Icon name={copiedId === child.id ? 'check' : 'copy'} size={12} />
                    </button>
                    <Badge size="xs" variant="light" color={child.hasTotp ? 'teal' : 'gray'}>
                      {child.hasTotp ? '2FA' : '无2FA'}
                    </Badge>
                  </Group>
                </Table.Td>
                <Table.Td>
                  <span className="tsw-status-dot" style={{ color: st.colorVar, fontSize: 12 }}>
                    {st.label}
                  </span>
                </Table.Td>
                <Table.Td>
                  <ChildStepBar step={child.step} status={child.status} />
                </Table.Td>
                <Table.Td>
                  {child.errorMsg ? (
                    <Tooltip label={child.errorMsg} multiline maw={340} withArrow>
                      <Text size="xs" c="red" lineClamp={1} style={{ maxWidth: 160 }}>
                        {child.errorMsg}
                      </Text>
                    </Tooltip>
                  ) : child.activeProxyTag ? (
                    <Badge
                      size="xs"
                      variant="outline"
                      color="gray"
                      style={{ fontFamily: 'var(--mantine-font-family-monospace)' }}
                    >
                      {child.activeProxyTag}
                    </Badge>
                  ) : (
                    <Text size="xs" c="dimmed">
                      {child.role === 'owner' ? 'Owner 已确认' : '—'}
                    </Text>
                  )}
                </Table.Td>
                <Table.Td>
                  <Group gap={4} justify="flex-end" wrap="nowrap">
                    {!isOwner ? (
                      <>
                        <Tooltip label={runIsActive ? '等待本轮结束后重试' : '仅重试该子号，已完成子号自动跳过'}>
                          <Button
                            size="compact-xs"
                            variant="light"
                            color="blue"
                            disabled={runIsActive}
                            loading={isBusy}
                            onClick={() => void handleRetry(child)}
                          >
                            重试
                          </Button>
                        </Tooltip>
                        <Tooltip label="修正该子号密码或 2FA 密钥">
                          <Button
                            size="compact-xs"
                            variant="default"
                            disabled={runIsActive}
                            onClick={() =>
                              onEditMaterial({
                                kind: 'child',
                                id: child.childId,
                                email: child.email,
                                hasTotp: child.hasTotp,
                              })
                            }
                          >
                            改密
                          </Button>
                        </Tooltip>
                        <Tooltip label={runIsActive ? '等待本轮结束后换号' : '将该子号标为异常并从空闲子号池补位新号'}>
                          <Button
                            size="compact-xs"
                            variant="light"
                            color="orange"
                            disabled={runIsActive}
                            loading={isBusy}
                            onClick={() => void handleReplace(child)}
                          >
                            换号
                          </Button>
                        </Tooltip>
                      </>
                    ) : null}
                    <Tooltip label="查看该子号终端日志">
                      <ActionIcon
                        size="sm"
                        variant="subtle"
                        color="gray"
                        onClick={() =>
                          onOpenLogs({
                            title: `子号 ${child.email}`,
                            runId: run.id,
                            childId: child.childId,
                          })
                        }
                      >
                        <Icon name="terminal" size={13} />
                      </ActionIcon>
                    </Tooltip>
                  </Group>
                </Table.Td>
              </Table.Tr>
            );
          })}
        </Table.Tbody>
      </Table>
    </div>
  );
}
