import {
  Alert,
  Badge,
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
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState('');

  useEffect(() => {
    setText('');
    setFile(null);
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
          ? await api.importMothers(text, false)
          : await api.importChildren(text);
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

  return (
    <Modal
      opened={opened}
      onClose={() => {
        if (!submitting) onClose();
      }}
      title={kind === 'mother' ? '批量导入母号' : '批量导入子号'}
      size="xl"
      centered
      zIndex={300}
    >
      <Stack gap="md">
        {error ? (
          <Alert color="red" variant="light">
            {error}
          </Alert>
        ) : null}

        <FileInput
          label="上传 TXT 文件（可选）"
          placeholder="点击选择 .txt 文件，或直接在下方粘贴"
          accept=".txt,text/plain"
          clearable
          value={file}
          onChange={(f) => void handleFile(f)}
          leftSection={<Icon name="upload" size={15} />}
        />

        <Textarea
          label="母号账号列表"
          description="支持 账号----密码----2FA 或 账号----密码----2FA----取件URL（2FA 可省略；配置取件 URL 后若母号触发二验邮箱会自动收码）"
          placeholder={
            'mother1@outlook.com----Pass123!----JBSWY3DPEHPK3PXP----https://remail.best/pickup?email=mother1%40outlook.com&token=st_xxx\nmother2@icloud.com----Pass456!----JBSWY3DPEHPK3PXP'
          }
          minRows={5}
          maxRows={9}
          autosize
          styles={{ input: { fontFamily: 'var(--mantine-font-family-monospace)', fontSize: 12.5 } }}
          value={text}
          onChange={(e) => setText(e.currentTarget.value)}
        />

        {kind === 'mother' ? (
          <Switch
            label="导入后立即打开「批量发现空间工作台」"
            description="新导入的母号会自动带入扫描 Team 空间状态、成员名单、可用席位与暂缓席位"
            checked={openDiscoverAfter}
            onChange={(e) => setOpenDiscoverAfter(e.currentTarget.checked)}
          />
        ) : null}

        {preview.length > 0 ? (
          <Stack gap={8}>
            <Group gap="xs">
              <Badge color="green" variant="light">
                可导入 {validCount}
              </Badge>
              {pickupCount > 0 ? (
                <Badge color="blue" variant="light">
                  含取件 URL {pickupCount}
                </Badge>
              ) : null}
              {noTotpCount > 0 ? (
                <Badge color="gray" variant="light">
                  无 2FA {noTotpCount}
                </Badge>
              ) : null}
              {invalidCount > 0 ? (
                <Badge color="red" variant="light">
                  无效/重复 {invalidCount}
                </Badge>
              ) : null}
            </Group>
            <Table.ScrollContainer minWidth={560} mah={180} style={{ overflowY: 'auto' }}>
              <Table withTableBorder striped fz="xs">
                <Table.Thead>
                  <Table.Tr>
                    <Table.Th w={48}>行</Table.Th>
                    <Table.Th>邮箱</Table.Th>
                    <Table.Th w={76}>2FA</Table.Th>
                    <Table.Th w={140}>取件 URL</Table.Th>
                    <Table.Th>检查结果</Table.Th>
                  </Table.Tr>
                </Table.Thead>
                <Table.Tbody>
                  {preview.slice(0, 10).map((row) => (
                    <Table.Tr key={row.line}>
                      <Table.Td>{row.line}</Table.Td>
                      <Table.Td ff="monospace">{row.email}</Table.Td>
                      <Table.Td>
                        <Badge size="xs" color={row.hasTotp ? 'teal' : 'gray'} variant="light">
                          {row.hasTotp ? '有 2FA' : '无 2FA'}
                        </Badge>
                      </Table.Td>
                      <Table.Td>
                        {row.hasPickupUrl ? (
                          <Badge size="xs" color="blue" variant="light">
                            {row.pickupHost}
                          </Badge>
                        ) : (
                          <Text size="xs" c="dimmed">
                            未配置
                          </Text>
                        )}
                      </Table.Td>
                      <Table.Td>
                        {row.valid ? (
                          <Text size="xs" c="teal">
                            格式正常
                          </Text>
                        ) : (
                          <Text size="xs" c="red">
                            {row.reason}
                          </Text>
                        )}
                      </Table.Td>
                    </Table.Tr>
                  ))}
                </Table.Tbody>
              </Table>
            </Table.ScrollContainer>
            {preview.length > 10 ? (
              <Text size="xs" c="dimmed">
                仅预览前 10 行，共解析 {preview.length} 行
              </Text>
            ) : null}
          </Stack>
        ) : null}

        <Group justify="flex-end" mt="xs">
          <Button variant="default" disabled={submitting} onClick={onClose}>
            取消
          </Button>
          <Button loading={submitting} disabled={validCount === 0} onClick={() => void submit()}>
            {kind === 'mother' && openDiscoverAfter
              ? `导入 ${validCount} 个母号并发现空间`
              : `确认导入 (${validCount})`}
          </Button>
        </Group>
      </Stack>
    </Modal>
  );
}
