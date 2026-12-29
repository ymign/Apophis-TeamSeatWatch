import { Alert, Button, Checkbox, Group, Modal, PasswordInput, Stack, Text, TextInput } from '@mantine/core';
import { useEffect, useState } from 'react';
import { api } from '../api';

export interface EditMaterialTarget {
  kind: 'mother' | 'child';
  id: string;
  email: string;
  hasTotp: boolean;
  hasPickupUrl?: boolean | undefined;
}

export function EditMaterialModal({
  target,
  onClose,
  onSaved,
}: {
  target: EditMaterialTarget | null;
  onClose: () => void;
  onSaved: () => void;
}) {
  const [password, setPassword] = useState('');
  const [totpSecret, setTotpSecret] = useState('');
  const [clearTotp, setClearTotp] = useState(false);
  const [pickupUrl, setPickupUrl] = useState('');
  const [clearPickupUrl, setClearPickupUrl] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState('');

  useEffect(() => {
    setPassword('');
    setTotpSecret('');
    setClearTotp(false);
    setPickupUrl('');
    setClearPickupUrl(false);
    setError('');
  }, [target?.id]);

  async function save() {
    if (!target) return;
    if (!password && !totpSecret.trim() && !clearTotp && !pickupUrl.trim() && !clearPickupUrl) {
      setError('请至少填写一项要修改的凭据');
      return;
    }
    setSaving(true);
    setError('');
    try {
      const payload = {
        password: password || undefined,
        totpSecret: clearTotp ? undefined : totpSecret.trim() || undefined,
        clearTotp,
        pickupUrl: clearPickupUrl ? undefined : pickupUrl.trim() || undefined,
        clearPickupUrl,
      };
      if (target.kind === 'mother') {
        await api.updateMother(target.id, payload);
      } else {
        await api.updateChild(target.id, payload);
      }
      onSaved();
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : '保存失败');
    } finally {
      setSaving(false);
    }
  }

  return (
    <Modal
      opened={target !== null}
      onClose={() => {
        if (!saving) onClose();
      }}
      title={`修正${target?.kind === 'mother' ? '母号' : '子号'}资料`}
      centered
      size="md"
      zIndex={340}
    >
      <Stack gap="md">
        <Text size="sm" ff="monospace" fw={600}>
          {target?.email}
        </Text>
        <Text size="xs" c="dimmed">
          保存后将自动清除旧缓存 Session。{target?.kind === 'child'
            ? '配置取件 URL 后，子号将优先走邮箱验证码登录（自动规避二验邮箱风控）。'
            : '母号配置取件 URL 后，若密码登录触发二验邮箱将自动通过取件链接收码验证。'}
        </Text>
        {error ? (
          <Alert color="red" variant="light">
            {error}
          </Alert>
        ) : null}

        <PasswordInput
          label="新密码（留空则保持不变）"
          placeholder="输入新密码"
          value={password}
          onChange={(e) => setPassword(e.currentTarget.value)}
        />

        <TextInput
          label="新 2FA 密钥（Base32，留空则保持不变）"
          placeholder="例如 JBSWY3DPEHPK3PXP"
          disabled={clearTotp}
          styles={{ input: { fontFamily: 'var(--mantine-font-family-monospace)' } }}
          value={totpSecret}
          onChange={(e) => setTotpSecret(e.currentTarget.value)}
        />

        {target?.hasTotp ? (
          <Checkbox
            label="清除当前 2FA（改为无 2FA 账号）"
            checked={clearTotp}
            onChange={(e) => setClearTotp(e.currentTarget.checked)}
          />
        ) : null}

        <TextInput
          label="取件 URL（可选，留空则保持不变）"
          placeholder="https://remail.best/pickup?email=...&token=..."
          disabled={clearPickupUrl}
          styles={{ input: { fontFamily: 'var(--mantine-font-family-monospace)', fontSize: 12 } }}
          value={pickupUrl}
          onChange={(e) => setPickupUrl(e.currentTarget.value)}
        />

        {target?.hasPickupUrl ? (
          <Checkbox
            label="清除当前取件 URL"
            checked={clearPickupUrl}
            onChange={(e) => setClearPickupUrl(e.currentTarget.checked)}
          />
        ) : null}

        <Group justify="flex-end">
          <Button variant="default" disabled={saving} onClick={onClose}>
            取消
          </Button>
          <Button loading={saving} onClick={() => void save()}>
            保存修正
          </Button>
        </Group>
      </Stack>
    </Modal>
  );
}
