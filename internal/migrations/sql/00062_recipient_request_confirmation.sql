-- +goose Up
-- 明确记录申请加入的成功回执，崩溃后可继续尚未发送的接受步骤。
ALTER TABLE tsw_operation_targets
 ADD COLUMN recipient_request_confirmed boolean NOT NULL DEFAULT false,
 ADD COLUMN recipient_subject_id text CHECK (length(recipient_subject_id) BETWEEN 1 AND 255);
ALTER TABLE tsw_operation_targets ADD CONSTRAINT tsw_recipient_request_confirmed_ck
 CHECK (NOT recipient_request_confirmed OR recipient_request_sent);

-- +goose StatementBegin
CREATE OR REPLACE FUNCTION tsw_assign_task_concurrency() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 IF NEW.operation_target_id IS NOT NULL THEN
  SELECT CASE
    WHEN NEW.task_type='join_reconcile' THEN 'join-confirm:'||op.workspace_id::text
    WHEN t.membership_only OR NEW.input_snapshot->>'accept_only'='true' THEN 'accept:'||b.id::text
    WHEN b.login_started_at IS NULL THEN 'invite:'||op.workspace_id::text
    ELSE 'login:'||b.id::text END,
   CASE
    WHEN NEW.task_type='join_reconcile' THEN 2
    WHEN t.membership_only OR NEW.input_snapshot->>'accept_only'='true' THEN LEAST(b.login_task_concurrency,3)
    WHEN b.login_started_at IS NULL THEN 1
    ELSE b.login_task_concurrency END
  INTO NEW.concurrency_key,NEW.concurrency_limit
  FROM tsw_operation_targets t JOIN tsw_operations op ON op.id=t.operation_id JOIN tsw_batches b ON b.id=op.batch_id WHERE t.id=NEW.operation_target_id;
 ELSIF NEW.membership_id IS NOT NULL AND NEW.task_type IN ('oauth_generate','oauth_probe','oauth_reclaim') THEN
  SELECT 'login:'||b.id::text,b.login_task_concurrency INTO NEW.concurrency_key,NEW.concurrency_limit
  FROM tsw_batch_memberships m JOIN tsw_batches b ON b.id=m.batch_id WHERE m.id=NEW.membership_id;
 END IF;
 NEW.concurrency_key:=COALESCE(NEW.concurrency_key,'');
 NEW.concurrency_limit:=COALESCE(NEW.concurrency_limit,1);
 RETURN NEW;
END;
$$;
-- +goose StatementEnd

-- +goose Down
-- +goose StatementBegin
CREATE OR REPLACE FUNCTION tsw_assign_task_concurrency() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 IF NEW.operation_target_id IS NOT NULL THEN
  SELECT CASE WHEN b.login_started_at IS NULL THEN 'operation:'||op.id::text ELSE 'login:'||b.id::text END,
   CASE WHEN b.login_started_at IS NULL THEN op.task_concurrency ELSE b.login_task_concurrency END
  INTO NEW.concurrency_key,NEW.concurrency_limit
  FROM tsw_operation_targets t JOIN tsw_operations op ON op.id=t.operation_id JOIN tsw_batches b ON b.id=op.batch_id WHERE t.id=NEW.operation_target_id;
 ELSIF NEW.membership_id IS NOT NULL AND NEW.task_type IN ('oauth_generate','oauth_probe','oauth_reclaim') THEN
  SELECT 'login:'||b.id::text,b.login_task_concurrency INTO NEW.concurrency_key,NEW.concurrency_limit
  FROM tsw_batch_memberships m JOIN tsw_batches b ON b.id=m.batch_id WHERE m.id=NEW.membership_id;
 END IF;
 NEW.concurrency_key:=COALESCE(NEW.concurrency_key,'');
 NEW.concurrency_limit:=COALESCE(NEW.concurrency_limit,1);
 RETURN NEW;
END;
$$;
-- +goose StatementEnd
ALTER TABLE tsw_operation_targets DROP CONSTRAINT tsw_recipient_request_confirmed_ck;
ALTER TABLE tsw_operation_targets DROP COLUMN recipient_request_confirmed,DROP COLUMN recipient_subject_id;
