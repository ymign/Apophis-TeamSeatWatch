package task

import (
	"context"
	"strconv"
	"time"

	"github.com/xft0202/Apophis-TeamSeatWatch/internal/audit"
	"github.com/xft0202/Apophis-TeamSeatWatch/internal/platform"
)

func (s *Store) recordJoinProgress(ctx context.Context, item Task, target JoinTarget, key string, details audit.AccountProgressDetails) error {
	tx, err := s.pool.Begin(ctx)
	if err != nil {
		return err
	}
	defer tx.Rollback(ctx)
	if err = lockJoinTask(ctx, tx, item); err != nil {
		return err
	}
	if details.Stage == "recipient_login" && details.Status == "running" {
		if _, err = tx.Exec(ctx, `UPDATE tsw_operation_targets SET status='running',diagnostic_code='recipient_logging_in',updated_at=now(),version=version+1 WHERE id=$1`, item.OperationTargetID); err != nil {
			return err
		}
	}
	details.BatchID, details.TaskID, details.AttemptNo = target.BatchID, item.ID, item.AttemptNo
	if err = audit.WriteAccountProgress(ctx, tx, target.WorkspaceID, target.TargetID, item.CorrelationID, item.ID+":"+key+":"+strconv.Itoa(item.AttemptNo), details); err != nil {
		return err
	}
	return tx.Commit(ctx)
}

func (w *Worker) recordMembershipCheck(ctx context.Context, item Task, target JoinTarget, member platform.MembershipResult, started time.Time) error {
	status, code := "unknown", member.ErrorCode
	if member.Complete && (member.Present || !target.MembershipOnly && member.InvitationPresent) {
		status = "succeeded"
	}
	if !member.Complete && code == "" {
		code = "membership_unknown"
	}
	return w.Store.recordJoinProgress(ctx, item, target, "membership:"+strconv.FormatInt(started.UnixNano(), 10), audit.AccountProgressDetails{Stage: "membership_reconcile", Status: status, DiagnosticCode: platform.NormalizeDiagnostic(code), HTTPStatus: member.HTTPStatus, DurationMS: time.Since(started).Milliseconds(), MembershipComplete: &member.Complete, MemberPresent: &member.Present, InvitationPresent: &member.InvitationPresent})
}
