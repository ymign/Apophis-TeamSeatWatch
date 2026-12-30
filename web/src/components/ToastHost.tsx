import { useEffect, useState } from 'react';
import { Icon } from './Icons';

export type ToastTone = 'ok' | 'err' | 'warn' | 'info';

export interface ToastItem {
  id: number;
  tone: ToastTone;
  text: string;
}

type Listener = (item: ToastItem) => void;

let seq = 1;
const listeners = new Set<Listener>();

/**
 * 触发右上角非侵入式黑白极简浮层提示（3.2 秒自动淡出，不撑开页面、不导致表格上下跳动）。
 */
export function pushToast(tone: ToastTone, text: string) {
  const item: ToastItem = { id: seq++, tone, text };
  for (const fn of listeners) {
    fn(item);
  }
}

export function ToastHost() {
  const [items, setItems] = useState<ToastItem[]>([]);

  useEffect(() => {
    const onItem: Listener = (item) => {
      setItems((prev) => [...prev.slice(-3), item]);
      window.setTimeout(() => {
        setItems((prev) => prev.filter((x) => x.id !== item.id));
      }, 3400);
    };
    listeners.add(onItem);
    return () => {
      listeners.delete(onItem);
    };
  }, []);

  if (!items.length) return null;

  return (
    <div className="tsw-toast-stack" role="status" aria-live="polite">
      {items.map((item) => (
        <div key={item.id} className="tsw-toast-card" data-tone={item.tone}>
          <span
            className="tsw-micro-dot"
            data-tone={
              item.tone === 'ok'
                ? 'ok'
                : item.tone === 'err'
                  ? 'err'
                  : item.tone === 'warn'
                    ? 'warn'
                    : 'muted'
            }
          />
          <span className="tsw-toast-text">{item.text}</span>
          <button
            type="button"
            className="tsw-toast-close"
            aria-label="关闭提示"
            onClick={() => setItems((prev) => prev.filter((x) => x.id !== item.id))}
          >
            <Icon name="x" size={12} />
          </button>
        </div>
      ))}
    </div>
  );
}
