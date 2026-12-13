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
import type { ImportAccountsResult } from '../types';
import { Icon } from './Icons';

interface PreviewRow {
  line: number;
  email: string;
  hasTotp: boolean;
  valid: boolean;
  reason?: string;
}

/** 客户端实时预览解析，与服务端规则保持一致（兼容 ---- / --- / | / Tab，2FA 可选）。 */
function previewLines(text: string): PreviewRow[] {
  const rows: PreviewRow[] = [];
  const seen = new Set<string>();
  text.split('\n').forEach((raw, idx) => {
    const trimmed = raw.trim();
    if (!trimmed || trimmed.startsWith('#')) return;
    const parts = trimmed.includes('----')
      ? trimmed.split('----').map((s) => s.trim())
      : trimmed.includes('---')
        ? trimmed.split('---').map((s) => s.trim())
        : trimmed.includes('\t')
          ? trimmed.split('\t').map((s) => s.trim())
          : trimmed.includes('|')
            ? trimmed.split('|').map((s) => s.trim())
            : [trimmed];

    const email = (parts[0] ?? '').toLowerCase();
    const password = parts[1] ?? '';
    const totp = (parts[2] ?? '').replace(/[\s=-]/g, '').toUpperCase();

    if (parts.length < 2 || parts.length > 4 || !/^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(email) || !password) {
      rows.push({
        line: idx + 1,
        email: email || '—',
        hasTotp: false,
        valid: false,
        reason: '格式无效（需 邮箱----密码 或 邮箱----密码----2FA）',
      });
      return;
    }
    if (totp && (totp.length < 8 || !/^[A-Z2-7]+$/.test(totp))) {
      rows.push({
        line: idx + 1,
        email,
        hasTotp: false,
        valid: false,
        reason: '2FA 密钥不是合法 Base32 格式',
      });
      return;
    }
    if (seen.has(email)) {
      rows.push({
        line: idx + 1,
        email,
        hasTotp: Boolean(totp),
        valid: false,
        reason: '文本内重复',
      });
      return;
    }
    seen.add(email);
    rows.push({
      line: idx + 1,
      email,
      hasTotp: Boolean(totp),
      valid: true,
    });
  });
  return rows;
}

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
  const [openDiscoverAfter, setOpenDiscoverAfter] = useState(false);
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState('');

  // 切换母号/子号导入目标时清空未提交文本，防止把母号误导入子号池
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

  const preview = useMemo(() => previewLines(text), [text]);
  const validCount = preview.filter((r) => r.valid).length;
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
      size="lg"
      centered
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
          label="账号列表"
          description="每行一个账号；自动兼容 ---- / --- / | / Tab 分隔符，支持带 2FA 或无 2FA 账号"
          placeholder={
            kind === 'mother'
              ? 'mother1@example.com----password123----JBSWY3DPEHPK3PXP\nmother2@example.com----password456'
              : 'child1@example.com----password123----JBSWY3DPEHPK3PXP\nchild2@example.com----password456'
          }
          minRows={5}
          maxRows={8}
          autosize
          styles={{ input: { fontFamily: 'var(--mantine-font-family-monospace)', fontSize: 13 } }}
          value={text}
          onChange={(e) => setText(e.currentTarget.value)}
        />

        {kind === 'mother' ? (
          <Switch
            label="导入完成后立即打开「批量发现空间工作台」"
            description="开启后，新导入的母号会自动带入发现空间 Studio 弹窗，确认参数即可扫描 Team 空间与剩余席位"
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
              {noTotpCount > 0 ? (
                <Badge color="jade" variant="light">
                  无 2FA {noTotpCount}
                </Badge>
              ) : null}
              {invalidCount > 0 ? (
                <Badge color="red" variant="light">
                  无效/重复 {invalidCount}
                </Badge>
              ) : null}
            </Group>
            <Table.ScrollContainer minWidth={420} mah={160} style={{ overflowY: 'auto' }}>
              <Table withTableBorder striped fz="xs">
                <Table.Thead>
                  <Table.Tr>
                    <Table.Th w={54}>行</Table.Th>
                    <Table.Th>邮箱</Table.Th>
                    <Table.Th w={90}>2FA</Table.Th>
                    <Table.Th>检查结果</Table.Th>
                  </Table.Tr>
                </Table.Thead>
                <Table.Tbody>
                  {preview.slice(0, 8).map((row) => (
                    <Table.Tr key={row.line}>
                      <Table.Td>{row.line}</Table.Td>
                      <Table.Td ff="monospace">{row.email}</Table.Td>
                      <Table.Td>
                        <Badge size="xs" color={row.hasTotp ? 'green' : 'gray'} variant="light">
                          {row.hasTotp ? '有 2FA' : '无 2FA'}
                        </Badge>
                      </Table.Td>
                      <Table.Td>
                        {row.valid ? (
                          <Text size="xs" c="green">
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
            {preview.length > 8 ? (
              <Text size="xs" c="dimmed">
                仅预览前 8 行，共解析 {preview.length} 行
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
              ? `导入 ${validCount} 个母号并打开工作台`
              : `确认导入 (${validCount})`}
          </Button>
        </Group>
      </Stack>
    </Modal>
  );
}
