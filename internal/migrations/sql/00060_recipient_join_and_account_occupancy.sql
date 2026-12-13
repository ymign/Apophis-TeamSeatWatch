-- +goose Up
ALTER TABLE tsw_operation_targets
 ADD COLUMN membership_only boolean NOT NULL DEFAULT false,
 ADD COLUMN recipient_request_sent boolean NOT NULL DEFAULT false,
 ADD COLUMN recipient_accept_sent boolean NOT NULL DEFAULT false;

-- 已确认邀请即占用账号，OAuth 失败不会释放；只有成员确认移出才解除占用。
CREATE VIEW tsw_target_workspace_occupancy AS
SELECT m.target_account_id,b.id AS batch_id,b.source_batch_name,b.sequence_no,
 binding.workspace_id,w.display_name AS workspace_name,'joined'::text AS state
FROM tsw_batch_memberships m JOIN tsw_batches b ON b.id=m.batch_id
JOIN tsw_mother_workspace_bindings binding ON binding.id=b.binding_id
JOIN tsw_workspaces w ON w.id=binding.workspace_id WHERE m.state='active'
UNION
SELECT t.target_account_id,b.id,b.source_batch_name,b.sequence_no,binding.workspace_id,w.display_name,
 CASE WHEN t.invitation_confirmed_at IS NOT NULL THEN 'invited' ELSE 'reserved' END
FROM tsw_operation_targets t JOIN tsw_operations op ON op.id=t.operation_id AND op.operation_type='join'
JOIN tsw_batches b ON b.id=op.batch_id JOIN tsw_mother_workspace_bindings binding ON binding.id=b.binding_id
JOIN tsw_workspaces w ON w.id=binding.workspace_id
WHERE t.target_account_id IS NOT NULL AND (
 t.invitation_confirmed_at IS NOT NULL OR t.status IN ('queued','running','invited')
 OR t.status IN ('blocked','unknown') AND t.platform_request_may_have_reached);

-- +goose Down
DROP VIEW tsw_target_workspace_occupancy;
ALTER TABLE tsw_operation_targets DROP COLUMN recipient_accept_sent,DROP COLUMN recipient_request_sent,DROP COLUMN membership_only;
