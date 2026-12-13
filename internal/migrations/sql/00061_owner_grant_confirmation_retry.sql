-- +goose Up
-- 平台角色变更可能延迟出现在成员列表中；只读核对的进度和下次执行时间需跨重启保存。
ALTER TABLE tsw_workspace_owner_grant_items
 ADD COLUMN verification_attempts integer NOT NULL DEFAULT 0 CHECK (verification_attempts >= 0),
 ADD COLUMN next_attempt_at timestamptz NOT NULL DEFAULT now();

CREATE INDEX tsw_owner_grant_due ON tsw_workspace_owner_grant_items(next_attempt_at)
 WHERE status='queued';

-- +goose Down
DROP INDEX tsw_owner_grant_due;
ALTER TABLE tsw_workspace_owner_grant_items
 DROP COLUMN next_attempt_at,
 DROP COLUMN verification_attempts;
