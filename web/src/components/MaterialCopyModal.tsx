import { Button, Group, Modal, Stack, Text, Textarea } from '@mantine/core';
import { useEffect, useRef, useState } from 'react';
import { downloadFile } from '../api';
import { copyToClipboard } from '../shared/format';
import { Icon } from './Icons';

export interface MaterialCopyTarget {
  childId: string;
  email: string;
  line: string;
}

/**
 * 导入原格式账密一键复制 / 下载弹窗：
 * 当浏览器异步拉取后剪贴板写入被安全策略拦截时自动弹出，确保用户可在同步手势内 100% 复制或下载 TXT。
 */
export function MaterialCopyModal({
  target,
  onClose,
}: {
  target: MaterialCopyTarget | null;
  onClose: () => void;
}) {
  const [copied, setCopied] = useState(false);
  const inputRef = useRef<HTMLTextAreaElement | null>(null);

  useEffect(() => {
    setCopied(false);
    if (!target) return;
    const timer = window.setTimeout(() => {
      inputRef.current?.focus();
      inputRef.current?.select();
    }, 60);
    return () => window.clearTimeout(timer);
  }, [target]);

  function handleSyncCopy() {
    if (!target) return;
    // 在同步点击事件内先选中并触发 execCommand / clipboard API，避免手势过期
    if (inputRef.current) {
      inputRef.current.focus();
      inputRef.current.select();
    }
    void copyToClipboard(target.line).then((ok) => {
      if (ok) {
        setCopied(true);
        window.setTimeout(() => setCopied(false), 1800);
      }
    });
  }

  async function handleDownload() {
    if (!target) return;
    const safeEmail = target.email.replace(/[^a-zA-Z0-9@._+-]/g, '_');
    await downloadFile(
      `/children/${encodeURIComponent(target.childId)}/material.txt`,
      `${safeEmail}-account.txt`,
    );
  }

  return (
    <Modal
      opened={target !== null}
      onClose={onClose}
      title={target ? `原格式账密 · ${target.email}` : '原格式账密'}
      size="lg"
      centered
    >
      {target ? (
        <Stack gap="sm">
          <Text size="xs" c="dimmed">
            与导入格式完全一致（<code>账号----密码----2FA----取件URL</code>），可直接点击下方按钮复制或下载 TXT。
          </Text>
          <Textarea
            ref={inputRef}
            readOnly
            autosize
            minRows={2}
            maxRows={5}
            value={target.line}
            styles={{
              input: {
                fontFamily: 'var(--tsw-font-mono)',
                fontSize: 12,
                wordBreak: 'break-all',
              },
            }}
          />
          <Group justify="flex-end" gap={8}>
            <Button
              size="xs"
              variant="default"
              leftSection={<Icon name="download" size={13} />}
              onClick={() => void handleDownload()}
            >
              下载 TXT
            </Button>
            <Button
              size="xs"
              leftSection={<Icon name={copied ? 'check' : 'copy'} size={13} />}
              onClick={handleSyncCopy}
            >
              {copied ? '已复制到剪贴板' : '立即复制'}
            </Button>
          </Group>
        </Stack>
      ) : null}
    </Modal>
  );
}
