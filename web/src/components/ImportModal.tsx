import {
  Alert,
  Button,
  FileInput,
  Group,
  Modal,
  Stack,
  Switch,
  Table,
  Text,
  Textarea,
} from '@mantine/core';
import { useEffect, useMemo, useState } from 'react';
import { api } from '../api';
import { parseAccountPreviewLines } from '../shared/accountParser';
import type { ImportAccountsResult } from '../types';
import { Icon } from './Icons';

export function ImportModal({
  kind,
  opened,
  onClose,
  onImported,
}: {
  kind: 'mother' | 'child';
  opened: boolean;
  onClose: () => void;
  onImported: (result: ImportAccountsResult, openDiscoverStudio?: boolean) => void;
}) {
  const [text, setText] = useState('');
  const [file, setFile] = useState<File | null>(null);
  const [openDiscoverAfter, setOpenDiscoverAfter] = useState(true);
  const [updateExisting, setUpdateExisting] = useState(false);
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState('');

  useEffect(() => {
    setText('');
    setFile(null);
    setUpdateExisting(false);
    setError('');
  }, [kind]);

  useEffect(() => {
    if (opened) {
      setError('');
    }
  }, [opened]);

  const preview = useMemo(() => parseAccountPreviewLines(text), [text]);
  const validCount = preview.filter((r) => r.valid).length;
  const pickupCount = preview.filter((r) => r.valid && r.hasPickupUrl).length;
  const remarkCount = preview.filter((r) => r.valid && Boolean(r.remark)).length;
  const noTotpCount = preview.filter((r) => r.valid && !r.hasTotp).length;
  const invalidCount = preview.filter((r) => !r.valid).length;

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
    if (!text.trim() || validCount === 0) return;
    setSubmitting(true);
    setError('');
    try {
      const result =
        kind === 'mother'
          ? await api.importMothers(text, false, updateExisting)
          : await api.importChildren(text, updateExisting);
      setText('');
      setFile(null);
      onImported(result, kind === 'mother' && openDiscoverAfter);
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : '导入失败');
    } finally {
      setSubmitting(false);
    }
  }

  const label = kind === 'mother' ? '母号' : '子号';

  return (
    <Modal
      opened={opened}
      onClose={() => {
        if (!submitting) onClose();
      }}
      title={kind === 'mother' ? '批量导入母号' : '批量导入子号'}
      size="xl"
      centered
      radius={12}
      zIndex={300}
    >
      <Stack gap="sm">
        {error ? (
          <Alert color="red" variant="light" py={6}>
            <Text size="xs">{error}</Text>
          </Alert>
        ) : null}

        <FileInput
          label="上传 TXT 文件（可选）"
          placeholder="点击选择 .txt 文件，或直接在下方粘贴"
          accept=".txt,text/plain"
          size="xs"
          clearable
          value={file}
          onChange={(f) => void handleFile(f)}
          leftSection={<Icon name="upload" size={14} />}
        />

        <Textarea
          label={`${label}账号列表（每行 1 条，兼容可选第 5 段备注）`}
          description="支持 账号----密码----2FA、账号----密码----2FA----取件URL，或 账号----密码----2FA----取件URL----备注"
          placeholder={
            'account1@outlook.com----Pass123!----JBSWY3DPEHPK3PXP----https://remail.best/pickup?email=account1%40outlook.com&token=st_xxx----美区主力\naccount2@icloud.com----Pass456!----JBSWY3DPEHPK3PXP'
          }
          minRows={5}
          maxRows={9}
          autosize
          styles={{ input: { fontFamily: 'var(--tsw-font-mono)', fontSize: 12 } }}
          value={text}
          onChange={(e) => setText(e.currentTarget.value)}
        />

        <Stack gap={6}>
          <Switch
            size="xs"
            label={`遇到已存在的${label}邮箱时，覆盖更新密码 / 2FA / 取件 URL 与备注`}
            description="关闭时自动跳过重复邮箱；开启时批量换密、换取件链接或刷备注一步完成"
            checked={updateExisting}
            onChange={(e) => setUpdateExisting(e.currentTarget.checked)}
          />
          {kind === 'mother' ? (
            <Switch
              size="xs"
              label="导入后立即打开「批量发现空间工作台」"
              description="新导入或更新的母号会自动带入扫描 Team 空间状态、成员名单、可用席位与暂缓席位"
              checked={openDiscoverAfter}
              onChange={(e) => setOpenDiscoverAfter(e.currentTarget.checked)}
            />
          ) : null}
        </Stack>

        {preview.length > 0 ? (
          <Stack gap={6}>
            <Group gap={6} wrap="wrap">
              <span className="tsw-subtle-tag" data-tone="ok">
                有效 {validCount}
              </span>
              {pickupCount > 0 ? <span className="tsw-subtle-tag">含取件 URL {pickupCount}</span> : null}
              {remarkCount > 0 ? <span className="tsw-subtle-tag">含备注 {remarkCount}</span> : null}
              {noTotpCount > 0 ? <span className="tsw-subtle-tag">无 2FA {noTotpCount}</span> : null}
              {invalidCount > 0 ? (
                <span className="tsw-subtle-tag" style={{ color: 'var(--tsw-cinnabar-text)' }}>
                  无效/重复 {invalidCount}
                </span>
              ) : null}
            </Group>
            <Table.ScrollContainer minWidth={600} mah={180} style={{ overflowY: 'auto' }}>
              <Table verticalSpacing={6} horizontalSpacing={10} fz="xs">
                <Table.Thead>
                  <Table.Tr>
                    <Table.Th w={44}>行</Table.Th>
                    <Table.Th>邮箱</Table.Th>
                    <Table.Th w={68}>2FA</Table.Th>
                    <Table.Th w={132}>取件 URL</Table.Th>
                    <Table.Th w={104}>备注</Table.Th>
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
                        <span className="tsw-subtle-tag" data-tone={row.hasTotp ? 'ok' : undefined}>
                          {row.hasTotp ? '有' : '无'}
                        </span>
                      </Table.Td>
                      <Table.Td>
                        {row.hasPickupUrl ? (
                          <span className="tsw-subtle-tag">{row.pickupHost}</span>
                        ) : (
                          <Text size="xs" c="dimmed">
                            —
                          </Text>
                        )}
                      </Table.Td>
                      <Table.Td>
                        {row.remark ? (
                          <span className="tsw-subtle-tag">{row.remark}</span>
                        ) : (
                          <Text size="xs" c="dimmed">
                            —
                          </Text>
                        )}
                      </Table.Td>
                      <Table.Td>
                        {row.valid ? (
                          <span style={{ color: 'var(--tsw-bamboo-text)' }}>格式正常</span>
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

        <Group justify="flex-end" mt="xs">
          <Button size="xs" variant="default" disabled={submitting} onClick={onClose}>
            取消
          </Button>
          <Button size="xs" loading={submitting} disabled={validCount === 0} onClick={() => void submit()}>
            {kind === 'mother' && openDiscoverAfter
              ? `导入 ${validCount} 个母号并发现空间`
              : `确认导入 (${validCount})`}
          </Button>
        </Group>
      </Stack>
    </Modal>
  );
}
