import {
  Alert,
  Button,
  Divider,
  FileInput,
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
import { api, downloadFile, setSavedRemotePassword } from '../api';
import { Icon } from '../components/Icons';
import { PaginationFooter } from '../components/PaginationFooter';
import { pushToast } from '../components/ToastHost';
import { copyToClipboard, formatBytes, formatShortTime } from '../shared/format';
import type {
  ActiveProxyLeaseView,
  AppSettings,
  MotherProxyMode,
  ProxyConfigView,
  ProxyMode,
  ProxyTestResult,
  SystemInfoView,
  TestSub2ApiResponse,
} from '../types';

type SettingsTab = 'proxy' | 'sub2' | 'system' | 'leases';

const SETTINGS_TABS: { value: SettingsTab; label: string }[] = [
  { value: 'proxy', label: '代理分流与多节点容灾' },
  { value: 'sub2', label: 'Sub2 导出模板与一键直推' },
  { value: 'system', label: '并发、日志与加密备份' },
  { value: 'leases', label: '活跃链路' },
];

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

function arrayBufferToBase64(buffer: ArrayBuffer): string {
  const bytes = new Uint8Array(buffer);
  let binary = '';
  const chunk = 0x8000;
  for (let i = 0; i < bytes.length; i += chunk) {
    binary += String.fromCharCode(...bytes.subarray(i, i + chunk));
  }
  return btoa(binary);
}

export function ProxySettingsPage({
  proxyRevision,
  onChanged,
}: {
  proxyRevision: number;
  onChanged: () => void;
}) {
  const [activeTab, setActiveTab] = useState<SettingsTab>('proxy');
  const [savedProxy, setSavedProxy] = useState<ProxyConfigView | null>(null);
  const [activeLeases, setActiveLeases] = useState<ActiveProxyLeaseView[]>([]);
  const [settings, setSettings] = useState<AppSettings | null>(null);
  const [sysInfo, setSysInfo] = useState<SystemInfoView | null>(null);

  // 代理配置状态
  const [motherMode, setMotherMode] = useState<MotherProxyMode>('direct');
  const [motherLocalProxy, setMotherLocalProxy] = useState('http://127.0.0.1:10808');
  const [motherFallbacksText, setMotherFallbacksText] = useState('');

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

  // 并发、安全与日志状态
  const [defaultSeats, setDefaultSeats] = useState(4);
  const [motherConc, setMotherConc] = useState(3);
  const [childConc, setChildConc] = useState(4);
  const [proxyRetries, setProxyRetries] = useState(3);
  const [remoteAuth, setRemoteAuth] = useState(false);
  const [remotePassword, setRemotePassword] = useState('');
  const [logRetentionDays, setLogRetentionDays] = useState(30);
  const [autoBackupEnabled, setAutoBackupEnabled] = useState(true);

  // Sub2 导出模板、直推与自动化状态
  const [autoSub2AfterOwner, setAutoSub2AfterOwner] = useState(false);
  const [autoRefreshSub2, setAutoRefreshSub2] = useState(false);
  const [sub2Prefix, setSub2Prefix] = useState('oauth---');
  const [sub2Conc, setSub2Conc] = useState(10);
  const [sub2Priority, setSub2Priority] = useState(1);
  const [sub2Rate, setSub2Rate] = useState(1);
  const [sub2Privacy, setSub2Privacy] = useState('training_off');
  const [sub2ProxyUrl, setSub2ProxyUrl] = useState('');
  const [sub2GroupIds, setSub2GroupIds] = useState('');
  const [sub2ApiBaseUrl, setSub2ApiBaseUrl] = useState('');
  const [sub2ApiToken, setSub2ApiToken] = useState('');
  const [clearSub2Token, setClearSub2Token] = useState(false);
  const [sub2TestResult, setSub2TestResult] = useState<TestSub2ApiResponse | null>(null);

  // 备份与还原状态
  const [backupPassphrase, setBackupPassphrase] = useState('');
  const [restoreFile, setRestoreFile] = useState<File | null>(null);
  const [restorePassphrase, setRestorePassphrase] = useState('');
  const [copiedDir, setCopiedDir] = useState(false);

  const [busy, setBusy] = useState<
    | 'save-proxy'
    | 'test-mother'
    | 'test-child'
    | 'test-sub2api'
    | 'save-settings'
    | 'cleanup-logs'
    | 'hot-backup'
    | 'export-bundle'
    | 'restore-bundle'
    | null
  >(null);
  const [testResult, setTestResult] = useState<{ label: string; res: ProxyTestResult } | null>(
    null,
  );
  const [errorBanner, setErrorBanner] = useState<string | null>(null);

  const [leasePage, setLeasePage] = useState(1);
  const [leasePageSize, setLeasePageSize] = useState(10);

  async function loadAll() {
    try {
      const [cfg, cfgSettings, leases, info] = await Promise.all([
        api.getProxyConfig(),
        api.getSettings(),
        api.activeProxies(),
        api.getSystemInfo(),
      ]);
      setSavedProxy(cfg);
      setMotherMode(cfg.motherMode || 'direct');
      setMotherLocalProxy(cfg.motherLocalProxy || 'http://127.0.0.1:10808');
      setMotherFallbacksText((cfg.motherFallbackProxies ?? []).join('\n'));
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
      setLogRetentionDays(cfgSettings.logRetentionDays ?? 30);
      setAutoBackupEnabled(cfgSettings.autoBackupEnabled ?? true);

      setAutoSub2AfterOwner(cfgSettings.autoSub2AfterOwner ?? false);
      setAutoRefreshSub2(cfgSettings.autoRefreshSub2Enabled ?? false);
      setSub2Prefix(cfgSettings.sub2ExportNamePrefix ?? 'oauth---');
      setSub2Conc(cfgSettings.sub2ExportConcurrency ?? 10);
      setSub2Priority(cfgSettings.sub2ExportPriority ?? 1);
      setSub2Rate(cfgSettings.sub2ExportRateMultiplier ?? 1);
      setSub2Privacy(cfgSettings.sub2ExportPrivacyMode ?? 'training_off');
      setSub2ProxyUrl(cfgSettings.sub2ExportProxyUrl ?? '');
      setSub2GroupIds(cfgSettings.sub2ExportGroupIds ?? '');
      setSub2ApiBaseUrl(cfgSettings.sub2ApiBaseUrl ?? '');
      setSub2ApiToken('');
      setClearSub2Token(false);

      setActiveLeases(leases);
      setSysInfo(info);
    } catch (err) {
      setErrorBanner(err instanceof Error ? err.message : '加载配置失败');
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
    setErrorBanner(null);
    setTestResult(null);
    try {
      const saved = await api.saveProxyConfig({
        motherMode,
        motherLocalProxy: motherMode === 'local_proxy' ? motherLocalProxy.trim() : undefined,
        motherFallbackProxiesText: motherFallbacksText,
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
      const testRes = await api.testProxy('child');
      setTestResult({ label: '子号通道', res: testRes });
      if (testRes.ok) {
        pushToast(
          'ok',
          `配置已保存！母号走「${MOTHER_MODE_LABEL[saved.motherMode]}」（备用 ${saved.motherFallbackProxies.length}），子号测通 ${testRes.latencyMs}ms`,
        );
      } else {
        setErrorBanner(`配置已保存，但子号通道测通未通过：${testRes.message}`);
      }
    } catch (err) {
      setErrorBanner(err instanceof Error ? err.message : '保存代理配置失败');
    } finally {
      setBusy(null);
    }
  }

  async function runProxyTest(target: 'mother' | 'child') {
    setBusy(target === 'mother' ? 'test-mother' : 'test-child');
    setErrorBanner(null);
    setTestResult(null);
    try {
      const res = await api.testProxy(target);
      setTestResult({ label: target === 'mother' ? '母号通道' : '子号动态通道', res });
      if (res.ok) {
        pushToast('ok', `${target === 'mother' ? '母号' : '子号'}通道测通成功（${res.latencyMs}ms）`);
      }
    } catch (err) {
      setErrorBanner(err instanceof Error ? err.message : '测通失败');
    } finally {
      setBusy(null);
    }
  }

  async function handleTestSub2Api() {
    setBusy('test-sub2api');
    setErrorBanner(null);
    setSub2TestResult(null);
    try {
      const res = await api.testSub2ApiConnection({
        baseUrl: sub2ApiBaseUrl.trim() || undefined,
        adminToken: sub2ApiToken.trim() || undefined,
      });
      setSub2TestResult(res);
      pushToast(res.ok ? 'ok' : 'warn', res.message);
    } catch (err) {
      setErrorBanner(err instanceof Error ? err.message : '测试 Sub2API 连通失败');
    } finally {
      setBusy(null);
    }
  }

  async function saveSettings(successText: string) {
    setBusy('save-settings');
    setErrorBanner(null);
    try {
      const saved = await api.updateSettings({
        defaultSeatsPerWorkspace: defaultSeats,
        motherConcurrency: motherConc,
        childConcurrency: childConc,
        proxyMaxRetries: proxyRetries,
        remoteAuthEnabled: remoteAuth,
        remotePassword: remotePassword || undefined,
        autoSub2AfterOwner,
        autoRefreshSub2Enabled: autoRefreshSub2,
        logRetentionDays,
        autoBackupEnabled,
        sub2ExportNamePrefix: sub2Prefix,
        sub2ExportConcurrency: sub2Conc,
        sub2ExportPriority: sub2Priority,
        sub2ExportRateMultiplier: sub2Rate,
        sub2ExportPrivacyMode: sub2Privacy,
        sub2ExportProxyUrl: sub2ProxyUrl,
        sub2ExportGroupIds: sub2GroupIds,
        sub2ApiBaseUrl: sub2ApiBaseUrl,
        sub2ApiToken: sub2ApiToken.trim() || undefined,
        clearSub2ApiToken: clearSub2Token,
      });
      if (!saved.remoteAuthEnabled) {
        setSavedRemotePassword('');
      } else if (remotePassword.trim()) {
        setSavedRemotePassword(remotePassword.trim());
      }
      setSettings(saved);
      setRemotePassword('');
      setSub2ApiToken('');
      setClearSub2Token(false);
      pushToast('ok', successText);
      onChanged();
    } catch (err) {
      setErrorBanner(err instanceof Error ? err.message : '保存设置失败');
    } finally {
      setBusy(null);
    }
  }

  async function handleCleanupLogs() {
    setBusy('cleanup-logs');
    setErrorBanner(null);
    try {
      const res = await api.cleanupSystemLogs(logRetentionDays);
      pushToast(
        'ok',
        `日志维护完成：清理 ${res.deleted} 条过期日志（保留 ${res.remaining} 条并已优化索引）`,
      );
      setSysInfo(await api.getSystemInfo());
    } catch (err) {
      setErrorBanner(err instanceof Error ? err.message : '清理日志失败');
    } finally {
      setBusy(null);
    }
  }

  async function handleCreateHotBackup() {
    setBusy('hot-backup');
    setErrorBanner(null);
    try {
      const created = await api.createHotBackup();
      pushToast(
        'ok',
        `热备份已生成：${created.filename}（${formatBytes(created.sizeBytes)}，自动保留最近 7 份）`,
      );
      setSysInfo(await api.getSystemInfo());
    } catch (err) {
      setErrorBanner(err instanceof Error ? err.message : '热备份失败');
    } finally {
      setBusy(null);
    }
  }

  async function handleExportEncryptedBundle() {
    if (backupPassphrase.trim().length < 4) {
      setErrorBanner('请先输入至少 4 位备份加密口令');
      return;
    }
    setBusy('export-bundle');
    setErrorBanner(null);
    try {
      const ts = new Date().toISOString().replace(/[-:T]/g, '').slice(0, 14);
      await downloadFile(
        '/system/backups/export-bundle',
        `doraemon-tsw-backup-${ts}.tswbak`,
        {
          method: 'POST',
          body: JSON.stringify({ passphrase: backupPassphrase.trim() }),
        },
      );
      pushToast('ok', '加密资产包 (.tswbak) 已下载（内含 SQLite 快照 + master.key）');
      setBackupPassphrase('');
    } catch (err) {
      setErrorBanner(err instanceof Error ? err.message : '导出加密备份包失败');
    } finally {
      setBusy(null);
    }
  }

  async function handleRestoreEncryptedBundle() {
    if (!restoreFile || !restorePassphrase.trim()) {
      setErrorBanner('请先选择 .tswbak 文件并输入解密口令');
      return;
    }
    setBusy('restore-bundle');
    setErrorBanner(null);
    try {
      const buf = await restoreFile.arrayBuffer();
      const b64 = arrayBufferToBase64(buf);
      const res = await api.restoreBackupBundle({
        passphrase: restorePassphrase.trim(),
        bundleBase64: b64,
      });
      pushToast('ok', res.message);
      setRestoreFile(null);
      setRestorePassphrase('');
      setSysInfo(await api.getSystemInfo());
    } catch (err) {
      setErrorBanner(err instanceof Error ? err.message : '还原加密备份失败');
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
            母子分流与多节点故障转移、Sub2 导出模板与一键直推、日志保留策略及加密资产库热备份
          </p>
        </div>
        <span className="tsw-meta-line" style={{ fontSize: 12 }}>
          <span className="tsw-micro-dot" data-tone="ok" />
          <span>母号：{MOTHER_MODE_LABEL[savedProxy?.motherMode ?? motherMode]}</span>
          <span className="tsw-meta-sep">·</span>
          <span>子号：{savedProxy?.mode === 'direct' ? '直连' : savedProxy?.label ?? mode}</span>
          {sysInfo ? (
            <>
              <span className="tsw-meta-sep">·</span>
              <span style={{ fontFamily: 'var(--tsw-font-mono)' }}>v{sysInfo.version}</span>
            </>
          ) : null}
        </span>
      </div>

      {/* 极简下划线子导航（严守 100vh 零整页滚动条，活跃链路独立第 4 页签释放空间） */}
      <div className="tsw-tab-strip">
        <div className="tsw-status-tabs" role="tablist" aria-label="系统配置分类">
          {SETTINGS_TABS.map((t) => (
            <button
              key={t.value}
              type="button"
              role="tab"
              className="tsw-status-tab"
              data-active={activeTab === t.value || undefined}
              onClick={() => setActiveTab(t.value)}
            >
              <span>{t.label}</span>
              {t.value === 'leases' ? (
                <span className="tsw-status-tab-count">{activeLeases.length}</span>
              ) : null}
            </button>
          ))}
        </div>
      </div>

      {errorBanner ? (
        <Alert
          color="cinnabar"
          variant="light"
          py={6}
          withCloseButton
          onClose={() => setErrorBanner(null)}
          style={{ flexShrink: 0 }}
        >
          {errorBanner}
        </Alert>
      ) : null}

      {/* Tab 1：母子代理分流与多节点故障转移（全屏舒展无拥挤） */}
      {activeTab === 'proxy' ? (
        <div className="tsw-proxy-top-grid" style={{ flex: 1, minHeight: 0 }}>
          {/* 左卡：母号通道与备用多端口容灾 */}
          <div className="tsw-proxy-card" style={{ maxHeight: '100%' }}>
            <Stack gap="sm" h="100%">
                <Group justify="space-between" wrap="wrap" gap={6}>
                  <Group gap={7}>
                    <Icon name="mothers" size={14} style={{ color: 'var(--tsw-text-secondary)' }} />
                    <Text fw={500} size="sm">
                      母号主通道与多端口自动容灾
                    </Text>
                  </Group>
                  <span className="tsw-meta-line">
                    备用节点 {savedProxy?.motherFallbackProxies?.length ?? 0} 个
                  </span>
                </Group>

                <SegmentedControl
                  size="xs"
                  fullWidth
                  value={motherMode}
                  onChange={(v) => setMotherMode(v as MotherProxyMode)}
                  data={[
                    { value: 'direct', label: '本机直连 / v2rayN TUN' },
                    { value: 'local_proxy', label: '本机代理端口' },
                    { value: 'same_as_child', label: '复用子号动态代理' },
                  ]}
                />

                {motherMode === 'local_proxy' ? (
                  <TextInput
                    label="母号本机主代理地址"
                    size="xs"
                    placeholder="如 http://127.0.0.1:10808 或 socks5h://127.0.0.1:10808"
                    styles={{
                      input: { fontFamily: 'var(--mantine-font-family-monospace)', fontSize: 12 },
                    }}
                    value={motherLocalProxy}
                    onChange={(e) => setMotherLocalProxy(e.currentTarget.value)}
                  />
                ) : null}

                <Textarea
                  label="备用本地代理 / 节点列表（可选，每行 1 个，遇超时或 429 重试自动轮切）"
                  description="单母号还可在「母号详情弹窗」单独绑定 1 对 1 专属固定住宅 IP"
                  size="xs"
                  minRows={3}
                  maxRows={4}
                  placeholder={'http://127.0.0.1:10809\nsocks5h://127.0.0.1:10810'}
                  styles={{
                    input: { fontFamily: 'var(--mantine-font-family-monospace)', fontSize: 12 },
                  }}
                  value={motherFallbacksText}
                  onChange={(e) => setMotherFallbacksText(e.currentTarget.value)}
                />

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

                <Group justify="flex-end" mt="auto" gap={6}>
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

            {/* 右卡：子号动态 Sticky 通道 */}
            <div className="tsw-proxy-card" style={{ maxHeight: '100%' }}>
              <Stack gap="sm" h="100%">
                <Group justify="space-between" wrap="wrap" gap={6}>
                  <Group gap={7}>
                    <Icon name="proxy" size={14} style={{ color: 'var(--tsw-text-secondary)' }} />
                    <Text fw={500} size="sm">
                      子号动态 Sticky 通道（内置 IPv4 预解析）
                    </Text>
                  </Group>
                </Group>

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
                        onChange={(v) =>
                          setProtocol((v as 'socks5h' | 'http' | 'https') || 'socks5h')
                        }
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
                      label="粘贴 yhm-gpt--register 代理串（自动重写 sid / region）"
                      size="xs"
                      style={{ gridColumn: 'span 2' }}
                      placeholder={
                        savedProxy?.templateSet
                          ? `已保存：${savedProxy.templateMasked}（留空不变）`
                          : 'socks5h://user-region-US-sid-auto:pass@us.arxlabs.io:3010'
                      }
                      styles={{
                        input: { fontFamily: 'var(--mantine-font-family-monospace)', fontSize: 12 },
                      }}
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
                    styles={{
                      input: { fontFamily: 'var(--mantine-font-family-monospace)', fontSize: 12 },
                    }}
                    value={staticProxiesText}
                    onChange={(e) => setStaticProxiesText(e.currentTarget.value)}
                  />
                ) : null}
              </Stack>
            </div>
        </div>
      ) : null}

      {/* Tab 4：独立活跃代理链路实时监控（100vh 锁高 + 固定底部分页） */}
      {activeTab === 'leases' ? (
        <div className="tsw-table-card" style={{ flex: 1, minHeight: 0 }}>
          <div className="tsw-table-subbar">
            <Group gap={8}>
              <Text fw={500} size="xs">
                实时活跃代理链路监控
              </Text>
              <span className="tsw-subtle-tag" data-tone={activeLeases.length ? 'ok' : undefined}>
                活跃中 {activeLeases.length} 条
              </span>
            </Group>
            <Text size="xs" c="dimmed">
              母号默认直连本机 TUN 或专属固定 IP；子号按需秒级生成独立 IPv4 Sticky 链路，任务结束自动释放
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
                        <span
                          className="tsw-subtle-tag"
                          data-tone={lease.ownerKind === 'mother' ? 'ok' : undefined}
                        >
                          {lease.ownerKind === 'mother' ? '母号链路' : '子号链路'}
                        </span>
                      </Table.Td>
                      <Table.Td ff="monospace" fw={500}>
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
              <div className="tsw-empty-box" style={{ minHeight: 160 }}>
                <div className="tsw-empty-icon">
                  <Icon name="proxy" size={18} />
                </div>
                <Text size="sm" fw={500}>
                  当前空闲，暂无活跃代理链路
                </Text>
                <Text c="dimmed" size="xs">
                  启动空间发现、定向邀请、Sub2 授权或账号体检时会自动签发 Sticky 链路并实时展示于此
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
      ) : null}

      {/* Tab 2：Sub2 导出模板参数、Sub2API 直推与全自动流水线开关 */}
      {activeTab === 'sub2' ? (
        <div className="tsw-proxy-top-grid" style={{ flex: 1, minHeight: 0 }}>
          <div className="tsw-proxy-card" style={{ maxHeight: '100%' }}>
            <Stack gap="sm" h="100%">
              <Group gap={7}>
                <Icon name="spark" size={14} style={{ color: 'var(--tsw-text-secondary)' }} />
                <Text fw={500} size="sm">
                  Sub2API JSON 导出模板参数（实时套用，改完即生效）
                </Text>
              </Group>
              <Text size="xs" c="dimmed">
                所有单号下载、批量打包导出及一键直推 Sub2API 均实时套用以下模板，无需重新执行 OAuth 授权。
              </Text>

              <SimpleGrid cols={2} spacing="xs">
                <TextInput
                  label="账号命名前缀"
                  description="如 oauth--- 或 doraemon---"
                  size="xs"
                  value={sub2Prefix}
                  onChange={(e) => setSub2Prefix(e.currentTarget.value)}
                />
                <Select
                  label="隐私训练开关 (privacy_mode)"
                  description="写入账号 extra.privacy_mode"
                  size="xs"
                  allowDeselect={false}
                  data={[
                    { value: 'training_off', label: '关闭模型训练 (training_off · 推荐)' },
                    { value: 'default', label: '平台默认 (default)' },
                  ]}
                  value={sub2Privacy}
                  onChange={(v) => setSub2Privacy(v ?? 'training_off')}
                />
                <NumberInput
                  label="单账号并发上限 (concurrency)"
                  size="xs"
                  min={1}
                  max={500}
                  allowDecimal={false}
                  value={sub2Conc}
                  onChange={(v) => setSub2Conc(Number(v) || 10)}
                />
                <NumberInput
                  label="调度优先级 (priority)"
                  size="xs"
                  min={0}
                  max={100}
                  allowDecimal={false}
                  value={sub2Priority}
                  onChange={(v) => setSub2Priority(Number(v) || 1)}
                />
                <NumberInput
                  label="计费倍率 (rate_multiplier)"
                  size="xs"
                  min={0.1}
                  max={100}
                  step={0.1}
                  decimalScale={2}
                  value={sub2Rate}
                  onChange={(v) => setSub2Rate(Number(v) || 1)}
                />
                <TextInput
                  label="可选：随 JSON 附带默认代理"
                  description="留空则导出 proxies: []"
                  size="xs"
                  placeholder="socks5://user:pass@host:port"
                  styles={{
                    input: { fontFamily: 'var(--mantine-font-family-monospace)', fontSize: 12 },
                  }}
                  value={sub2ProxyUrl}
                  onChange={(e) => setSub2ProxyUrl(e.currentTarget.value)}
                />
              </SimpleGrid>

              <TextInput
                label="目标分组 ID（可选，逗号分隔）"
                description="如填 1 或 1,3，将在导出与直推 JSON 的每个账号条目里自动写入 group_ids 数组"
                size="xs"
                placeholder="留空不写入 group_ids（例如 1 或 1,2）"
                styles={{
                  input: { fontFamily: 'var(--mantine-font-family-monospace)', fontSize: 12 },
                }}
                value={sub2GroupIds}
                onChange={(e) => setSub2GroupIds(e.currentTarget.value)}
              />

              <Divider label="全自动闭环策略" labelPosition="left" />

              <Switch
                size="xs"
                checked={autoSub2AfterOwner}
                onChange={(e) => setAutoSub2AfterOwner(e.currentTarget.checked)}
                label="默认开启「邀请成 Owner 后顺带自动完成 Sub2 授权」（复用同条 Sticky 代理与热会话，免重登）"
              />
              <Switch
                size="xs"
                checked={autoRefreshSub2}
                onChange={(e) => setAutoRefreshSub2(e.currentTarget.checked)}
                label="开启后台每小时巡检：自动对 48 小时内到期的 Sub2 子号执行 refresh_token 秒级续期"
              />

              <Group justify="flex-end" mt="auto">
                <Button
                  size="xs"
                  loading={busy === 'save-settings'}
                  onClick={() => void saveSettings('Sub2 导出模板与自动化策略已保存并实时生效')}
                >
                  保存 Sub2 模板与自动化配置
                </Button>
              </Group>
            </Stack>
          </div>

          <div className="tsw-proxy-card" style={{ maxHeight: '100%' }}>
            <Stack gap="sm" h="100%">
              <Group gap={7}>
                <Icon name="upload" size={14} style={{ color: 'var(--tsw-text-secondary)' }} />
                <Text fw={500} size="sm">
                  Sub2API 站点一键直推配置
                </Text>
              </Group>
              <Text size="xs" c="dimmed">
                配置你的 Sub2API 站点地址与管理员 Token 后，在「子号授权」页或「母号详情」弹窗即可免下载手动上传，一键直推入池并自动标记「已推送」。
              </Text>

              <TextInput
                label="Sub2API 站点地址（支持填根地址或完整导入接口 URL）"
                size="xs"
                placeholder="如 https://sub2.example.com 或 https://sub2.example.com/api/v1/admin/accounts/data"
                styles={{
                  input: { fontFamily: 'var(--mantine-font-family-monospace)', fontSize: 12 },
                }}
                value={sub2ApiBaseUrl}
                onChange={(e) => setSub2ApiBaseUrl(e.currentTarget.value)}
              />

              <PasswordInput
                label="管理员 Token / API Key（AES-256-GCM 加密存库）"
                size="xs"
                placeholder={
                  settings?.sub2ApiTokenSet
                    ? '已加密保存（留空保持不变）'
                    : '输入 Bearer Token 或 Admin API Key'
                }
                value={sub2ApiToken}
                onChange={(e) => setSub2ApiToken(e.currentTarget.value)}
              />

              {settings?.sub2ApiTokenSet ? (
                <Switch
                  size="xs"
                  color="red"
                  checked={clearSub2Token}
                  onChange={(e) => setClearSub2Token(e.currentTarget.checked)}
                  label="保存时清除已存储的 Sub2API Token"
                />
              ) : null}

              {sub2TestResult ? (
                <div className="tsw-modal-hint-bar">
                  <Group justify="space-between" wrap="wrap" gap={6}>
                    <Group gap={6}>
                      <span
                        className="tsw-micro-dot"
                        data-tone={sub2TestResult.ok ? 'ok' : 'err'}
                      />
                      <Text size="xs" fw={500}>
                        {sub2TestResult.message}
                      </Text>
                    </Group>
                    <Text size="xs" ff="monospace" c="dimmed">
                      {sub2TestResult.latencyMs}ms
                    </Text>
                  </Group>
                  {sub2TestResult.endpoint ? (
                    <Text size="xs" ff="monospace" c="dimmed" mt={3}>
                      探测地址：{sub2TestResult.endpoint}
                    </Text>
                  ) : null}
                </div>
              ) : null}

              <Group justify="flex-end" mt="auto" gap={8}>
                <Button
                  size="xs"
                  variant="default"
                  loading={busy === 'test-sub2api'}
                  disabled={busy !== null || !sub2ApiBaseUrl.trim()}
                  onClick={() => void handleTestSub2Api()}
                >
                  测试连通 Sub2API
                </Button>
                <Button
                  size="xs"
                  loading={busy === 'save-settings'}
                  disabled={busy !== null}
                  onClick={() => void saveSettings('Sub2API 直推配置已加密保存')}
                >
                  保存 Sub2API 直推配置
                </Button>
              </Group>
            </Stack>
          </div>
        </div>
      ) : null}

      {/* Tab 3：并发控制、日志自动清理与 SQLite 加密资产库热备份/恢复 */}
      {activeTab === 'system' ? (
        <div className="tsw-proxy-top-grid" style={{ flex: 1, minHeight: 0 }}>
          {/* 左卡：并发、安全与日志清理 */}
          <div className="tsw-proxy-card" style={{ maxHeight: '100%' }}>
            <Stack gap="sm" h="100%">
              <Group gap={7}>
                <Icon name="shield" size={14} style={{ color: 'var(--tsw-text-secondary)' }} />
                <Text fw={500} size="sm">
                  流水线并发、访问保护与日志轮转
                </Text>
              </Group>

              <SimpleGrid cols={2} spacing="xs">
                <NumberInput
                  label="每空间目标子号数"
                  size="xs"
                  min={1}
                  max={20}
                  allowDecimal={false}
                  value={defaultSeats}
                  onChange={(v) => setDefaultSeats(Number(v) || 4)}
                />
                <NumberInput
                  label="母号并发数"
                  size="xs"
                  min={1}
                  max={20}
                  allowDecimal={false}
                  value={motherConc}
                  onChange={(v) => setMotherConc(Number(v) || 3)}
                />
                <NumberInput
                  label="单空间子号并发数"
                  size="xs"
                  min={1}
                  max={10}
                  allowDecimal={false}
                  value={childConc}
                  onChange={(v) => setChildConc(Number(v) || 4)}
                />
                <NumberInput
                  label="遇盾/超时换 IP 重试"
                  size="xs"
                  min={0}
                  max={10}
                  allowDecimal={false}
                  value={proxyRetries}
                  onChange={(v) => setProxyRetries(Number(v) || 0)}
                />
              </SimpleGrid>

              <Divider label="日志保留与自动清理" labelPosition="left" />

              <Group align="flex-end" gap={8}>
                <NumberInput
                  label="执行日志自动保留天数（0 = 永久保留）"
                  size="xs"
                  min={0}
                  max={365}
                  allowDecimal={false}
                  style={{ flex: 1 }}
                  value={logRetentionDays}
                  onChange={(v) => setLogRetentionDays(Number(v) || 0)}
                />
                <Button
                  size="xs"
                  variant="default"
                  loading={busy === 'cleanup-logs'}
                  onClick={() => void handleCleanupLogs()}
                >
                  立即清理日志
                </Button>
              </Group>

              <Divider label="远程访问密码" labelPosition="left" />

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
                  onClick={() => void saveSettings('并发、日志保留与安全参数已保存并生效')}
                >
                  保存系统参数
                </Button>
              </Group>
            </Stack>
          </div>

          {/* 右卡：本地 SQLite 加密资产库热备份与口令打包还原 */}
          <div className="tsw-proxy-card" style={{ maxHeight: '100%' }}>
            <Stack gap="sm" h="100%">
              <Group justify="space-between" wrap="wrap" gap={6}>
                <Group gap={7}>
                  <Icon name="history" size={14} style={{ color: 'var(--tsw-text-secondary)' }} />
                  <Text fw={500} size="sm">
                    加密资产库热备份与换机迁移
                  </Text>
                </Group>
                {sysInfo ? (
                  <span className="tsw-meta-line" style={{ fontFamily: 'var(--tsw-font-mono)' }}>
                    <span>库体积 {formatBytes(sysInfo.dbSizeBytes)}</span>
                    <span className="tsw-meta-sep">·</span>
                    <span>日志 {sysInfo.logCount} 条</span>
                  </span>
                ) : null}
              </Group>

              {sysInfo ? (
                <Group justify="space-between" align="center" gap={6} wrap="nowrap">
                  <Text size="xs" c="dimmed" ff="monospace" lineClamp={1} style={{ flex: 1 }}>
                    数据目录：{sysInfo.dataDir}
                  </Text>
                  <button
                    type="button"
                    className="tsw-ghost-action"
                    onClick={() => {
                      void copyToClipboard(sysInfo.dataDir).then((ok) => {
                        if (ok) {
                          setCopiedDir(true);
                          pushToast('ok', '已复制数据目录路径到剪贴板');
                          window.setTimeout(() => setCopiedDir(false), 1400);
                        }
                      });
                    }}
                  >
                    {copiedDir ? '已复制路径' : '复制目录'}
                  </button>
                </Group>
              ) : null}

              <Group justify="space-between" align="center" wrap="wrap" gap={8}>
                <Switch
                  size="xs"
                  checked={autoBackupEnabled}
                  onChange={(e) => setAutoBackupEnabled(e.currentTarget.checked)}
                  label="每日自动热备份（VACUUM INTO，自动保留最近 7 份）"
                />
                <Button
                  size="xs"
                  variant="default"
                  loading={busy === 'hot-backup'}
                  onClick={() => void handleCreateHotBackup()}
                >
                  立即热备份
                </Button>
              </Group>

              <Divider label="带口令打包加密备份 (.tswbak，含数据库 + master.key)" labelPosition="left" />

              <Group align="flex-end" gap={8}>
                <PasswordInput
                  label="设置打包加密口令（至少 4 位）"
                  size="xs"
                  style={{ flex: 1 }}
                  placeholder="用于换机还原时解密"
                  value={backupPassphrase}
                  onChange={(e) => setBackupPassphrase(e.currentTarget.value)}
                />
                <Button
                  size="xs"
                  loading={busy === 'export-bundle'}
                  onClick={() => void handleExportEncryptedBundle()}
                >
                  下载加密包
                </Button>
              </Group>

              <SimpleGrid cols={2} spacing="xs">
                <FileInput
                  label="选择 .tswbak 备份包还原"
                  placeholder="选择备份文件"
                  accept=".tswbak"
                  size="xs"
                  clearable
                  value={restoreFile}
                  onChange={setRestoreFile}
                />
                <Group align="flex-end" gap={6} wrap="nowrap">
                  <PasswordInput
                    label="解密口令"
                    size="xs"
                    style={{ flex: 1 }}
                    placeholder="输入原口令"
                    value={restorePassphrase}
                    onChange={(e) => setRestorePassphrase(e.currentTarget.value)}
                  />
                  <Button
                    size="xs"
                    variant="default"
                    loading={busy === 'restore-bundle'}
                    disabled={!restoreFile || !restorePassphrase.trim()}
                    onClick={() => void handleRestoreEncryptedBundle()}
                  >
                    校验还原
                  </Button>
                </Group>
              </SimpleGrid>

              {sysInfo && sysInfo.backups.length > 0 ? (
                <div style={{ maxHeight: 118, overflowY: 'auto' }}>
                  <Table fz="xs" verticalSpacing={4} horizontalSpacing={8}>
                    <Table.Thead>
                      <Table.Tr>
                        <Table.Th>本地热备快照</Table.Th>
                        <Table.Th w={80}>体积</Table.Th>
                        <Table.Th w={135}>时间</Table.Th>
                      </Table.Tr>
                    </Table.Thead>
                    <Table.Tbody>
                      {sysInfo.backups.slice(0, 7).map((b) => (
                        <Table.Tr key={b.filename}>
                          <Table.Td ff="monospace">{b.filename}</Table.Td>
                          <Table.Td ff="monospace" c="dimmed">
                            {formatBytes(b.sizeBytes)}
                          </Table.Td>
                          <Table.Td ff="monospace" c="dimmed">
                            {formatShortTime(b.createdAt)}
                          </Table.Td>
                        </Table.Tr>
                      ))}
                    </Table.Tbody>
                  </Table>
                </div>
              ) : (
                <Text size="xs" c="dimmed">
                  暂无本地热备快照，点击「立即热备份」即可生成一致性快照。
                </Text>
              )}
            </Stack>
          </div>
        </div>
      ) : null}
    </div>
  );
}
