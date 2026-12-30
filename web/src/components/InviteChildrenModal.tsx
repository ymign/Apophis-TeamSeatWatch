import {
  Alert,
  Button,
  FileInput,
  Group,
  Modal,
  NumberInput,
  Paper,
  Select,
  Stack,
  Switch,
  Table,
  Text,
  Textarea,
} from '@mantine/core';
import { useEffect, useMemo, useState } from 'react';
import { api } from '../api';
import { parseAccountPreviewLines } from '../shared/accountParser';
import { formatWorkspaceRole, workspaceRemainingSeats } from '../shared/format';
import type {
  AppSettings,
  BatchTaskDetailView,
  MotherAccountView,
} from '../types';
import { Icon } from './Icons';

export interface InviteModalTarget {
  mother: MotherAccountView;
  runId?: string | undefined;
}

/**
 * 定向邀请子号现场导入弹窗（点击母号行的「邀请」或空间详情内的「邀请子号」直接弹出）：
 * - 用户现场粘贴或上传本次要邀请的子号（支持 `账号----密码----2FA` 或 `账号----密码----2FA----取件URL`）；
 * - 实时标注每个子号将采用的登录模式（含取件 URL → 优先邮箱验证码登录，避开二验邮箱风险；不含取件 URL → 密码+2FA）；
 * - 提交后仅针对本次导入的子号启动「邀请 → 子号邮箱OTP登录接受 → 母号授予所有者」全链路，并立刻打开实时工作台观察进度。
 */
