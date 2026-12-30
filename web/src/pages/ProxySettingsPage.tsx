import {
  Alert,
  Badge,
  Button,
  Divider,
  Group,
  NumberInput,
  PasswordInput,
  SegmentedControl,
  Select,
  SimpleGrid,
  Stack,
  Switch,
  Table,
  Text,
  Textarea,
  TextInput,
} from '@mantine/core';
import { useEffect, useMemo, useState } from 'react';
import { api, setSavedRemotePassword } from '../api';
import { Icon } from '../components/Icons';
import { PaginationFooter } from '../components/PaginationFooter';
import type {
  ActiveProxyLeaseView,
  AppSettings,
  MotherProxyMode,
  ProxyConfigView,
  ProxyMode,
  ProxyTestResult,
} from '../types';

const MODE_OPTIONS: { value: ProxyMode; label: string }[] = [
  { value: 'cliproxy', label: 'CLIProxy / ArxLabs（yhm 动态 Sticky + IPv4 加速）' },
  { value: 'custom_template', label: '粘贴 yhm-gpt--register 动态代理串 / 自定义模板' },
  { value: 'b2proxy', label: 'B2Proxy（按需生成 Sticky 住宅代理）' },
  { value: 'proxy1024', label: '1024Proxy（按需生成 Sticky 住宅代理）' },
  { value: 'static_list', label: '静态代理列表（并发不复用同一条）' },
  { value: 'direct', label: '本机直连 / TUN（子号也走本机网络）' },
];

const SUPPLIER_PRESETS: Record<string, { host: string; port: number; label: string }> = {
  cliproxy: { host: 'us.arxlabs.io', port: 3010, label: 'CLIProxy / ArxLabs' },
  b2proxy: { host: 'us.rrp.bestgo.work', port: 10000, label: 'B2Proxy' },
  proxy1024: { host: 'us.1024proxy.io', port: 3000, label: '1024Proxy' },
};

const COUNTRY_OPTIONS = [
  { value: 'US', label: 'US · 美国 (us入口)' },
  { value: 'RAND', label: 'RAND · 随机国家' },
  { value: 'RANDOM_HOT', label: '热门多国轮换 (us/sg)' },
  { value: 'BENEFIT_ROAM', label: '多国轮测 US/JP/IN/VN' },
  { value: 'GB', label: 'GB · 英国' },
  { value: 'CA', label: 'CA · 加拿大' },
  { value: 'DE', label: 'DE · 德国' },
  { value: 'JP', label: 'JP · 日本 (sg入口)' },
  { value: 'SG', label: 'SG · 新加坡 (sg入口)' },
  { value: 'IN', label: 'IN · 印度 (sg入口)' },
  { value: 'VN', label: 'VN · 越南 (sg入口)' },
  { value: 'BR', label: 'BR · 巴西' },
  { value: 'NL', label: 'NL · 荷兰' },
  { value: 'AU', label: 'AU · 澳大利亚 (sg入口)' },
  { value: 'TW', label: 'TW · 台湾 (sg入口)' },
];

