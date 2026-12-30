import { Alert, Group, Table, Text, Tooltip } from '@mantine/core';
import { useState } from 'react';
import { api, downloadFile } from '../api';
import { copyToClipboard } from '../shared/format';
import type { WorkspaceRunChildView, WorkspaceRunView } from '../types';
import type { EditMaterialTarget } from './EditMaterialModal';
import { Icon } from './Icons';
import type { LogTarget } from './LogDrawer';
import { MaterialCopyModal, type MaterialCopyTarget } from './MaterialCopyModal';
import { ChildStepBar } from './StepProgress';
import { Sub2StatusCell } from './Sub2StatusCell';

const CHILD_STATUS_LABEL: Record<string, { label: string; colorVar: string }> = {
  pending: { label: '排队中', colorVar: 'var(--tsw-muted)' },
  running: { label: '执行中', colorVar: 'var(--tsw-text)' },
  succeeded: { label: '已成Owner', colorVar: 'var(--tsw-bamboo-text)' },
  failed: { label: '异常失败', colorVar: 'var(--tsw-cinnabar-text)' },
  replaced: { label: '已移除', colorVar: 'var(--tsw-muted)' },
};

/**
 * 单空间下的我方邀请子号明细、Sub2API OAuth 实时授权与单号操作子表：
 * 同时复用于「母号空间详情弹窗」与「BatchStudio 展开行」。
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
  const [authorizingBatch, setAuthorizingBatch] = useState(false);
  const [stoppingSub2, setStoppingSub2] = useState(false);
  const [exporting, setExporting] = useState<'txt' | 'sub2' | 'push' | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [pushSuccess, setPushSuccess] = useState<string | null>(null);
  const [copiedKey, setCopiedKey] = useState<string | null>(null);
  const [copyModalTarget, setCopyModalTarget] = useState<MaterialCopyTarget | null>(null);

  const runIsActive = run.status === 'running';
  const readySub2Count = run.children.filter((c) => c.hasSub2Json).length;
  const authorizingSub2Count = run.children.filter((c) => c.sub2Status === 'authorizing').length;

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

  async function handleAuthorizeSub2(childIds: string[]) {
    if (!childIds.length) return;
    if (childIds.length > 1) setAuthorizingBatch(true);
    else setBusyChildId(childIds[0]!);
    setError(null);
    try {
      await api.authorizeChildrenSub2({
        childIds,
        runId: run.id,
        workspaceId: run.platformWorkspaceId ?? undefined,
      });
      onMutated();
    } catch (err) {
      setError(err instanceof Error ? err.message : '启动 Sub2API 授权失败');
    } finally {
      setAuthorizingBatch(false);
      setBusyChildId(null);
    }
  }

  async function handleDownloadSingleSub2(child: WorkspaceRunChildView) {
    setError(null);
    try {
      const safeEmail = child.email.replace(/[^a-zA-Z0-9@._+-]/g, '_');
      await downloadFile(
        `/children/${encodeURIComponent(child.childId)}/sub2.json`,
        `${safeEmail}-sub2api-import-oauth.json`,
      );
    } catch (err) {
      setError(err instanceof Error ? err.message : '下载 Sub2API JSON 失败');
    }
  }

  async function handleExportBatchSub2() {
    setExporting('sub2');
    setError(null);
    try {
      const safeName = (run.workspaceName || run.motherEmail || 'workspace').replace(
        /[^a-zA-Z0-9._-]+/g,
        '_',
      );
      await downloadFile(
        '/children/sub2/export',
        `${safeName}-sub2api-import-oauth.json`,
        {
          method: 'POST',
          body: JSON.stringify({ runId: run.id }),
        },
      );
    } catch (err) {
      setError(err instanceof Error ? err.message : '打包导出 Sub2API JSON 失败');
    } finally {
      setExporting(null);
    }
  }

  async function handlePushRunSub2() {
    setExporting('push');
    setError(null);
    setPushSuccess(null);
    try {
      const res = await api.pushChildrenSub2({ runId: run.id });
      setPushSuccess(`已直推本空间 ${res.pushedCount} 个 Sub2 账号：${res.message}`);
      onMutated();
    } catch (err) {
      setError(err instanceof Error ? err.message : '直推 Sub2API 失败');
    } finally {
      setExporting(null);
    }
  }

  async function handleExportRunChildren() {
    setExporting('txt');
    setError(null);
    try {
      const safeName = (run.workspaceName || run.motherEmail || 'workspace').replace(
        /[^a-zA-Z0-9._-]+/g,
        '_',
      );
      await downloadFile(
        `/runs/${encodeURIComponent(run.id)}/export-children.txt`,
        `${safeName}-children.txt`,
      );
    } catch (err) {
      setError(err instanceof Error ? err.message : '导出子号账密失败');
    } finally {
      setExporting(null);
    }
  }

  async function handleStopSub2() {
    setStoppingSub2(true);
    setError(null);
    try {
      await api.stopChildrenSub2();
      onMutated();
    } catch (err) {
      setError(err instanceof Error ? err.message : '停止 Sub2API 授权失败');
    } finally {
      setStoppingSub2(false);
    }
  }

  async function handleCopyMaterial(child: WorkspaceRunChildView) {
    setError(null);
    try {
      const res = await api.getChildMaterialLine(child.childId);
      const ok = await copyToClipboard(res.line);
      if (ok) {
        setCopiedKey(`mat-${child.childId}`);
        window.setTimeout(() => setCopiedKey(null), 1500);
      } else {
        setCopyModalTarget({ childId: child.childId, email: res.email, line: res.line });
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : '读取原格式账密失败');
    }
  }

  async function handleCopyEmail(child: WorkspaceRunChildView) {
    const ok = await copyToClipboard(child.email);
    if (ok) {
      setCopiedKey(`email-${child.id}`);
      window.setTimeout(() => setCopiedKey(null), 1200);
    }
  }

  if (!run.children.length) {
    return (
      <div className="tsw-child-subpanel">
        <Text size="xs" c="dimmed">
          当前空间尚未通过本系统邀请子号；点击上方「邀请子号」即可粘贴 4 段格式子号并自动完成邀请、邮箱验证码入群与授予所有者。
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
      {pushSuccess ? (
        <Alert color="teal" variant="light" py={5} mb={8} withCloseButton onClose={() => setPushSuccess(null)}>
          {pushSuccess}
        </Alert>
      ) : null}

      <Group justify="space-between" align="center" mb={8} wrap="wrap" gap={8}>
        <span className="tsw-meta-line" style={{ fontSize: 12 }}>
          <span>本空间追踪子号 {run.children.length} 个</span>
          <span className="tsw-meta-sep">·</span>
          <span>已成 Owner {run.ownerCount}</span>
          <span className="tsw-meta-sep">·</span>
          <span style={{ color: readySub2Count > 0 ? 'var(--tsw-bamboo-text)' : undefined }}>
            已存 Sub2 JSON {readySub2Count}/{run.children.length}
          </span>
          {authorizingSub2Count > 0 ? (
            <>
              <span className="tsw-meta-sep">·</span>
              <span style={{ color: 'var(--tsw-text)' }}>授权中 {authorizingSub2Count}</span>
            </>
          ) : null}
        </span>

        <Group gap={6} wrap="nowrap">
          {authorizingSub2Count > 0 ? (
            <button
              type="button"
              className="tsw-ghost-action"
              style={{ color: 'var(--tsw-cinnabar-text)' }}
              disabled={stoppingSub2}
              onClick={() => void handleStopSub2()}
            >
              <Icon name="stop" size={12} />
              <span>{stoppingSub2 ? '停止中...' : `停止授权 (${authorizingSub2Count})`}</span>
            </button>
          ) : null}
          <button
            type="button"
            className="tsw-soft-action"
            disabled={authorizingBatch}
            onClick={() => void handleAuthorizeSub2(run.children.map((c) => c.childId))}
          >
            <Icon name="spark" size={12} />
            <span>{authorizingBatch ? '启动中...' : '批量授权 Sub2 JSON'}</span>
          </button>
          <button
            type="button"
            className="tsw-ghost-action"
            disabled={readySub2Count === 0 || exporting !== null}
            onClick={() => void handleExportBatchSub2()}
          >
            <Icon name="download" size={12} />
            <span>打包导出 JSON ({readySub2Count})</span>
          </button>
          <button
            type="button"
            className="tsw-ghost-action"
            disabled={readySub2Count === 0 || exporting !== null}
            onClick={() => void handlePushRunSub2()}
          >
            <Icon name="upload" size={12} />
            <span>{exporting === 'push' ? '直推中...' : `直推 Sub2API (${readySub2Count})`}</span>
          </button>
          <button
            type="button"
            className="tsw-ghost-action"
            disabled={exporting !== null}
            onClick={() => void handleExportRunChildren()}
          >
            <Icon name="download" size={12} />
            <span>导出账密 (导入格式)</span>
          </button>
        </Group>
      </Group>

      <div style={{ overflowX: 'auto' }}>
        <Table verticalSpacing={7} horizontalSpacing={10} highlightOnHover>
          <Table.Thead>
            <Table.Tr>
              <Table.Th w={34}>#</Table.Th>
              <Table.Th>子号邮箱 / 凭据</Table.Th>
              <Table.Th w={86}>入群状态</Table.Th>
              <Table.Th>4 步进度</Table.Th>
              <Table.Th>Sub2 JSON 授权与实时进度</Table.Th>
              <Table.Th ta="right">单号操作</Table.Th>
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
              const isAuthorizing = child.sub2Status === 'authorizing';

              return (
                <Table.Tr key={child.id}>
                  <Table.Td>
                    <Text size="xs" ff="monospace" c="dimmed">
                      {child.ordinal}
                    </Text>
                  </Table.Td>
                  <Table.Td>
                    <div style={{ display: 'flex', flexDirection: 'column', gap: 2 }}>
                      <button
                        type="button"
                        className="tsw-email-copy-btn"
                        style={{ justifyContent: 'flex-start' }}
                        title="点击复制子号邮箱"
                        onClick={() => void handleCopyEmail(child)}
                      >
                        <span>{child.email}</span>
                        <Icon name={copiedKey === `email-${child.id}` ? 'check' : 'copy'} size={12} />
                      </button>
                      <span className="tsw-meta-line" style={{ justifyContent: 'flex-start' }}>
                        <span>{child.hasPickupUrl ? '邮箱 OTP' : '密码登录'}</span>
                        <span className="tsw-meta-sep">·</span>
                        <span>{child.hasTotp ? '2FA' : '无 2FA'}</span>
                        {child.activeProxyTag ? (
                          <>
                            <span className="tsw-meta-sep">·</span>
                            <span style={{ fontFamily: 'var(--tsw-font-mono)' }}>
                              {child.activeProxyTag}
                            </span>
                          </>
                        ) : null}
                      </span>
                    </div>
                  </Table.Td>
                  <Table.Td>
                    <span className="tsw-status-dot" style={{ color: st.colorVar, fontSize: 12 }}>
                      {st.label}
                    </span>
                    {child.errorMsg ? (
                      <Tooltip label={child.errorMsg} multiline maw={340} withArrow>
                        <Text size="xs" c="red" lineClamp={1} style={{ maxWidth: 110 }}>
                          {child.errorMsg}
                        </Text>
                      </Tooltip>
                    ) : null}
                  </Table.Td>
                  <Table.Td>
                    <ChildStepBar step={child.step} status={child.status} />
                  </Table.Td>
                  <Table.Td>
                    <Sub2StatusCell
                      status={child.sub2Status}
                      step={child.sub2Step}
                      hasJson={child.hasSub2Json}
                      expiresAt={child.sub2ExpiresAt}
                      updatedAt={child.sub2UpdatedAt}
                      workspaceId={child.sub2WorkspaceId}
                      error={child.sub2Error}
                    />
                  </Table.Td>
                  <Table.Td>
                    <Group gap={3} justify="flex-end" wrap="nowrap">
                      <button
                        type="button"
                        className={child.hasSub2Json ? 'tsw-ghost-action' : 'tsw-soft-action'}
                        disabled={isAuthorizing || isBusy}
                        title={
                          child.hasSub2Json
                            ? '重新执行 Codex OAuth 授权并覆盖数据库中的 Sub2API JSON'
                            : '执行纯协议 Codex OAuth 授权获取 Sub2API JSON 并加密存入数据库'
                        }
                        onClick={() => void handleAuthorizeSub2([child.childId])}
                      >
                        {isAuthorizing ? '授权中...' : child.hasSub2Json ? '重获 JSON' : '授权 Sub2'}
                      </button>

                      {child.hasSub2Json ? (
                        <button
                          type="button"
                          className="tsw-soft-action"
                          title="导出该子号已存数据库的 Sub2API JSON 文件"
                          onClick={() => void handleDownloadSingleSub2(child)}
                        >
                          导出 JSON
                        </button>
                      ) : null}

                      <button
                        type="button"
                        className="tsw-ghost-action"
                        title="按导入原格式复制 账号----密码----2FA----取件URL"
                        onClick={() => void handleCopyMaterial(child)}
                      >
                        {copiedKey === `mat-${child.childId}` ? '已复制账密' : '复制账密'}
                      </button>

                      {!isOwner ? (
                        <>
                          <button
                            type="button"
                            className="tsw-ghost-action"
                            disabled={runIsActive || isBusy}
                            onClick={() => void handleRetry(child)}
                          >
                            重试
                          </button>
                          <button
                            type="button"
                            className="tsw-ghost-action"
                            disabled={runIsActive}
                            onClick={() =>
                              onEditMaterial({
                                kind: 'child',
                                id: child.childId,
                                email: child.email,
                                hasTotp: child.hasTotp,
                                hasPickupUrl: child.hasPickupUrl,
                              })
                            }
                          >
                            修正
                          </button>
                        </>
                      ) : null}

                      <button
                        type="button"
                        className="tsw-ghost-action"
                        title="查看该子号实时终端日志（含入群与 Sub2 授权步骤）"
                        onClick={() =>
                          onOpenLogs({
                            title: `子号 ${child.email}`,
                            runId: run.id,
                            childId: child.childId,
                          })
                        }
                      >
                        日志
                      </button>
                    </Group>
                  </Table.Td>
                </Table.Tr>
              );
            })}
          </Table.Tbody>
        </Table>
      </div>

      <MaterialCopyModal target={copyModalTarget} onClose={() => setCopyModalTarget(null)} />
    </div>
  );
}
