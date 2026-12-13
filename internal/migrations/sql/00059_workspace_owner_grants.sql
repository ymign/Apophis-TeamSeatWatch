-- +goose Up
-- 仅保存用户明确发起的所有者授权；子号是否入群和远端角色仍以实时成员列表为准。
CREATE TABLE tsw_workspace_owner_grants (
 id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
 owner_id uuid NOT NULL REFERENCES tsw_owners(id) ON DELETE RESTRICT,
 owner_auth_version bigint NOT NULL,
 batch_id uuid NOT NULL REFERENCES tsw_batches(id) ON DELETE CASCADE,
 binding_id uuid NOT NULL REFERENCES tsw_mother_workspace_bindings(id) ON DELETE RESTRICT,
 workspace_id uuid NOT NULL REFERENCES tsw_workspaces(id) ON DELETE RESTRICT,
 mother_account_id uuid NOT NULL REFERENCES tsw_mother_accounts(id) ON DELETE RESTRICT,
 request_id text NOT NULL CHECK (length(request_id) BETWEEN 8 AND 64),
 request_hash bytea NOT NULL,
 verification_id bigint NOT NULL,
 status text NOT NULL DEFAULT 'running' CHECK (status IN ('running','completed','partial')),
 created_at timestamptz NOT NULL DEFAULT now(),
 completed_at timestamptz,
 UNIQUE(owner_id,request_id)
);
CREATE UNIQUE INDEX tsw_owner_grant_active_workspace ON tsw_workspace_owner_grants(workspace_id) WHERE status='running';
CREATE TABLE tsw_workspace_owner_grant_items (
 id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
 grant_id uuid NOT NULL REFERENCES tsw_workspace_owner_grants(id) ON DELETE CASCADE,
 target_account_id uuid NOT NULL REFERENCES tsw_target_accounts(id) ON DELETE RESTRICT,
 platform_member_id text NOT NULL CHECK (length(platform_member_id) BETWEEN 1 AND 255),
 status text NOT NULL DEFAULT 'queued' CHECK (status IN ('queued','running','succeeded','already_owner','failed','unknown')),
 diagnostic_code text,
 may_have_effect boolean NOT NULL DEFAULT false,
 lease_token uuid,
 lease_expires_at timestamptz,
 observed_at timestamptz,
 updated_at timestamptz NOT NULL DEFAULT now(),
 UNIQUE(grant_id,target_account_id)
);
CREATE INDEX tsw_owner_grant_queue ON tsw_workspace_owner_grant_items(status,updated_at);
REVOKE ALL ON tsw_workspace_owner_grants,tsw_workspace_owner_grant_items FROM PUBLIC;

-- +goose Down
DROP TABLE tsw_workspace_owner_grant_items;
DROP TABLE tsw_workspace_owner_grants;