export function InviteChildrenModal({
  target,
  settings,
  onClose,
  onStarted,
}: {
  target: InviteModalTarget | null;
  settings: AppSettings;
  onClose: () => void;
  onStarted: (batch: BatchTaskDetailView, importedCount: number) => void;
}) {
  const [selectedRunId, setSelectedRunId] = useState<string>('');
  const [text, setText] = useState('');
  const [file, setFile] = useState<File | null>(null);
  const [childConcurrency, setChildConcurrency] = useState<number>(settings.childConcurrency || 4);
  const [autoSub2, setAutoSub2] = useState<boolean>(settings.autoSub2AfterOwner ?? false);
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState('');

  const mother = target?.mother ?? null;
  const workspaces = mother?.workspaces ?? [];

  useEffect(() => {
    if (!target) return;
    const defaultRun =
      target.runId ||
      target.mother.workspaces.find((w) => w.role === 'owner')?.runId ||
      target.mother.workspaces[0]?.runId ||
      '';
    setSelectedRunId(defaultRun);
    setText('');
    setFile(null);
    setChildConcurrency(settings.childConcurrency || 4);
    setAutoSub2(settings.autoSub2AfterOwner ?? false);
    setError('');
  }, [target?.mother.id, target?.runId, settings.childConcurrency, settings.autoSub2AfterOwner]);

  const activeWs = useMemo(
    () => workspaces.find((w) => w.runId === selectedRunId) ?? workspaces[0] ?? null,
    [workspaces, selectedRunId],
  );

  const preview = useMemo(
    () => parseAccountPreviewLines(text, { forbidEmail: mother?.email }),
    [text, mother?.email],
  );
  const validRows = preview.filter((r) => r.valid);
  const otpLoginCount = validRows.filter((r) => r.hasPickupUrl).length;
  const passwordLoginCount = validRows.length - otpLoginCount;
  const invalidCount = preview.length - validRows.length;

  const remainingSeats = activeWs ? workspaceRemainingSeats(activeWs) : null;
  const pendingSeats = activeWs?.pendingInvitesCount ?? 0;
  const memberCount = activeWs?.memberCount ?? activeWs?.seatUsed ?? null;
  const exceedsSeats = remainingSeats != null && validRows.length > remainingSeats;

  async function handleFile(next: File | null) {
    setFile(next);
    if (!next) return;
    try {
      setText(await next.text());
      setError('');
    } catch {
      setError('文件读取失败，请确认是 UTF-8 编码的 TXT 文件');
    }
  }

  async function submit() {
    if (!mother || validRows.length === 0) return;
    setSubmitting(true);
    setError('');
    try {
      const resp = await api.inviteMotherChildren(mother.id, {
        content: text,
        runId: selectedRunId || undefined,
        childConcurrency,
        autoSub2,
      });
      setText('');
      setFile(null);
      onStarted(resp.batch, resp.importResult.imported);
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : '发起邀请失败');
    } finally {
      setSubmitting(false);
    }
  }

  return (
    <Modal
      opened={target !== null}
      onClose={() => {
        if (!submitting) onClose();
      }}
      size={820}
      centered
      radius={12}
      zIndex={320}
      title={
        <Group gap={10}>
          <span className="tsw-studio-title-icon">
            <Icon name="play" size={15} />
          </span>
          <div>
            <Text fw={500} size="sm">
              导入子号并邀请设 Owner
            </Text>
            <span className="tsw-meta-line">
              <span style={{ fontFamily: 'var(--tsw-font-mono)' }}>
                目标母号：{mother?.email ?? '—'}
              </span>
              {mother?.remark ? (
                <>
                  <span className="tsw-meta-sep">·</span>
                  <span>{mother.remark}</span>
                </>
              ) : null}
            </span>
          </div>
        </Group>
      }
    >
      <Stack gap="sm">
        {/* 目标空间席位实时概览 */}
        <Paper withBorder radius={10} p="xs" bg="var(--tsw-surface-subtle)">
          <Group justify="space-between" align="center" wrap="wrap" gap={8}>
            <Group gap={8} wrap="wrap">
              {workspaces.length > 1 ? (
                <Select
                  size="xs"
                  w={240}
                  label="选择目标空间"
                  data={workspaces.map((w) => ({
                    value: w.runId,
                    label: `${w.name} (${w.seatUsed ?? '?'}/${w.seatLimit ?? '?'})`,
                  }))}
                  value={selectedRunId}
                  onChange={(v) => setSelectedRunId(v ?? '')}
                />
              ) : (
                <Group gap={6}>
                  <Text size="xs" fw={500}>
                    空间：{activeWs?.name ?? '尚未扫描（启动后将自动发现并验证空间）'}
                  </Text>
                  {activeWs ? (
                    <span
                      className="tsw-subtle-tag"
                      data-tone={activeWs.role === 'owner' ? 'ok' : 'warn'}
                    >
                      母号：{formatWorkspaceRole(activeWs.role).label}
                    </span>
                  ) : null}
                </Group>
              )}
            </Group>

            {activeWs ? (
              <Group gap={6} wrap="wrap">
                <span className="tsw-subtle-tag">
                  成员 {memberCount ?? '—'}/{activeWs.seatLimit ?? '—'}
                </span>
                <span
                  className="tsw-subtle-tag"
                  data-tone={remainingSeats != null && remainingSeats > 0 ? 'ok' : undefined}
                  style={{
                    color:
                      remainingSeats != null && remainingSeats <= 0
                        ? 'var(--tsw-cinnabar-text)'
                        : undefined,
                  }}
                >
                  可用席位 {remainingSeats ?? '—'}
                </span>
                <span
                  className="tsw-subtle-tag"
                  data-tone={pendingSeats > 0 ? 'warn' : undefined}
                >
                  暂缓席位 {pendingSeats}
                </span>
              </Group>
            ) : null}
          </Group>
        </Paper>

        <div className="tsw-modal-hint-bar">
          <strong>自动流程说明：</strong>含 <strong>取件 URL</strong> 的 4 段格式将
          <strong>优先走邮箱验证码登录</strong>（避开密码二验风控，开 2FA 自动补交 TOTP），入群后
          <strong>自动授予「所有者 (Owner)」</strong>；勾选下方开关还可复用同条代理顺带完成 Sub2 JSON 授权入库。
        </div>

        {error ? (
          <Alert color="red" variant="light" py={7}>
            <Text size="xs">{error}</Text>
          </Alert>
        ) : null}

        {exceedsSeats ? (
          <Alert color="orange" variant="light" py={7}>
            <Text size="xs">
              当前已粘贴 <b>{validRows.length}</b> 个有效子号，超过该空间当前剩余可用席位（<b>{remainingSeats}</b> 个）。超出席位的子号会在发邀阶段提示席位不足，建议核对数量或先在空间中移除多余成员/撤回暂缓邀请。
            </Text>
          </Alert>
        ) : null}

        <Group grow align="flex-end" gap="sm">
          <FileInput
            label="上传子号 TXT 文件（可选）"
            placeholder="选择 .txt 文件或直接在下方粘贴"
            accept=".txt,text/plain"
            size="xs"
            clearable
            value={file}
            onChange={(f) => void handleFile(f)}
            leftSection={<Icon name="upload" size={14} />}
          />
          <NumberInput
            label="子号并发接受数"
            size="xs"
            min={1}
            max={10}
            w={150}
            style={{ flexGrow: 0 }}
            value={childConcurrency}
            onChange={(v) => setChildConcurrency(Number(v) || 4)}
          />
        </Group>

        <Switch
          size="xs"
          checked={autoSub2}
          onChange={(e) => setAutoSub2(e.currentTarget.checked)}
          label="成 Owner 后顺带自动完成 Sub2API OAuth 授权入库（复用同一条 Sticky 代理与热会话，免重登、零额外代理）"
        />

        <Textarea
          label="粘贴本次需要邀请的子号列表（每行 1 个）"
          description="支持 账号----密码----2FA----取件URL（推荐，邮箱验证码登录） 或 账号----密码----2FA"
          placeholder={
            'child123456@example.com----DemoPass123!@----JBSWY3DPEHPK3PXP----https://remail.best/pickup?email=child123456%40example.com&token=st_xxx\nchild2@icloud.com----Pass456!----JBSWY3DPEHPK3PXP'
          }
          minRows={5}
          maxRows={8}
          autosize
          styles={{ input: { fontFamily: 'var(--mantine-font-family-monospace)', fontSize: 12 } }}
          value={text}
          onChange={(e) => setText(e.currentTarget.value)}
        />

        {preview.length > 0 ? (
          <Stack gap={6}>
            <Group gap={6} wrap="wrap">
              <span className="tsw-subtle-tag" data-tone="ok">
                有效子号 {validRows.length}
              </span>
              {otpLoginCount > 0 ? (
                <span className="tsw-subtle-tag">邮箱验证码登录 {otpLoginCount}</span>
              ) : null}
              {passwordLoginCount > 0 ? (
                <span className="tsw-subtle-tag" data-tone="warn">
                  密码+2FA登录 {passwordLoginCount}
                </span>
              ) : null}
              {invalidCount > 0 ? (
                <span className="tsw-subtle-tag" style={{ color: 'var(--tsw-cinnabar-text)' }}>
                  无效/重复 {invalidCount}
                </span>
              ) : null}
            </Group>

            <Table.ScrollContainer minWidth={560} mah={170} style={{ overflowY: 'auto' }}>
              <Table verticalSpacing={6} horizontalSpacing={10} fz="xs">
                <Table.Thead>
                  <Table.Tr>
                    <Table.Th w={44}>行</Table.Th>
                    <Table.Th>子号邮箱</Table.Th>
                    <Table.Th w={168}>登录方式 / 取件源</Table.Th>
                    <Table.Th w={72}>2FA</Table.Th>
                    <Table.Th>检查结果</Table.Th>
                  </Table.Tr>
                </Table.Thead>
                <Table.Tbody>
                  {preview.slice(0, 12).map((row) => (
                    <Table.Tr key={row.line}>
                      <Table.Td c="dimmed" ff="monospace">
                        {row.line}
                      </Table.Td>
                      <Table.Td ff="monospace">{row.email}</Table.Td>
                      <Table.Td>
                        {row.hasPickupUrl ? (
                          <span className="tsw-subtle-tag" data-tone="ok">
                            邮箱OTP · {row.pickupHost}
                          </span>
                        ) : (
                          <span className="tsw-subtle-tag" data-tone="warn">
                            密码 + 2FA
                          </span>
                        )}
                      </Table.Td>
                      <Table.Td>
                        <span className="tsw-subtle-tag" data-tone={row.hasTotp ? 'ok' : undefined}>
                          {row.hasTotp ? '有 2FA' : '无'}
                        </span>
                      </Table.Td>
                      <Table.Td>
                        {row.valid ? (
                          <span style={{ color: 'var(--tsw-bamboo-text)' }}>就绪</span>
                        ) : (
                          <span style={{ color: 'var(--tsw-cinnabar-text)' }}>{row.reason}</span>
                        )}
                      </Table.Td>
                    </Table.Tr>
                  ))}
                </Table.Tbody>
              </Table>
            </Table.ScrollContainer>
            {preview.length > 12 ? (
              <Text size="xs" c="dimmed">
                仅预览前 12 行，共解析 {preview.length} 行
              </Text>
            ) : null}
          </Stack>
        ) : null}

        <Group justify="flex-end" mt={4}>
          <Button variant="default" size="xs" disabled={submitting} onClick={onClose}>
            取消
          </Button>
          <Button
            size="xs"
            loading={submitting}
            disabled={validRows.length === 0}
            leftSection={<Icon name="play" size={13} />}
            onClick={() => void submit()}
          >
            导入 {validRows.length} 个子号并立即邀请设 Owner
          </Button>
        </Group>
      </Stack>
    </Modal>
  );
}
