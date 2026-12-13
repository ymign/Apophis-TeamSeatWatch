import {
  Alert,
  Badge,
  Button,
  Checkbox,
  Group,
  Menu,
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
import { ChildStepBar } from '../components/StepProgress';
import type { ChildAccountView } from '../types';

const POOL_BADGE: Record<string, { label: string; color: string }> = {
  idle: { label: '空闲可用', color: 'jade' },
  assigned: { label: '已分配执行中', color: 'celadon' },
  owner: { label: '已成所有者', color: 'bamboo' },
  invalid: { label: '资料异常', color: 'cinnabar' },
};

export function ChildrenPage({
  revision,
  onOpenImport,
  onOpenLogs,
  onEditMaterial,
}: {
  revision: number;
  onOpenImport: () => void;
  onOpenLogs: (target: LogTarget) => void;
  onEditMaterial: (target: EditMaterialTarget) => void;
}) {
  const [items, setItems] = useState<ChildAccountView[]>([]);
  const [search, setSearch] = useState('');
  const [poolStatus, setPoolStatus] = useState('');
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [loading, setLoading] = useState(false);
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<{ tone: 'green' | 'red'; text: string } | null>(null);

  async function load() {
    setLoading(true);
    try {
      const data = await api.listChildren({
        search: search.trim() || undefined,
        status: poolStatus || undefined,
      });
      setItems(data);
    } catch (err) {
      setNotice({ tone: 'red', text: err instanceof Error ? err.message : '读取子号失败' });
    } finally {
      setLoading(false);
    }
  }

  useEffect(() => {
    void load();
  }, [search, poolStatus, revision]);

  const allSelected = items.length > 0 && items.every((i) => selected.has(i.id));

  async function batchDelete() {
    if (!selected.size) return;
    setBusy(true);
    setNotice(null);
    try {
      const res = await api.deleteChildren([...selected]);
      setNotice({ tone: 'green', text: `已删除 ${res.deleted} 个子号` });
      setSelected(new Set());
      await load();
    } catch (err) {
      setNotice({ tone: 'red', text: err instanceof Error ? err.message : '删除失败' });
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
                子号池 · 自动锁定与补位
              </span>
              <Title order={2} className="tsw-serif-title" style={{ fontSize: 24 }}>
                子号管理
              </Title>
              <Text size="sm" c="dimmed">
                全局子号池，流水线自动从未分配空闲子号中按序锁定（默认每空间 4 个）并实时追踪 4 步进度
              </Text>
            </Stack>
            <Group gap={10}>
              <Menu shadow="md" width={220}>
                <Menu.Target>
                  <Button variant="default" size="sm" leftSection={<Icon name="download" size={14} />}>
                    导出子号
                  </Button>
                </Menu.Target>
                <Menu.Dropdown>
                  <Menu.Item
                    onClick={() =>
                      void downloadFile('/exports/owner-children.txt', 'owner-children.txt')
                    }
                  >
                    仅导出已成所有者子号 (TXT)
                  </Menu.Item>
                  <Menu.Item
                    onClick={() => void downloadFile('/exports/all-children.txt', 'all-children.txt')}
                  >
                    导出全部子号资料 (TXT)
                  </Menu.Item>
                  <Menu.Item
                    onClick={() =>
                      void downloadFile('/exports/failed-accounts.txt', 'failed-accounts.txt')
                    }
                  >
                    导出异常失败清单 (TXT)
                  </Menu.Item>
                </Menu.Dropdown>
              </Menu>
              <Button size="sm" leftSection={<Icon name="upload" size={14} />} onClick={onOpenImport}>
                导入子号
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
              placeholder="搜索子号邮箱"
              size="xs"
              w={240}
              leftSection={<Icon name="search" size={14} />}
              value={search}
              onChange={(e) => setSearch(e.currentTarget.value)}
            />
            <Select
              placeholder="全部池状态"
              clearable
              size="xs"
              w={150}
              value={poolStatus || null}
              onChange={(v) => setPoolStatus(v ?? '')}
              data={Object.entries(POOL_BADGE).map(([value, meta]) => ({
                value,
                label: meta.label,
              }))}
            />
          </Group>

          <Group gap={8}>
            {selected.size > 0 ? (
              <Button
                variant="light"
                color="red"
                size="xs"
                loading={busy}
                leftSection={<Icon name="trash" size={13} />}
                onClick={() => void batchDelete()}
              >
                删除已选 ({selected.size})
              </Button>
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
                    onChange={() =>
                      setSelected(allSelected ? new Set() : new Set(items.map((i) => i.id)))
                    }
                    aria-label="全选子号"
                  />
                </Table.Th>
                <Table.Th>子号邮箱</Table.Th>
                <Table.Th w={110}>池状态</Table.Th>
                <Table.Th>归属母号 / 空间</Table.Th>
                <Table.Th>当前 4 步状态条</Table.Th>
                <Table.Th w={130} ta="right">
                  操作
                </Table.Th>
              </Table.Tr>
            </Table.Thead>
            <Table.Tbody>
              {items.map((c) => {
                const badge = POOL_BADGE[c.poolStatus] ?? { label: c.poolStatus, color: 'gray' };
                return (
                  <Table.Tr key={c.id}>
                    <Table.Td>
                      <Checkbox
                        checked={selected.has(c.id)}
                        onChange={() => {
                          setSelected((prev) => {
                            const next = new Set(prev);
                            if (next.has(c.id)) next.delete(c.id);
                            else next.add(c.id);
                            return next;
                          });
                        }}
                        aria-label={`选择 ${c.email}`}
                      />
                    </Table.Td>
                    <Table.Td>
                      <Group gap={6} wrap="nowrap">
                        <Text size="sm" fw={600} ff="monospace">
                          {c.email}
                        </Text>
                        <Badge size="xs" color={c.hasTotp ? 'green' : 'gray'} variant="light">
                          {c.hasTotp ? '2FA' : '无2FA'}
                        </Badge>
                      </Group>
                      {c.errorMsg ? (
                        <Text size="xs" c="red" mt={2}>
                          {c.errorMsg}
                        </Text>
                      ) : null}
                    </Table.Td>
                    <Table.Td>
                      <Badge size="xs" color={badge.color} variant="light">
                        {badge.label}
                      </Badge>
                    </Table.Td>
                    <Table.Td>
                      {c.motherEmail ? (
                        <div>
                          <Text size="xs" ff="monospace">
                            {c.motherEmail}
                          </Text>
                          <Text size="xs" c="dimmed">
                            {c.workspaceName ?? '未命名空间'}
                          </Text>
                        </div>
                      ) : (
                        <Text size="xs" c="dimmed">
                          未分配
                        </Text>
                      )}
                    </Table.Td>
                    <Table.Td>
                      {c.childStep ? (
                        <ChildStepBar
                          step={c.childStep}
                          status={c.childRunStatus ?? 'pending'}
                        />
                      ) : (
                        <Text size="xs" c="dimmed">
                          等待自动分配
                        </Text>
                      )}
                    </Table.Td>
                    <Table.Td>
                      <Group gap={4} justify="flex-end" wrap="nowrap">
                        <Button
                          variant="subtle"
                          size="compact-xs"
                          onClick={() => onOpenLogs({ title: `子号 ${c.email}`, childId: c.id })}
                        >
                          日志
                        </Button>
                        <Button
                          variant="subtle"
                          size="compact-xs"
                          onClick={() =>
                            onEditMaterial({
                              kind: 'child',
                              id: c.id,
                              email: c.email,
                              hasTotp: c.hasTotp,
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
            {loading ? '正在加载子号池...' : '子号池为空，请点击右上角「导入子号」'}
          </Text>
        )}
        </div>
      </div>
    </Stack>
  );
}