const MOTHER_MODE_LABEL: Record<MotherProxyMode, string> = {
  direct: '本机直连(TUN)',
  local_proxy: '本机代理端口',
  same_as_child: '复用子号动态代理',
};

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

  const [motherMode, setMotherMode] = useState<MotherProxyMode>('direct');
  const [motherLocalProxy, setMotherLocalProxy] = useState('http://127.0.0.1:10808');

  const [mode, setMode] = useState<ProxyMode>('direct');
  const [label, setLabel] = useState('');
  const [host, setHost] = useState('');
  const [port, setPort] = useState<number>(3010);
  const [protocol, setProtocol] = useState<'socks5h' | 'http' | 'https'>('socks5h');
  const [country, setCountry] = useState('US');
  const [stateRegion, setStateRegion] = useState('');
  const [city, setCity] = useState('');
  const [sessionMinutes, setSessionMinutes] = useState<number>(30);
  const [username, setUsername] = useState('');
  const [password, setPassword] = useState('');
  const [templateUrl, setTemplateUrl] = useState('');
  const [staticProxiesText, setStaticProxiesText] = useState('');

  const [defaultSeats, setDefaultSeats] = useState(4);
  const [motherConc, setMotherConc] = useState(3);
  const [childConc, setChildConc] = useState(4);
  const [proxyRetries, setProxyRetries] = useState(3);
  const [remoteAuth, setRemoteAuth] = useState(false);
  const [remotePassword, setRemotePassword] = useState('');

  const [busy, setBusy] = useState<'save-proxy' | 'test-mother' | 'test-child' | 'save-settings' | null>(null);
  const [testResult, setTestResult] = useState<{ label: string; res: ProxyTestResult } | null>(null);
  const [notice, setNotice] = useState<{ tone: 'bamboo' | 'cinnabar'; text: string } | null>(null);

  const [leasePage, setLeasePage] = useState(1);
  const [leasePageSize, setLeasePageSize] = useState(10);

  async function loadAll() {
    try {
      const [cfg, cfgSettings, leases] = await Promise.all([
        api.getProxyConfig(),
        api.getSettings(),
        api.activeProxies(),
      ]);
      setSavedProxy(cfg);
      setMotherMode(cfg.motherMode || 'direct');
      setMotherLocalProxy(cfg.motherLocalProxy || 'http://127.0.0.1:10808');
      setMode(cfg.mode);
      setLabel(cfg.label);
      setHost(cfg.host);
      setPort(cfg.port || 3010);
      setProtocol(cfg.protocol || 'socks5h');
      setCountry(cfg.country || 'US');
      setStateRegion(cfg.state || '');
      setCity(cfg.city || '');
      setSessionMinutes(cfg.sessionMinutes || 30);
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
      setNotice({ tone: 'cinnabar', text: err instanceof Error ? err.message : '加载配置失败' });
    }
  }

  useEffect(() => {
    void loadAll();
  }, []);

  useEffect(() => {
    void api.activeProxies().then(setActiveLeases).catch(() => undefined);
  }, [proxyRevision]);

  const leaseTotalPages = Math.max(1, Math.ceil(activeLeases.length / leasePageSize));
  const safeLeasePage = Math.min(leasePage, leaseTotalPages);
  const pageLeases = useMemo(() => {
    const start = (safeLeasePage - 1) * leasePageSize;
    return activeLeases.slice(start, start + leasePageSize);
  }, [activeLeases, safeLeasePage, leasePageSize]);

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
      setLabel('yhm 动态代理模板');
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
        motherMode,
        motherLocalProxy: motherMode === 'local_proxy' ? motherLocalProxy.trim() : undefined,
        mode,
        label,
        host: host.trim(),
        port,
        protocol,
        country,
        state: stateRegion.trim(),
        city: city.trim(),
        sessionMinutes,
        username: username.trim() || undefined,
        password: password.trim() || undefined,
        templateUrl: templateUrl.trim() || undefined,
        staticProxiesText: staticProxiesText || undefined,
      });
      setSavedProxy(saved);
      setPassword('');
      setTemplateUrl('');
      onChanged();
      // 保存后自动测通子号通道（母号直连也随时可一键测）
      const testRes = await api.testProxy('child');
      setTestResult({ label: '子号通道', res: testRes });
      if (testRes.ok) {
        setNotice({
          tone: 'bamboo',
          text: `配置已保存！母号走「${MOTHER_MODE_LABEL[saved.motherMode]}」，子号通道已测通（出口 ${testRes.publicIpMasked ?? '就绪'}，${testRes.latencyMs}ms）`,
        });
      } else {
        setNotice({
          tone: 'cinnabar',
          text: `配置已保存，但子号通道测通未通过：${testRes.message}`,
        });
      }
    } catch (err) {
      setNotice({ tone: 'cinnabar', text: err instanceof Error ? err.message : '保存代理配置失败' });
    } finally {
      setBusy(null);
    }
  }

  async function runProxyTest(target: 'mother' | 'child') {
    setBusy(target === 'mother' ? 'test-mother' : 'test-child');
    setNotice(null);
    setTestResult(null);
    try {
      const res = await api.testProxy(target);
      setTestResult({ label: target === 'mother' ? '母号通道' : '子号动态通道', res });
    } catch (err) {
      setNotice({ tone: 'cinnabar', text: err instanceof Error ? err.message : '测通失败' });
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
      if (!saved.remoteAuthEnabled) {
        setSavedRemotePassword('');
      } else if (remotePassword.trim()) {
        setSavedRemotePassword(remotePassword.trim());
      }
      setSettings(saved);
      setRemotePassword('');
      setNotice({ tone: 'bamboo', text: '并发与安全参数已保存并实时生效' });
      onChanged();
    } catch (err) {
      setNotice({ tone: 'cinnabar', text: err instanceof Error ? err.message : '保存运行参数失败' });
    } finally {
      setBusy(null);
    }
  }

  const isSupplier = mode === 'cliproxy' || mode === 'b2proxy' || mode === 'proxy1024';

  return (
    <div className="tsw-page-fill">
      {/* 统一建筑页眉 */}
      <div className="tsw-page-header">
        <div>
          <h1 className="tsw-page-title">代理与设置</h1>
          <p className="tsw-page-subtitle">
            母号本机直连与子号动态 Sticky IPv4 分流策略、并发控制及实时活跃链路监控
          </p>
        </div>
        <span className="tsw-meta-line" style={{ fontSize: 12 }}>
          <span className="tsw-micro-dot" data-tone="ok" />
          <span>母号：{MOTHER_MODE_LABEL[savedProxy?.motherMode ?? motherMode]}</span>
          <span className="tsw-meta-sep">·</span>
          <span>子号：{savedProxy?.mode === 'direct' ? '直连' : savedProxy?.label ?? mode}</span>
        </span>
      </div>

      {notice ? (
        <Alert
          color={notice.tone}
          variant="light"
          py={6}
          withCloseButton
          onClose={() => setNotice(null)}
          style={{ flexShrink: 0 }}
        >
          {notice.text}
        </Alert>
      ) : null}

      <div className="tsw-proxy-layout">
        {/* 上半区：双列配置卡（独立控高，不撑破整屏） */}
        <div className="tsw-proxy-top-grid">
          {/* 卡片 A：母子分流代理架构 */}
          <div className="tsw-proxy-card">
            <Stack gap="xs">
              <Group justify="space-between" wrap="wrap" gap={6}>
                <Group gap={7}>
                  <Icon name="proxy" size={15} style={{ color: 'var(--tsw-text-secondary)' }} />
                  <Text fw={500} size="sm">
                    母子分流代理策略
                  </Text>
                </Group>
                <span className="tsw-meta-line">
                  <span>{MOTHER_MODE_LABEL[savedProxy?.motherMode ?? motherMode]}</span>
                  <span className="tsw-meta-sep">/</span>
                  <span>{savedProxy?.mode === 'direct' ? '直连' : savedProxy?.label ?? mode}</span>
                </span>
              </Group>

              {/* 母号独立通道（默认本机直连 / v2rayN TUN） */}
              <div>
                <Text size="xs" fw={500} c="dimmed" mb={4}>
                  母号通道（发现空间 / 成员管理 / 发邀请 / 设 Owner）
                </Text>
                <SegmentedControl
                  size="xs"
                  fullWidth
                  value={motherMode}
                  onChange={(v) => setMotherMode(v as MotherProxyMode)}
                  data={[
                    { value: 'direct', label: '本机直连 / v2rayN TUN（推荐）' },
                    { value: 'local_proxy', label: '本机代理端口' },
                    { value: 'same_as_child', label: '复用子号动态代理' },
                  ]}
                />
              </div>

              {motherMode === 'local_proxy' ? (
                <TextInput
                  label="母号本机代理地址"
                  size="xs"
                  placeholder="如 http://127.0.0.1:10808 或 socks5h://127.0.0.1:10808"
                  styles={{ input: { fontFamily: 'var(--mantine-font-family-monospace)', fontSize: 12 } }}
                  value={motherLocalProxy}
                  onChange={(e) => setMotherLocalProxy(e.currentTarget.value)}
                />
              ) : null}

              <Divider label="子号通道（接受邀请入群 · 内置 IPv4 预解析与 us/sg 自动分流）" labelPosition="left" />

              <Select
                label="子号动态代理模式"
                size="xs"
                allowDeselect={false}
                data={MODE_OPTIONS}
                value={mode}
                onChange={(v) => {
                  if (v) switchMode(v as ProxyMode);
                }}
              />

              {isSupplier ? (
                <>
                  <SimpleGrid cols={2} spacing="xs">
                    <TextInput
                      label="代理用户名"
                      size="xs"
                      autoComplete="off"
                      placeholder="供应商基础账号"
                      value={username}
                      onChange={(e) => setUsername(e.currentTarget.value)}
                    />
                    <PasswordInput
                      label="代理密码"
                      size="xs"
                      autoComplete="new-password"
                      placeholder={savedProxy?.passwordSet ? '已加密保存（留空不变）' : '输入密码'}
                      value={password}
                      onChange={(e) => setPassword(e.currentTarget.value)}
                    />
                  </SimpleGrid>

                  <SimpleGrid cols={3} spacing="xs">
                    <TextInput
                      label="网关地址"
                      size="xs"
                      placeholder="如 us.arxlabs.io"
                      value={host}
                      onChange={(e) => setHost(e.currentTarget.value)}
                    />
                    <NumberInput
                      label="端口"
                      size="xs"
                      min={1}
                      max={65535}
                      allowDecimal={false}
                      value={port}
                      onChange={(v) => setPort(Number(v) || 0)}
                    />
                    <Select
                      label="协议"
                      size="xs"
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

                  <SimpleGrid cols={3} spacing="xs">
                    <Select
                      label="出口国家"
                      size="xs"
                      searchable
                      allowDeselect={false}
                      data={COUNTRY_OPTIONS}
                      value={country}
                      onChange={(v) => setCountry(v ?? 'US')}
                    />
                    <TextInput
                      label="州 / 省（可选）"
                      size="xs"
                      placeholder="不限"
                      value={stateRegion}
                      onChange={(e) => setStateRegion(e.currentTarget.value)}
                    />
                    <NumberInput
                      label="粘性时长（分）"
                      size="xs"
                      min={3}
                      max={180}
                      allowDecimal={false}
                      value={sessionMinutes}
                      onChange={(v) => setSessionMinutes(Number(v) || 30)}
                    />
                  </SimpleGrid>
                </>
              ) : null}

              {mode === 'custom_template' ? (
                <SimpleGrid cols={{ base: 1, sm: 3 }} spacing="xs">
                  <TextInput
                    label="粘贴 yhm-gpt--register 代理串（自动重写 sid / region / us-sg 网关）"
                    size="xs"
                    style={{ gridColumn: 'span 2' }}
                    placeholder={
                      savedProxy?.templateSet
                        ? `已保存：${savedProxy.templateMasked}（留空不变）`
                        : 'socks5h://user-region-US-sid-auto:pass@us.arxlabs.io:3010'
                    }
                    styles={{ input: { fontFamily: 'var(--mantine-font-family-monospace)', fontSize: 12 } }}
                    value={templateUrl}
                    onChange={(e) => setTemplateUrl(e.currentTarget.value)}
                  />
                  <NumberInput
                    label="粘性时长（分）"
                    size="xs"
                    min={1}
                    max={720}
                    allowDecimal={false}
                    value={sessionMinutes}
                    onChange={(v) => setSessionMinutes(Number(v) || 30)}
                  />
                </SimpleGrid>
              ) : null}

              {mode === 'static_list' ? (
                <Textarea
                  label={`静态代理列表（已保存 ${savedProxy?.staticCount ?? 0} 条）`}
                  size="xs"
                  placeholder={'socks5h://user:pass@1.2.3.4:1080\nhttp://user:pass@5.6.7.8:8080'}
                  minRows={3}
                  styles={{ input: { fontFamily: 'var(--mantine-font-family-monospace)', fontSize: 12 } }}
                  value={staticProxiesText}
                  onChange={(e) => setStaticProxiesText(e.currentTarget.value)}
                />
              ) : null}

              {testResult ? (
                <Alert color={testResult.res.ok ? 'bamboo' : 'cinnabar'} variant="light" py={6}>
                  <Group justify="space-between" wrap="wrap">
                    <Text size="xs" fw={600}>
                      [{testResult.label}] {testResult.res.message}
                    </Text>
                    <Text size="xs" ff="monospace">
                      {testResult.res.latencyMs}ms
                    </Text>
                  </Group>
                  {testResult.res.ok ? (
                    <Text size="xs" ff="monospace" mt={2}>
                      会话：{testResult.res.sessionTag} · 指纹：{testResult.res.exitFingerprint} · 出口：
                      {testResult.res.publicIpMasked}
                    </Text>
                  ) : null}
                </Alert>
              ) : null}

              <Group justify="flex-end" mt={4} gap={6}>
                <Button
                  variant="default"
                  size="xs"
                  loading={busy === 'test-mother'}
                  disabled={busy !== null}
                  onClick={() => void runProxyTest('mother')}
                >
                  测通母号
                </Button>
                <Button
                  variant="default"
                  size="xs"
                  loading={busy === 'test-child'}
                  disabled={busy !== null}
                  onClick={() => void runProxyTest('child')}
                >
                  测通子号
                </Button>
                <Button
                  size="xs"
                  loading={busy === 'save-proxy'}
                  disabled={busy !== null}
                  onClick={() => void saveProxy()}
                >
                  保存配置并测通
                </Button>
              </Group>
            </Stack>
          </div>

          {/* 卡片 B：流水线并发与安全参数 */}
          <div className="tsw-proxy-card">
            <Stack gap="sm" h="100%">
              <Group gap={7}>
                <Icon name="shield" size={15} style={{ color: 'var(--tsw-text-secondary)' }} />
                <Text fw={500} size="sm">
                  流水线并发与安全参数
                </Text>
              </Group>

              <SimpleGrid cols={2} spacing="xs">
                <NumberInput
                  label="每空间目标子号数"
                  description="发现 Owner 空间后默认邀请数"
                  size="xs"
                  min={1}
                  max={20}
                  allowDecimal={false}
                  value={defaultSeats}
                  onChange={(v) => setDefaultSeats(Number(v) || 4)}
                />
                <NumberInput
                  label="母号并发数"
                  description="同时并发推进的母号数量"
                  size="xs"
                  min={1}
                  max={20}
                  allowDecimal={false}
                  value={motherConc}
                  onChange={(v) => setMotherConc(Number(v) || 3)}
                />
                <NumberInput
                  label="单空间子号并发数"
                  description="同空间并发入群的子号数"
                  size="xs"
                  min={1}
                  max={10}
                  allowDecimal={false}
                  value={childConc}
                  onChange={(v) => setChildConc(Number(v) || 4)}
                />
                <NumberInput
                  label="遇盾/超时换 IP 重试"
                  description="遇盾或超时自动换新 Sticky"
                  size="xs"
                  min={0}
                  max={10}
                  allowDecimal={false}
                  value={proxyRetries}
                  onChange={(v) => setProxyRetries(Number(v) || 0)}
                />
              </SimpleGrid>

              <Divider />

              <Switch
                size="xs"
                label="启用远程访问密码保护（本机 127.0.0.1 默认可关闭）"
                checked={remoteAuth}
                onChange={(e) => setRemoteAuth(e.currentTarget.checked)}
              />

              {remoteAuth ? (
                <PasswordInput
                  label="远程访问密码"
                  size="xs"
                  placeholder={settings?.remotePasswordSet ? '已设置（留空保留原密码）' : '至少 6 位字符'}
                  value={remotePassword}
                  onChange={(e) => setRemotePassword(e.currentTarget.value)}
                />
              ) : null}

              <Group justify="flex-end" mt="auto">
                <Button
                  size="xs"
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

        {/* 下半区：实时活跃代理链路监控表（撑满底部，自带底部固定分页栏） */}
        <div className="tsw-table-card">
          <div className="tsw-table-subbar">
            <Group gap={8}>
              <Text fw={600} size="xs">
                实时活跃代理链路监控
              </Text>
              <Badge size="xs" color={activeLeases.length ? 'azure' : 'gray'} variant="light">
                活跃中 {activeLeases.length} 条
              </Badge>
            </Group>
            <Text size="xs" c="dimmed">
              母号默认直连本机 TUN；子号按需秒级生成独立 IPv4 Sticky 链路，结束自动释放
            </Text>
          </div>

          <div className="tsw-table-scroll">
            {pageLeases.length > 0 ? (
              <Table fz="xs" verticalSpacing={8} horizontalSpacing={14} miw={680}>
                <Table.Thead>
                  <Table.Tr>
                    <Table.Th w={96}>角色</Table.Th>
                    <Table.Th>绑定账号</Table.Th>
                    <Table.Th>通道 / 会话</Table.Th>
                    <Table.Th>出口 / 网关</Table.Th>
                    <Table.Th>已持续时长</Table.Th>
                  </Table.Tr>
                </Table.Thead>
                <Table.Tbody>
                  {pageLeases.map((lease) => (
                    <Table.Tr key={lease.leaseId}>
                      <Table.Td>
                        <Badge
                          size="xs"
                          color={lease.ownerKind === 'mother' ? 'teal' : 'blue'}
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
            ) : (
              <div className="tsw-empty-box" style={{ minHeight: 120 }}>
                <Text c="dimmed" size="xs">
                  当前空闲，暂无活跃代理链路（启动流水线时将按母子分流策略自动分配）
                </Text>
              </div>
            )}
          </div>

          <PaginationFooter
            total={activeLeases.length}
            page={safeLeasePage}
            pageSize={leasePageSize}
            currentPageCount={pageLeases.length}
            onPageChange={setLeasePage}
            onPageSizeChange={(nextSize) => {
              setLeasePageSize(nextSize);
              setLeasePage(1);
            }}
          />
        </div>
      </div>
    </div>
  );
}
