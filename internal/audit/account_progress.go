package audit

import (
	"context"
	"time"

	"github.com/google/uuid"
	"github.com/jackc/pgx/v5"
)

// 每条记录对应一次阶段调用或重试安排，只接受排查所需的固定字段。
type AccountProgressDetails struct {
	BatchID              string     `json:"batch_id"`
	TaskID               string     `json:"task_id"`
	Stage                string     `json:"stage"`
	Status               string     `json:"status"`
	DiagnosticCode       string     `json:"diagnostic_code,omitempty"`
	HTTPStatus           int        `json:"http_status,omitempty"`
	AttemptNo            int        `json:"attempt_no"`
	DurationMS           int64      `json:"duration_ms,omitempty"`
	NextRetryAt          *time.Time `json:"next_retry_at,omitempty"`
	RequestSent          bool       `json:"request_sent"`
	RequestMayHaveEffect bool       `json:"request_may_have_effect"`
	MembershipComplete   *bool      `json:"membership_complete,omitempty"`
	MemberPresent        *bool      `json:"member_present,omitempty"`
	InvitationPresent    *bool      `json:"invitation_present,omitempty"`
}

func (AccountProgressDetails) auditDetails() {}

func validAccountProgress(d AccountProgressDetails) bool {
	if id, err := uuid.Parse(d.BatchID); err != nil || id == uuid.Nil {
		return false
	}
	if id, err := uuid.Parse(d.TaskID); err != nil || id == uuid.Nil {
		return false
	}
	if d.AttemptNo < 1 || d.AttemptNo > 1000 || d.DurationMS < 0 || d.HTTPStatus < 0 || d.HTTPStatus > 599 || len(d.DiagnosticCode) > 128 {
		return false
	}
	switch d.Stage {
	case "send_invitation", "recipient_login", "request_join", "accept_join", "accept_invitation", "membership_reconcile", "owner_grant", "owner_grant_reconcile":
	default:
		return false
	}
	switch d.Status {
	case "queued", "running", "succeeded", "retry_wait", "failed", "unknown":
		return true
	}
	return false
}

func WriteAccountProgress(ctx context.Context, tx pgx.Tx, workspaceID, accountID, correlationID, key string, details AccountProgressDetails) error {
	outcome := OutcomeSucceeded
	if details.Status == "failed" {
		outcome = OutcomeFailed
	}
	_, err := Write(ctx, tx, Event{Type: AccountOperationProgress, Actor: ActorSystem, RetentionScopeID: workspaceID, EntityType: "target_account", EntityID: accountID, Outcome: outcome, CorrelationID: correlationID, IdempotencyKey: key, Details: details})
	return err
}
