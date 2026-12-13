import {
  Alert,
  Badge,
  Button,
  Divider,
  Group,
  NumberInput,
  PasswordInput,
  Select,
  SimpleGrid,
  Stack,
  Switch,
  Table,
  Text,
  Textarea,
  TextInput,
  Title,
} from '@mantine/core';
import { useEffect, useState } from 'react';
import { api } from '../api';
import { InkLandscapeMotif } from '../components/ChineseMotif';
import { Icon } from '../components/Icons';
import type {
  ActiveProxyLeaseView,
  AppSettings,
  ProxyConfigView,
  ProxyMode,
  ProxyTestResult,
} from '../types';

const MODE_OPTIONS: { value: ProxyMode; label: string }[] = [
  { value: 'cliproxy', label: 'CLIProxy（按需生成 Sticky 住宅代理）' },
  { value: 'b2proxy', label: 'B2Proxy（按需生成 Sticky 住宅代理）' },
  { value: 'proxy1024', label: '1024Proxy（按需生成 Sticky 住宅代理）' },
  { value: 'custom_template', label: '自定义动态 Sticky 模板（支持 {session}）' },
  { value: 'static_list', label: '静态代理列表（并发不复用同一条）' },
  { value: 'direct', label: '本机直连（不走代理）' },
];

const SUPPLIER_PRESETS: Record<string, { host: string; port: number; label: string }> = {
  cliproxy: { host: 'us.cliproxy.io', port: 443, label: 'CLIProxy' },
  b2proxy: { host: 'us.rrp.bestgo.work', port: 10000, label: 'B2Proxy' },
  proxy1024: { host: 'us.1024proxy.io', port: 3000, label: '1024Proxy' },
};

const COUNTRY_OPTIONS = [
  { value: 'US', label: '美国 · US' },
  { value: 'GB', label: '英国 · GB' },
  { value: 'CA', label: '加拿大 · CA' },
  { value: 'JP', label: '日本 · JP' },
  { value: 'SG', label: '新加坡 · SG' },
  { value: 'DE', label: '德国 · DE' },
  { value: 'NL', label: '荷兰 · NL' },
  { value: 'AU', label: '澳大利亚 · AU' },
  { value: 'FR', label: '法国 · FR' },
  { value: 'TW', label: '中国台湾 · TW' },
];

function elapsedSec(iso: string): string {
  const ms = Date.now() - Date.parse(iso);
  if (Number.isNaN(ms) || ms < 0) return '0s';
  const s = Math.floor(ms / 1000);
  if (s < 60) return `${s}s`;
  return `${Math.floor(s / 60)}m ${s % 60}s`;
}

