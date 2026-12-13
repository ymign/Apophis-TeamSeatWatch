import {
  Alert,
  Badge,
  Button,
  Checkbox,
  Group,
  Select,
  Stack,
  Table,
  Text,
  TextInput,
  Title,
} from '@mantine/core';
import { useEffect, useState } from 'react';
import { api, downloadFile } from '../api';
import { InkLandscapeMotif } from '../components/ChineseMotif';
import type { EditMaterialTarget } from '../components/EditMaterialModal';
import { Icon } from '../components/Icons';
import type { LogTarget } from '../components/LogDrawer';
import { MotherStepBar } from '../components/StepProgress';
import type { MotherAccountView } from '../types';

const STATUS_BADGE: Record<string, { label: string; color: string }> = {
  pending: { label: '待运行', color: 'gray' },
  running: { label: '执行中', color: 'celadon' },
  discovered: { label: '已发现空间', color: 'jade' },
  completed: { label: '已完成', color: 'bamboo' },
  partial: { label: '部分完成', color: 'amber' },
  failed: { label: '失败', color: 'cinnabar' },
  skipped: { label: '已跳过', color: 'amber' },
};

export function MothersPage({
  revision,
  onOpenImport,
  onOpenLogs,
  onEditMaterial,
  onJumpWorkbench,
}: {
  revision: number;
  onOpenImport: () => void;
  onOpenLogs: (target: LogTarget) => void;
  onEditMaterial: (target: EditMaterialTarget) => void;
  onJumpWorkbench: () => void;
}) {
  const [items, setItems] = useState<MotherAccountView[]>([]);
  const [search, setSearch] = useState('');
  const [status, setStatus] = useState('');
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [loading, setLoading] = useState(false);
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<{ tone: 'green' | 'red'; text: string } | null>(null);

  async function load() {
    setLoading(true);
    try {
      const data = await api.listMothers({
        search: search.trim() || undefined,
        status: status || undefined,
      });
      setItems(data);
    } catch (err) {
      setNotice({ tone: 'red', text: err instanceof Error ? err.message : '读取母号失败' });
    } finally {
      setLoading(false);
    }
  }

  useEffect(() => {
    void load();
  }, [search, status, revision]);

  const allSelected = items.length > 0 && items.every((i) => selected.has(i.id));

  function toggleAll() {
    if (allSelected) {
      setSelected(new Set());
    } else {
      setSelected(new Set(items.map((i) => i.id)));
    }
  }

  async function batchRun(mode: 'full' | 'discover_only') {
    if (!selected.size) return;
    setBusy(true);
    setNotice(null);
    try {
      const res = await api.startPipeline({
        scope: 'selected',
        mode,
        motherIds: [...selected],
      });
      setNotice({
        tone: 'green',
        text: `已将 ${res.queuedCount} 个母号加入${mode === 'full' ? '全自动流水线' : '仅发现空间'}队列`,
      });
      setSelected(new Set());
      onJumpWorkbench();
    } catch (err) {
      setNotice({ tone: 'red', text: err instanceof Error ? err.message : '启动失败' });
    } finally {
      setBusy(false);
    }
  }

  async function batchDelete() {
    if (!selected.size) return;
    setBusy(true);
    setNotice(null);
    try {
      const res = await api.deleteMothers([...selected]);
      setNotice({ tone: 'green', text: `已删除 ${res.deleted} 个母号` });
      setSelected(new Set());
      await load();
    } catch (err) {
      setNotice({ tone: 'red', text: err instanceof Error ? err.message : '删除失败' });
    } finally {
      setBusy(false);
    }
  }

  async function exportSelected() {
    setBusy(true);
    try {
      await downloadFile('/mothers/export', 'mothers.txt', {
        method: 'POST',
        body: JSON.stringify({ ids: [...selected] }),
      });
    } catch (err) {
      setNotice({ tone: 'red', text: err instanceof Error ? err.message : '导出失败' });
    } finally {
      setBusy(false);
    }
  }

  return (
    <Stack gap={18}>
      {/* 卷首画幅 */}
      <div className="tsw-bezel">
        <div className="tsw-hero-banner">
          <InkLandscapeMotif />
          <Group justify="space-between" align="center" wrap="wrap" gap="md" style={{ position: 'relative', zIndex: 1 }}>
            <Stack gap={6}>
              <span className="tsw-eyebrow" style={{ width: 'fit-content' }}>
                <span className="tsw-eyebrow-dot" />
                母号池 · 批量编排
              </span>
              <Title order={2} className="tsw-serif-title" style={{ fontSize: 24 }}>
                母号管理
              </Title>
              <Text size="sm" c="dimmed">
                集中管理 Team 母号池，支持批量导入、修正资料、批量启动或仅发现空间
              </Text>
            </Stack>
            <Group gap={10}>
              <Button
                variant="default"
                size="sm"
                leftSection={<Icon name="download" size={14} />}
                loading={busy}
                onClick={() => void exportSelected()}
              >
                {selected.size ? `导出已选 (${selected.size})` : '导出全部母号'}
              </Button>
              <Button size="sm" leftSection={<Icon name="upload" size={14} />} onClick={onOpenImport}>
                导入母号
              </Button>
            </Group>
          </Group>
        </div>
      </div>

      {notice ? (
        <Alert color={notice.tone} variant="light" withCloseButton onClose={() => setNotice(null)}>
          {notice.text}
        </Alert>
      ) : null}

      <div className="tsw-bezel">
        <div className="tsw-bezel-core">
        <Group p="md" justify="space-between" wrap="wrap" gap="sm" style={{ borderBottom: '1px solid var(--tsw-border)' }}>
          <Group gap="sm">
            <TextInput
              placeholder="搜索母号邮箱"
              size="xs"
              w={240}
              leftSection={<Icon name="search" size={14} />}
              value={search}
              onChange={(e) => setSearch(e.currentTarget.value)}
            />
            <Select
              placeholder="全部状态"
              clearable
              size="xs"
              w={140}
              value={status || null}
              onChange={(v) => setStatus(v ?? '')}
              data={Object.entries(STATUS_BADGE).map(([value, meta]) => ({
                value,
                label: meta.label,
              }))}
            />
          </Group>

          <Group gap={8}>
            {selected.size > 0 ? (
              <>
                <Button size="xs" loading={busy} leftSection={<Icon name="play" size={13} />} onClick={() => void batchRun('full')}>
                  运行已选 ({selected.size})
                </Button>
                <Button
                  variant="default"
                  size="xs"
                  loading={busy}
                  onClick={() => void batchRun('discover_only')}
                >
                  仅发现空间
                </Button>
                <Button
                  variant="light"
                  color="red"
                  size="xs"
                  loading={busy}
                  leftSection={<Icon name="trash" size={13} />}
                  onClick={() => void batchDelete()}
                >
                  删除
                </Button>
              </>
            ) : null}
            <Button variant="subtle" color="gray" size="xs" loading={loading} onClick={() => void load()}>
              刷新
            </Button>
          </Group>
        </Group>

        {items.length > 0 ? (
        <Table.ScrollContainer minWidth={820}>
          <Table highlightOnHover verticalSpacing={10} horizontalSpacing={14}>
            <Table.Thead>
              <Table.Tr>
                <Table.Th w={44}>
                  <Checkbox
                    checked={allSelected}
                    indeterminate={selected.size > 0 && !allSelected}
                    onChange={toggleAll}
                    aria-label="全选母号"
                  />
                </Table.Th>
                <Table.Th>母号邮箱</Table.Th>
                <Table.Th w={110}>凭据 / 会话</Table.Th>
                <Table.Th w={100}>状态</Table.Th>
                <Table.Th>当前步骤条</Table.Th>
                <Table.Th w={140}>空间 / 所有者</Table.Th>
                <Table.Th w={150} ta="right">
                  操作
                </Table.Th>
              </Table.Tr>
            </Table.Thead>
            <Table.Tbody>
              {items.map((m) => {
                const badge = STATUS_BADGE[m.status] ?? { label: m.status, color: 'gray' };
                return (
                  <Table.Tr key={m.id}>
                    <Table.Td>
                      <Checkbox
                        checked={selected.has(m.id)}
                        onChange={() => {
                          setSelected((prev) => {
                            const next = new Set(prev);
                            if (next.has(m.id)) next.delete(m.id);
                            else next.add(m.id);
                            return next;
                          });
                        }}
                        aria-label={`选择 ${m.email}`}
                      />
                    </Table.Td>
                    <Table.Td>
                      <Text size="sm" fw={600} ff="monospace">
                        {m.email}
                      </Text>
                      {m.lastErrorMsg ? (
                        <Text size="xs" c="red" mt={2}>
                          {m.lastErrorMsg}
                        </Text>
                      ) : null}
                    </Table.Td>
                    <Table.Td>
                      <Group gap={4}>
                        <Badge size="xs" color={m.hasTotp ? 'green' : 'gray'} variant="light">
                          {m.hasTotp ? '2FA' : '无2FA'}
                        </Badge>
                        {m.hasValidSession ? (
                          <Badge size="xs" color="indigo" variant="dot">
                            已登录
                          </Badge>
                        ) : null}
                      </Group>
                    </Table.Td>
                    <Table.Td>
                      <Badge size="xs" color={badge.color} variant="light">
                        {badge.label}
                      </Badge>
                    </Table.Td>
                    <Table.Td>
                      <MotherStepBar step={m.currentStep} status={m.status} compact />
                    </Table.Td>
                    <Table.Td>
                      <Text size="xs" ff="monospace">
                        {m.workspaceCount} 空间 · {m.ownerChildrenCount} Owner
                      </Text>
                    </Table.Td>
                    <Table.Td>
                      <Group gap={4} justify="flex-end" wrap="nowrap">
                        <Button
                          variant="subtle"
                          size="compact-xs"
                          onClick={() => onOpenLogs({ title: `母号 ${m.email}`, motherId: m.id })}
                        >
                          日志
                        </Button>
                        <Button
                          variant="subtle"
                          size="compact-xs"
                          onClick={() =>
                            onEditMaterial({
                              kind: 'mother',
                              id: m.id,
                              email: m.email,
                              hasTotp: m.hasTotp,
                            })
                          }
                        >
                          修正
                        </Button>
                      </Group>
                    </Table.Td>
                  </Table.Tr>
                );
              })}
            </Table.Tbody>
          </Table>
        </Table.ScrollContainer>
        ) : (
          <Text ta="center" py="xl" c="dimmed" size="sm">
            {loading ? '正在加载母号列表...' : '暂无母号，请点击右上角「导入母号」'}
          </Text>
        )}
        </div>
      </div>
    </Stack>
  );
}
