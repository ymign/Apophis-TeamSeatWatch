import { validTwoFactorSecret } from './materialValidation.ts';

export function motherImportPreview(text: string) {
  const seen = new Set<string>();
  return text.split(/\r?\n/).flatMap((source, index) => {
    const line = source.replace(/^\uFEFF/, '');
    if (!line.trim()) return [];
    let fields = line.split('----');
    if (fields.length === 1) fields = line.split('---');
    const parsed = fields.length === 3;
    const identifier = parsed ? fields[0]!.trim().toLowerCase() : '';
    const emailValid = identifier.length <= 254 && /^[^\s<>@]+@[^\s<>@]+$/.test(identifier);
    const valid = parsed && emailValid && Boolean(fields[1]) && fields[1]!.length <= 1024 && (fields[2]?.length ?? 0) <= 1024 && validTwoFactorSecret(fields[2] ?? '');
    const duplicate = valid && seen.has(identifier);
    if (valid) seen.add(identifier);
    // 无法解析时不展示整行，防止账号列夹带密码或 2FA。
    return [{ line: index + 1, identifier: parsed && emailValid ? identifier : '—', valid, duplicate }];
  });
}
