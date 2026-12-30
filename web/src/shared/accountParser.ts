export interface ParsedAccountPreview {
  line: number;
  email: string;
  hasTotp: boolean;
  hasPickupUrl: boolean;
  pickupHost?: string | undefined;
  remark?: string | undefined;
  valid: boolean;
  reason?: string | undefined;
}

/**
 * 标准化并校验取件 URL（与后端 `normalize_pickup_url` 规则一致，兼容 remail.aishop6.com 迁移）。
 */
export function validatePickupUrl(raw: string): { ok: true; host: string } | { ok: false; reason: string } {
  const trimmed = raw.trim();
  if (!trimmed) return { ok: false, reason: '取件 URL 为空' };
  if (trimmed.length > 2048 || /\s/.test(trimmed)) {
    return { ok: false, reason: '取件 URL 长度超限或包含空白字符' };
  }
  try {
    const parsed = new URL(trimmed);
    if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') {
      return { ok: false, reason: '取件 URL 必须以 http:// 或 https:// 开头' };
    }
    if (!parsed.hostname) {
      return { ok: false, reason: '取件 URL 缺少合法域名' };
    }
    const host =
      parsed.hostname.toLowerCase() === 'remail.aishop6.com'
        ? 'remail.best'
        : parsed.hostname.toLowerCase();
    return { ok: true, host };
  } catch {
    return { ok: false, reason: '取件 URL 格式无效，需为完整 http(s):// 链接' };
  }
}

/** 按指定分隔符最多切分 5 段（第 5 段为可选备注/标签）。 */
function splitMaxFive(line: string, sep: string): string[] {
  const out: string[] = [];
  let rest = line;
  for (let i = 0; i < 4; i += 1) {
    const idx = rest.indexOf(sep);
    if (idx === -1) break;
    out.push(rest.slice(0, idx).trim());
    rest = rest.slice(idx + sep.length);
  }
  out.push(rest.trim());
  return out;
}

/**
 * 统一客户端账号文本预览解析器：
 * 完整支持：
 * - `账号----密码`
 * - `账号----密码----2FA`
 * - `账号----密码----取件URL`（无 2FA + 取件 URL）
 * - `账号----密码----2FA----取件URL`（4 段完整格式，2FA 允许留空）
 */
export function parseAccountPreviewLines(
  text: string,
  options?: { forbidEmail?: string | undefined },
): ParsedAccountPreview[] {
  const rows: ParsedAccountPreview[] = [];
  const seen = new Set<string>();
  const forbidden = options?.forbidEmail?.trim().toLowerCase();

  text.split('\n').forEach((raw, idx) => {
    const cleaned = raw.replace(/\uFEFF/g, '').replace(/\u200B/g, '').replace(/\u3000/g, ' ');
    const trimmed = cleaned.trim();
    if (!trimmed || trimmed.startsWith('#')) return;

    const parts = trimmed.includes('----')
      ? splitMaxFive(trimmed, '----')
      : trimmed.includes('---')
        ? splitMaxFive(trimmed, '---')
        : trimmed.includes('\t')
          ? splitMaxFive(trimmed, '\t')
          : trimmed.includes('|')
            ? splitMaxFive(trimmed, '|')
            : [trimmed];

    const email = (parts[0] ?? '').toLowerCase();
    const password = parts[1] ?? '';

    if (parts.length < 2 || !/^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(email) || !password) {
      rows.push({
        line: idx + 1,
        email: email || '—',
        hasTotp: false,
        hasPickupUrl: false,
        valid: false,
        reason: '格式无效（需 账号----密码----2FA 或 账号----密码----2FA----取件URL）',
      });
      return;
    }

    if (forbidden && email === forbidden) {
      rows.push({
        line: idx + 1,
        email,
        hasTotp: false,
        hasPickupUrl: false,
        valid: false,
        reason: '不能邀请母号自身作为子号',
      });
      return;
    }

    const third = (parts[2] ?? '').trim();
    const fourth = (parts[3] ?? '').trim();
    const fifth = (parts[4] ?? '').trim();
    const thirdIsUrl = !fourth && /^https?:\/\//i.test(third);
    const rawTotp = thirdIsUrl ? '' : third;
    const rawPickup = thirdIsUrl ? third : fourth;
    const remark = fifth ? fifth.slice(0, 120) : undefined;

    const normTotp = rawTotp.replace(/[\s=-]/g, '').toUpperCase();
    if (normTotp && (normTotp.length < 8 || !/^[A-Z2-7]+$/.test(normTotp))) {
      rows.push({
        line: idx + 1,
        email,
        hasTotp: false,
        hasPickupUrl: false,
        valid: false,
        reason: '2FA 密钥不是合法 Base32 格式',
      });
      return;
    }

    let pickupHost: string | undefined;
    if (rawPickup) {
      const checked = validatePickupUrl(rawPickup);
      if (!checked.ok) {
        rows.push({
          line: idx + 1,
          email,
          hasTotp: Boolean(normTotp),
          hasPickupUrl: false,
          valid: false,
          reason: checked.reason,
        });
        return;
      }
      pickupHost = checked.host;
    }

    if (seen.has(email)) {
      rows.push({
        line: idx + 1,
        email,
        hasTotp: Boolean(normTotp),
        hasPickupUrl: Boolean(pickupHost),
        pickupHost,
        valid: false,
        reason: '文本内邮箱重复',
      });
      return;
    }
    seen.add(email);

    rows.push({
      line: idx + 1,
      email,
      hasTotp: Boolean(normTotp),
      hasPickupUrl: Boolean(pickupHost),
      pickupHost,
      remark,
      valid: true,
    });
  });

  return rows;
}
