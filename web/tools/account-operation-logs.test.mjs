import test from 'node:test';
import assert from 'node:assert/strict';
import { logDescription, logStatus, formatAccountLogs } from '../src/owner/accountOperationLogs.ts';

test('uncertain invitation receipts remain pending and preserve diagnostic context in copied logs', () => {
  const entry = { id: 'receipt:1', occurredAt: '2026-12-12T11:00:00.000Z', eventType: 'join.stage_finished', stage: 'send_invitation', status: 'unknown', correlationId: 'trace-id', httpStatus: 403, attemptNo: 2, durationMs: 1234, diagnosticCode: 'invitation_rejected', requestSent: true, requestMayHaveEffect: true };
  assert.equal(logStatus(entry.status).label, '结果待确认');
  const text = formatAccountLogs({ batchId: 'batch', accountId: 'account', identifier: 'child@example.test', motherIdentifier: 'mother@example.test', workspaceName: '测试空间', batchName: '测试批次', schemaVersion: 62, retentionDays: 7, items: [entry], total: 1, page: 1, pageSize: 100 });
  for (const expected of ['测试空间', '测试批次', 'trace-id', 'HTTP=403', '尝试=2', '耗时=1234', '变更请求已发送=是', '诊断码=invitation_rejected']) assert.ok(text.includes(expected), expected);
});

test('membership diagnostics distinguish incomplete reads, absent members, and recipient step receipts', () => {
  assert.match(logDescription({ eventType: 'operation.account_progress', status: 'unknown', membershipComplete: true, memberPresent: false, invitationPresent: true }), /成员名单已完整读取；未找到目标成员；目标邀请仍存在/);
  assert.match(logDescription({ eventType: 'operation.current_state', status: 'unknown', recipientRequestSent: true, recipientRequestConfirmed: false, recipientAcceptSent: false }), /已发送，回执未确认；接受邀请：未发送/);
  assert.match(logDescription({ eventType: 'operation.current_state', status: 'unknown', recipientRequestSent: true, recipientRequestConfirmed: true, recipientAcceptSent: true }), /已收到成功回执；接受邀请：已发送/);
});
