import { Button, Group, Modal, Stack, Text } from '@mantine/core';
import { useEffect, useState } from 'react';
import { api, downloadFile } from '../api';
import { copyToClipboard, formatShortTime } from '../shared/format';
import type { ChildSub2PreviewResponse } from '../types';
import { Icon } from './Icons';
import { pushToast } from './ToastHost';

/**
 * 单子号 Sub2API JSON 实时预览与一键复制/下载弹窗：
 * 直接展示套用当前导出模板后的标准 `sub2api-data` v1 JSON，无需先下载到本地翻找文件。
 */
export function Sub2JsonPreviewModal({
  childId,
  onClose,
}: {
  childId: string | null;
  onClose: () => void;
}) {
  const [loading, setLoading] = useState(false);
  const [data, setData] = useState<ChildSub2PreviewResponse | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    if (!childId) {
      setData(null);
      setError(null);
      return;
    }
    let cancelled = false;
    setLoading(true);
    setError(null);
    setCopied(false);
    void api
      .previewChildSub2Json(childId)
      .then((res) => {
        if (!cancelled) setData(res);
      })
      .catch((err) => {
        if (!cancelled) setError(err instanceof Error ? err.message : '加载 Sub2 JSON 失败');
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [childId]);

  function handleCopy() {
    if (!data) return;
    void copyToClipboard(data.json).then((ok) => {
      if (ok) {
        setCopied(true);
        pushToast('ok', `已复制 ${data.email} 的 Sub2API JSON 到剪贴板`);
        window.setTimeout(() => setCopied(false), 1800);
      } else {
        pushToast('warn', '浏览器限制剪贴板写入，请手动全选下方内容复制');
      }
    });
  }

  async function handleDownload() {
    if (!childId || !data) return;
    const safeEmail = data.email.replace(/[^a-zA-Z0-9@._+-]/g, '_');
    await downloadFile(
      `/children/${encodeURIComponent(childId)}/sub2.json`,
      `${safeEmail}-sub2api-import-oauth.json`,
    );
    pushToast('ok', `已开始下载 ${data.email} 的 Sub2API JSON`);
  }

  return (
    <Modal
      opened={childId !== null}
      onClose={onClose}
      size={780}
      centered
      radius={12}
      zIndex={340}
      title={
        <Group gap={8}>
          <span className="tsw-studio-title-icon">
            <Icon name="terminal" size={14} />
          </span>
          <div>
            <Text fw={500} size="sm">
              Sub2API JSON 预览{data ? ` · ${data.email}` : ''}
            </Text>
            {data ? (
              <span className="tsw-meta-line">
                {data.workspaceId ? <span>空间 {data.workspaceId}</span> : null}
                {data.expiresAt ? (
                  <>
                    <span className="tsw-meta-sep">·</span>
                    <span>有效期至 {formatShortTime(data.expiresAt)}</span>
                  </>
                ) : null}
                {data.updatedAt ? (
                  <>
                    <span className="tsw-meta-sep">·</span>
                    <span>更新于 {formatShortTime(data.updatedAt)}</span>
                  </>
                ) : null}
              </span>
            ) : null}
          </div>
        </Group>
      }
    >
      <Stack gap="sm">
        {loading ? (
          <Text size="xs" c="dimmed" py="md" ta="center">
            正在解密并按当前导出模板渲染 Sub2API JSON...
          </Text>
        ) : error ? (
          <Text size="xs" c="red" py="md" ta="center">
            {error}
          </Text>
        ) : data ? (
          <>
            <pre
              style={{
                margin: 0,
                maxHeight: 420,
                overflow: 'auto',
                padding: '12px 14px',
                borderRadius: 9,
                background: '#09090b',
                color: '#e4e4e7',
                border: '1px solid #26262c',
                fontFamily: 'var(--tsw-font-mono)',
                fontSize: 11.5,
                lineHeight: 1.55,
                whiteSpace: 'pre-wrap',
                wordBreak: 'break-all',
              }}
            >
              {data.json}
            </pre>
            <Group justify="flex-end" gap={8}>
              <Button
                size="xs"
                variant="default"
                leftSection={<Icon name="download" size={13} />}
                onClick={() => void handleDownload()}
              >
                下载 .json 文件
              </Button>
              <Button
                size="xs"
                leftSection={<Icon name={copied ? 'check' : 'copy'} size={13} />}
                onClick={handleCopy}
              >
                {copied ? '已复制全部 JSON' : '一键复制 JSON'}
              </Button>
            </Group>
          </>
        ) : null}
      </Stack>
    </Modal>
  );
}