export function ProxySettingsPage({
  proxyRevision,
  onChanged,
}: {
  proxyRevision: number;
  onChanged: () => void;
}) {
  const [savedProxy, setSavedProxy] = useState<ProxyConfigView | null>(null);
  const [activeLeases, setActiveLeases] = useState<ActiveProxyLeaseView[]>([]);
  const [settings, setSettings] = useState<AppSettings | null>(null);

  // 代理表单草稿
  const [mode, setMode] = useState<ProxyMode>('direct');
  const [label, setLabel] = useState('');
  const [host, setHost] = useState('');
  const [port, setPort] = useState<number>(443);
  const [protocol, setProtocol] = useState<'socks5h' | 'http' | 'https'>('socks5h');
  const [country, setCountry] = useState('US');
  const [stateRegion, setStateRegion] = useState('');
  const [city, setCity] = useState('');
  const [sessionMinutes, setSessionMinutes] = useState<number>(60);
  const [username, setUsername] = useState('');
  const [password, setPassword] = useState('');
  const [templateUrl, setTemplateUrl] = useState('');
  const [staticProxiesText, setStaticProxiesText] = useState('');

  // 系统设置草稿
  const [defaultSeats, setDefaultSeats] = useState(4);
  const [motherConc, setMotherConc] = useState(3);
  const [childConc, setChildConc] = useState(4);
  const [proxyRetries, setProxyRetries] = useState(3);
  const [remoteAuth, setRemoteAuth] = useState(false);
  const [remotePassword, setRemotePassword] = useState('');

  const [busy, setBusy] = useState<'save-proxy' | 'test-proxy' | 'save-settings' | null>(null);
  const [testResult, setTestResult] = useState<ProxyTestResult | null>(null);
  const [notice, setNotice] = useState<{ tone: 'green' | 'red'; text: string } | null>(null);

  async function loadAll() {
    try {
      const [cfg, cfgSettings, leases] = await Promise.all([
        api.getProxyConfig(),
        api.getSettings(),
        api.activeProxies(),
      ]);
      setSavedProxy(cfg);
      setMode(cfg.mode);
      setLabel(cfg.label);
      setHost(cfg.host);
      setPort(cfg.port || 443);
      setProtocol(cfg.protocol || 'socks5h');
      setCountry(cfg.country || 'US');
      setStateRegion(cfg.state || '');
      setCity(cfg.city || '');
      setSessionMinutes(cfg.sessionMinutes || 60);
      setUsername(cfg.username || '');
      setPassword('');
      setTemplateUrl('');

      setSettings(cfgSettings);
      setDefaultSeats(cfgSettings.defaultSeatsPerWorkspace);
      setMotherConc(cfgSettings.motherConcurrency);
      setChildConc(cfgSettings.childConcurrency);
      setProxyRetries(cfgSettings.proxyMaxRetries);
      setRemoteAuth(cfgSettings.remoteAuthEnabled);
      setRemotePassword('');

      setActiveLeases(leases);
    } catch (err) {
      setNotice({ tone: 'red', text: err instanceof Error ? err.message : '加载配置失败' });
    }
  }

  useEffect(() => {
    void loadAll();
  }, []);

  useEffect(() => {
    void api.activeProxies().then(setActiveLeases).catch(() => undefined);
  }, [proxyRevision]);

  function switchMode(next: ProxyMode) {
    setMode(next);
    setTestResult(null);
    const preset = SUPPLIER_PRESETS[next];
    if (preset) {
      setHost(preset.host);
      setPort(preset.port);
      setLabel(preset.label);
    } else if (next === 'direct') {
      setLabel('本机直连');
    } else if (next === 'custom_template') {
      setLabel('自定义动态住宅代理');
    } else if (next === 'static_list') {
      setLabel('静态代理列表');
    }
  }

  async function saveProxy() {
    setBusy('save-proxy');
    setNotice(null);
    setTestResult(null);
    try {
      const saved = await api.saveProxyConfig({
        mode,
        label,
        host,
        port,
        protocol,
        country,
        state: stateRegion,
        city,
        sessionMinutes,
        username: username || undefined,
        password: password || undefined,
        templateUrl: templateUrl || undefined,
        staticProxiesText: staticProxiesText || undefined,
      });
      setSavedProxy(saved);
      setPassword('');
      setTemplateUrl('');
      setNotice({
        tone: 'green',
        text: '代理来源已保存。后续执行母号与子号链路时将按需实时生成独立 Sticky IP，无需维护静态节点池。',
      });
      onChanged();
    } catch (err) {
      setNotice({ tone: 'red', text: err instanceof Error ? err.message : '保存代理配置失败' });
    } finally {
      setBusy(null);
    }
  }

  async function runProxyTest() {
    setBusy('test-proxy');
    setNotice(null);
    setTestResult(null);
    try {
      const res = await api.testProxy();
      setTestResult(res);
    } catch (err) {
      setNotice({ tone: 'red', text: err instanceof Error ? err.message : '测通失败' });
    } finally {
      setBusy(null);
    }
  }

  async function saveSettings() {
    setBusy('save-settings');
    setNotice(null);
    try {
      const saved = await api.updateSettings({
        defaultSeatsPerWorkspace: defaultSeats,
        motherConcurrency: motherConc,
        childConcurrency: childConc,
        proxyMaxRetries: proxyRetries,
        remoteAuthEnabled: remoteAuth,
        remotePassword: remotePassword || undefined,
      });
      setSettings(saved);
      setRemotePassword('');
      setNotice({ tone: 'green', text: '并发与运行参数已保存并实时生效' });
      onChanged();
    } catch (err) {
      setNotice({ tone: 'red', text: err instanceof Error ? err.message : '保存运行参数失败' });
    } finally {
      setBusy(null);
    }
  }

  const isSupplier = mode === 'cliproxy' || mode === 'b2proxy' || mode === 'proxy1024';

  return (
    <Stack gap={18}>
      {/* 卷首画幅 */}
      <div className="tsw-bezel">
        <div className="tsw-hero-banner">
          <InkLandscapeMotif />
          <Stack gap={6} style={{ position: 'relative', zIndex: 1 }}>
            <span className="tsw-eyebrow" style={{ width: 'fit-content' }}>
              <span className="tsw-eyebrow-dot" />
              按需 Sticky 护航 · 并发与安全
            </span>
            <Title order={2} className="tsw-serif-title" style={{ fontSize: 24 }}>
              代理与系统设置
            </Title>
            <Text size="sm" c="dimmed">
              一账号一条按需 Sticky 代理走完全链路：用时实时生成、1 秒轻量测通排重、跑完自动释放
            </Text>
          </Stack>
        </div>
      </div>

      {notice ? (
        <Alert color={notice.tone} variant="light" withCloseButton onClose={() => setNotice(null)}>
          {notice.text}
        </Alert>
      ) : null}

      <SimpleGrid cols={{ base: 1, lg: 2 }} spacing="lg">
        {/* 卡片 A：按需代理来源配置 */}
        <div className="tsw-bezel">
          <div className="tsw-bezel-core" style={{ padding: 22, height: '100%' }}>
            <Stack gap="md">
              <Group justify="space-between">
                <Group gap={8}>
                  <Icon name="proxy" size={18} style={{ color: 'var(--tsw-jade)' }} />
                  <Text fw={600}>按需代理来源配置</Text>
                </Group>
                <Badge color={mode === 'direct' ? 'gray' : 'jade'} variant="light">
                  {savedProxy?.mode === 'direct' ? '当前直连' : `当前：${savedProxy?.label ?? mode}`}
                </Badge>
              </Group>

            <Select
              label="代理模式"
              allowDeselect={false}
              data={MODE_OPTIONS}
              value={mode}
              onChange={(v) => {
                if (v) switchMode(v as ProxyMode);
              }}
            />

            {isSupplier ? (
              <>
                <SimpleGrid cols={2} spacing="sm">
                  <TextInput
                    label="代理用户名"
                    placeholder="供应商账号"
                    value={username}
                    onChange={(e) => setUsername(e.currentTarget.value)}
                  />
                  <PasswordInput
                    label="代理密码"
                    placeholder={savedProxy?.passwordSet ? '已加密保存（留空则保持不变）' : '输入密码'}
                    value={password}
                    onChange={(e) => setPassword(e.currentTarget.value)}
                  />
                </SimpleGrid>

                <SimpleGrid cols={3} spacing="sm">
                  <TextInput
                    label="网关地址"
                    value={host}
                    onChange={(e) => setHost(e.currentTarget.value)}
                  />
                  <NumberInput
                    label="端口"
                    min={1}
                    max={65535}
                    allowDecimal={false}
                    value={port}
                    onChange={(v) => setPort(Number(v) || 0)}
                  />
                  <Select
                    label="协议"
                    allowDeselect={false}
                    data={[
                      { value: 'socks5h', label: 'SOCKS5H' },
                      { value: 'http', label: 'HTTP' },
                      { value: 'https', label: 'HTTPS' },
                    ]}
                    value={protocol}
                    onChange={(v) => setProtocol((v as 'socks5h' | 'http' | 'https') || 'socks5h')}
                  />
                </SimpleGrid>

                <SimpleGrid cols={3} spacing="sm">
                  <Select
                    label="出口国家"
                    searchable
                    allowDeselect={false}
                    data={COUNTRY_OPTIONS}
                    value={country}
                    onChange={(v) => setCountry(v ?? 'US')}
                  />
                  <TextInput
                    label="州 / 省（可选）"
                    placeholder="不限"
                    value={stateRegion}
                    onChange={(e) => setStateRegion(e.currentTarget.value)}
                  />
                  <NumberInput
                    label="粘性时长（分钟）"
                    min={3}
                    max={180}
                    allowDecimal={false}
                    value={sessionMinutes}
                    onChange={(v) => setSessionMinutes(Number(v) || 60)}
                  />
                </SimpleGrid>
              </>
            ) : null}

            {mode === 'custom_template' ? (
              <>
                <TextInput
                  label="动态 Sticky 模板 URL"
                  description="使用 {session} 占位随机粘性会话 ID，使用 {minutes} 占位时长（分钟）"
                  placeholder={
                    savedProxy?.templateSet
                      ? `已保存：${savedProxy.templateMasked}（留空保持不变）`
                      : 'socks5h://user-region-US-sid-{session}-t-{minutes}:pass@proxy.example.com:8000'
                  }
                  styles={{ input: { fontFamily: 'var(--mantine-font-family-monospace)', fontSize: 12 } }}
                  value={templateUrl}
                  onChange={(e) => setTemplateUrl(e.currentTarget.value)}
                />
                <NumberInput
                  label="粘性时长（分钟）"
                  min={1}
                  max={720}
                  allowDecimal={false}
                  value={sessionMinutes}
                  onChange={(v) => setSessionMinutes(Number(v) || 60)}
                />
              </>
            ) : null}

            {mode === 'static_list' ? (
              <Textarea
                label={`静态代理列表（当前已保存 ${savedProxy?.staticCount ?? 0} 条）`}
                description="每行一条完整代理 URL（http:// 或 socks5h://），覆盖保存；并发时每个账号独占一条不撞 IP"
                placeholder={'socks5h://user:pass@1.2.3.4:1080\nhttp://user:pass@5.6.7.8:8080'}
                minRows={5}
                styles={{ input: { fontFamily: 'var(--mantine-font-family-monospace)', fontSize: 12 } }}
                value={staticProxiesText}
                onChange={(e) => setStaticProxiesText(e.currentTarget.value)}
              />
            ) : null}

            {testResult ? (
              <Alert color={testResult.ok ? 'green' : 'red'} variant="light">
                <Group justify="space-between" wrap="wrap">
                  <Text size="sm" fw={600}>
                    {testResult.message}
                  </Text>
                  <Text size="xs" ff="monospace">
                    {testResult.latencyMs}ms
                  </Text>
                </Group>
                {testResult.ok ? (
                  <Text size="xs" ff="monospace" mt={4}>
                    会话：{testResult.sessionTag} · 指纹：{testResult.exitFingerprint} · 出口：{testResult.publicIpMasked}
                  </Text>
                ) : null}
              </Alert>
            ) : null}

            <Group justify="flex-end" mt="xs">
              <Button
                variant="default"
                loading={busy === 'test-proxy'}
                disabled={busy !== null}
                onClick={() => void runProxyTest()}
              >
                测试已保存配置（1 秒测通）
              </Button>
              <Button
                loading={busy === 'save-proxy'}
                disabled={busy !== null}
                onClick={() => void saveProxy()}
              >
                保存代理配置
              </Button>
            </Group>
            </Stack>
          </div>
        </div>

        {/* 卡片 B：并发与运行参数 */}
        <div className="tsw-bezel">
          <div className="tsw-bezel-core" style={{ padding: 22, height: '100%' }}>
            <Stack gap="md" h="100%">
              <Group gap={8}>
                <Icon name="shield" size={18} style={{ color: 'var(--tsw-jade)' }} />
                <Text fw={600}>流水线并发与安全参数</Text>
              </Group>

            <SimpleGrid cols={2} spacing="sm">
              <NumberInput
                label="每空间目标子号数"
                description="发现 Owner 空间后默认邀请子号数"
                min={1}
                max={20}
                allowDecimal={false}
                value={defaultSeats}
                onChange={(v) => setDefaultSeats(Number(v) || 4)}
              />
              <NumberInput
                label="母号并发数"
                description="同时并发推进的母号流水线数量"
                min={1}
                max={20}
                allowDecimal={false}
                value={motherConc}
                onChange={(v) => setMotherConc(Number(v) || 3)}
              />
              <NumberInput
                label="单空间子号并发数"
                description="同空间内并发入群的子号数量"
                min={1}
                max={10}
                allowDecimal={false}
                value={childConc}
                onChange={(v) => setChildConc(Number(v) || 4)}
              />
              <NumberInput
                label="遇盾/超时换 IP 重试"
                description="遇验证盾或超时自动换新 Sticky"
                min={0}
                max={10}
                allowDecimal={false}
                value={proxyRetries}
                onChange={(v) => setProxyRetries(Number(v) || 0)}
              />
            </SimpleGrid>

            <Divider />

            <Switch
              label="启用远程访问密码保护（本机 127.0.0.1 默认可关闭）"
              description="开启后打开工作台需输入下方访问密码，适合把服务暴露给局域网时启用"
              checked={remoteAuth}
              onChange={(e) => setRemoteAuth(e.currentTarget.checked)}
            />

            {remoteAuth ? (
              <PasswordInput
                label="远程访问密码"
                placeholder={
                  settings?.remotePasswordSet ? '已设置（留空保留原密码）' : '至少 6 位字符'
                }
                value={remotePassword}
                onChange={(e) => setRemotePassword(e.currentTarget.value)}
              />
            ) : null}

            <Group justify="flex-end" mt="auto">
              <Button
                loading={busy === 'save-settings'}
                disabled={busy !== null}
                onClick={() => void saveSettings()}
              >
                保存运行参数
              </Button>
            </Group>
            </Stack>
          </div>
        </div>
      </SimpleGrid>

      {/* 卡片 C：实时活跃 Sticky 代理链路监控 */}
      <div className="tsw-bezel">
        <div className="tsw-bezel-core">
          <Group p="md" justify="space-between" style={{ borderBottom: '1px solid var(--tsw-border)' }}>
            <Group gap={8}>
              <Text fw={600} size="sm">
                实时活跃代理链路监控
              </Text>
              <Badge size="sm" color={activeLeases.length ? 'jade' : 'gray'} variant="light">
                当前使用中 {activeLeases.length} 条
              </Badge>
            </Group>
            <Text size="xs" c="dimmed">
              仅展示此刻正在执行任务的账号链路，结束后自动释放不留僵尸节点
            </Text>
          </Group>

          {activeLeases.length > 0 ? (
            <Table.ScrollContainer minWidth={700}>
              <Table fz="xs" verticalSpacing={10} horizontalSpacing={14}>
                <Table.Thead>
                  <Table.Tr>
                    <Table.Th w={96}>角色</Table.Th>
                    <Table.Th>绑定账号</Table.Th>
                    <Table.Th>Sticky 会话</Table.Th>
                    <Table.Th>脱敏出口指纹</Table.Th>
                    <Table.Th>已持续时长</Table.Th>
                  </Table.Tr>
                </Table.Thead>
                <Table.Tbody>
                  {activeLeases.map((lease) => (
                    <Table.Tr key={lease.leaseId}>
                      <Table.Td>
                        <Badge
                          size="xs"
                          color={lease.ownerKind === 'mother' ? 'jade' : 'celadon'}
                          variant="light"
                        >
                          {lease.ownerKind === 'mother' ? '母号链路' : '子号链路'}
                        </Badge>
                      </Table.Td>
                      <Table.Td ff="monospace" fw={600}>
                        {lease.accountEmail}
                      </Table.Td>
                      <Table.Td ff="monospace">{lease.sessionTag}</Table.Td>
                      <Table.Td ff="monospace">{lease.exitFingerprint}</Table.Td>
                      <Table.Td ff="monospace" c="dimmed">
                        {elapsedSec(lease.startedAt)}
                      </Table.Td>
                    </Table.Tr>
                  ))}
                </Table.Tbody>
              </Table>
            </Table.ScrollContainer>
          ) : (
            <Text ta="center" py="lg" c="dimmed" size="xs">
              当前空闲，暂无活跃代理链路（启动流水线时将按需秒级生成）
            </Text>
          )}
        </div>
      </div>
    </Stack>
  );
}
