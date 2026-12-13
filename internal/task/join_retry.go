package task

import (
	"context"
	"strconv"
	"time"

	"github.com/jackc/pgx/v5"
	"github.com/xft0202/Apophis-TeamSeatWatch/internal/audit"
)

const joinConfirmationAttempts = 6

func joinRetryDelay(attempt int) time.Duration {
	delays := [...]time.Duration{2 * time.Second, 4 * time.Second, 8 * time.Second, 15 * time.Second, 30 * time.Second}
	if attempt < 1 {
		attempt = 1
	}
	if attempt > len(delays) {
		attempt = len(delays)
	}
	return delays[attempt-1]
}

// 仅在调用方已确认当前步骤未发送时重试；所有已发送阶段的标记保持不变。
func (s *Store) RetryUnsentJoin(ctx context.Context, item Task, target JoinTarget, diagnostic string, clearInvitationMarker bool) error {
	tx, err := s.pool.Begin(ctx)
	if err != nil {
		return err
	}
	defer tx.Rollback(ctx)
	if err = lockJoinTask(ctx, tx, item); err != nil {
		return err
	}
	if clearInvitationMarker {
		_, err = tx.Exec(ctx, `UPDATE tsw_operation_targets SET platform_request_may_have_reached=false,platform_request_stage=NULL,platform_request_started_at=NULL WHERE id=$1 AND invitation_confirmed_at IS NULL`, item.OperationTargetID)
	}
	if err == nil {
		_, err = tx.Exec(ctx, `UPDATE tsw_operation_targets SET status='queued',diagnostic_code=$2,completed_at=NULL,updated_at=now(),version=version+1 WHERE id=$1`, item.OperationTargetID, diagnostic)
	}
	if err == nil {
		_, err = tx.Exec(ctx, `UPDATE tsw_tasks SET status='retry_wait',available_at=now()+$3*interval '1 second',max_attempts=GREATEST(max_attempts,$4),lease_owner=NULL,lease_token=NULL,lease_expires_at=NULL,finished_at=NULL,updated_at=now(),version=version+1 WHERE id=$1 AND lease_token=$2`, item.ID, item.LeaseToken, joinRetryDelay(item.AttemptNo).Seconds(), joinConfirmationAttempts)
	}
	if err == nil {
		_, err = tx.Exec(ctx, `UPDATE tsw_operations SET workspace_mutation_lease_owner=NULL,workspace_mutation_lease_token=NULL,workspace_mutation_lease_expires_at=NULL WHERE id=$1 AND workspace_mutation_lease_token=$2`, target.OperationID, item.LeaseToken)
	}
	if err == nil {
		err = settleJoinAggregate(ctx, tx, target.OperationID, target.BatchID)
	}
	if err == nil {
		stage := "send_invitation"
		if target.MembershipOnly {
			stage = "accept_invitation"
		}
		next := time.Now().UTC().Add(joinRetryDelay(item.AttemptNo))
		err = audit.WriteAccountProgress(ctx, tx, target.WorkspaceID, target.TargetID, item.CorrelationID, item.ID+":retry:"+strconv.Itoa(item.AttemptNo), audit.AccountProgressDetails{BatchID: target.BatchID, TaskID: item.ID, Stage: stage, Status: "retry_wait", DiagnosticCode: diagnostic, AttemptNo: item.AttemptNo, NextRetryAt: &next})
	}
	if err != nil {
		return err
	}
	return tx.Commit(ctx)
}

func finishJoinRetryTx(ctx context.Context, tx pgx.Tx, item Task, target JoinTarget, diagnostic string, maxAttempts int) error {
	status, taskStatus := "queued", "retry_wait"
	if item.AttemptNo >= maxAttempts {
		status, taskStatus = "unknown", "failed"
		diagnostic = "reconciliation_attempts_exhausted"
	}
	if _, err := tx.Exec(ctx, `UPDATE tsw_operation_targets SET status=$2,outcome_code='platform_unknown',diagnostic_code=$3,completed_at=CASE WHEN $2='unknown' THEN now() ELSE NULL END,updated_at=now(),version=version+1 WHERE id=$1`, item.OperationTargetID, status, diagnostic); err != nil {
		return err
	}
	if err := settleJoinAggregate(ctx, tx, target.OperationID, target.BatchID); err != nil {
		return err
	}
	_, err := tx.Exec(ctx, `UPDATE tsw_tasks SET status=$3,available_at=now()+$4*interval '1 second',lease_owner=NULL,lease_token=NULL,lease_expires_at=NULL,finished_at=CASE WHEN $3='failed' THEN now() ELSE NULL END,updated_at=now(),version=version+1 WHERE id=$1 AND lease_token=$2`, item.ID, item.LeaseToken, taskStatus, joinRetryDelay(item.AttemptNo).Seconds())
	return err
}
