package task

import (
	"context"
	"errors"
	"net/http"
	"strings"
	"time"

	"github.com/google/uuid"
	"github.com/xft0202/Apophis-TeamSeatWatch/internal/accountsession"
	"github.com/xft0202/Apophis-TeamSeatWatch/internal/audit"
	"github.com/xft0202/Apophis-TeamSeatWatch/internal/egress"
	"github.com/xft0202/Apophis-TeamSeatWatch/internal/platform"
)

func (s *Store) markRecipientStage(ctx context.Context, item Task, stage, subject string) error {
	column := "recipient_request_sent"
	diagnostic := "recipient_requesting_join"
	if stage == "accept_join" {
		column = "recipient_accept_sent"
		diagnostic = "recipient_accepting_invitation"
	} else if stage != "request_join" {
		return errors.New("invalid recipient stage")
	}
	tx, err := s.pool.Begin(ctx)
	if err != nil {
		return err
	}
	defer tx.Rollback(ctx)
	if err = lockJoinTask(ctx, tx, item); err != nil {
		return err
	}
	command, err := tx.Exec(ctx, `UPDATE tsw_operation_targets SET `+column+`=true,diagnostic_code=$3,recipient_subject_id=COALESCE(recipient_subject_id,$2),updated_at=now(),version=version+1 WHERE id=$1 AND membership_only AND invitation_confirmed_at IS NOT NULL AND (recipient_subject_id IS NULL OR recipient_subject_id=$2) AND NOT `+column, item.OperationTargetID, subject, diagnostic)
	if err != nil {
		return err
	}
	if command.RowsAffected() != 1 {
		return ErrLeaseLost
	}
	return tx.Commit(ctx)
}

// 只有适配器明确回报未发送时，才撤销当前步骤的预写标记。
func (s *Store) clearUnsentRecipientStage(ctx context.Context, item Task, stage string) error {
	assignment := "recipient_request_sent=false,recipient_request_confirmed=false"
	if stage == "accept_join" {
		assignment = "recipient_accept_sent=false"
	} else if stage != "request_join" {
		return errors.New("invalid recipient stage")
	}
	tx, err := s.pool.Begin(ctx)
	if err != nil {
		return err
	}
	defer tx.Rollback(ctx)
	if err = lockJoinTask(ctx, tx, item); err != nil {
		return err
	}
	if _, err = tx.Exec(ctx, `UPDATE tsw_operation_targets SET `+assignment+`,updated_at=now(),version=version+1 WHERE id=$1`, item.OperationTargetID); err != nil {
		return err
	}
	return tx.Commit(ctx)
}

// 网页登录与邀请接受不会进入 Codex 授权页，完成后只由母号回读成员身份。
func (w *Worker) runInvitationAcceptance(ctx context.Context, item Task, lease *egress.Lease, target JoinTarget) error {
	ctx, stop, err := w.keepTaskLease(ctx, item, 3*time.Minute)
	if err != nil {
		return err
	}
	defer stop()
	finish := func(status, code string) error {
		return w.finishJoin(ctx, item, target, status, code, code, "accept_invitation", nil)
	}
	confirm := func() error {
		return w.Store.FinishJoin(ctx, item, target, "unknown", "invitation_accept_unconfirmed", "invitation_accept_confirming", "accept_invitation", nil)
	}
	joiner, err := w.Joiner(ctx, lease.Client(), target)
	if err != nil {
		return finish("blocked", "workspace_authority_changed")
	}
	checkStarted := time.Now()
	member, err := joiner.VerifyMembership(ctx, target.PlatformWorkspace, target.TargetIdentifier, target.PlatformSubjectID)
	if logErr := w.recordMembershipCheck(ctx, item, target, member, checkStarted); logErr != nil {
		return logErr
	}
	if err != nil || !member.Complete {
		if item.AttemptNo < joinConfirmationAttempts && !target.RecipientAcceptSent && (!target.RecipientRequestSent || target.RecipientRequestConfirmed) {
			return w.Store.RetryUnsentJoin(ctx, item, target, "invitation_accept_confirming", false)
		}
		if target.RecipientAcceptSent || target.RecipientRequestSent {
			return confirm()
		}
		return finish("blocked", "membership_unknown")
	}
	if member.Present && member.SeatType == target.SeatType {
		return w.Store.FinishJoin(ctx, item, target, "succeeded", "member_confirmed", "", "accept_invitation", &member)
	}
	if target.RecipientAcceptSent || target.RecipientRequestSent && !target.RecipientRequestConfirmed {
		return confirm()
	}
	if member.Present || member.InvitationPresent && member.InvitationSeatType != target.SeatType {
		return finish("blocked", "seat_type_mismatch")
	}
	if !member.InvitationPresent {
		if item.AttemptNo < joinConfirmationAttempts {
			return w.Store.RetryUnsentJoin(ctx, item, target, "invitation_accept_confirming", false)
		}
		return finish("blocked", "invitation_unconfirmed")
	}
	sessions := accountsession.Store{Pool: w.Store.pool, KeyRing: w.Store.keyRing}
	refresher := platform.PersonalWebRefresher{Client: func(context.Context) (*http.Client, func(), error) { return lease.Client(), nil, nil }}
	loginStarted := time.Now()
	if err := w.Store.recordJoinProgress(ctx, item, target, "recipient-login-start", audit.AccountProgressDetails{Stage: "recipient_login", Status: "running", DiagnosticCode: "recipient_logging_in"}); err != nil {
		return err
	}
	personal, err := sessions.Ensure(ctx, uuid.MustParse(target.TargetID), refresher, false, nil)
	failureCode, transient := recipientLoginFailure(personal, err)
	loginState, loginCode, loginHTTP := "succeeded", "", 0
	if err != nil || personal.Status != "ready" {
		loginState, loginCode = "failed", failureCode
	}
	if personal.Failure != nil {
		loginCode, loginHTTP = personal.Failure.Code, personal.Failure.HTTPStatus
	}
	if logErr := w.Store.recordJoinProgress(ctx, item, target, "recipient-login", audit.AccountProgressDetails{Stage: "recipient_login", Status: loginState, DiagnosticCode: loginCode, HTTPStatus: loginHTTP, DurationMS: time.Since(loginStarted).Milliseconds()}); logErr != nil {
		return logErr
	}
	if err != nil || personal.Status != "ready" {
		if errors.Is(err, context.DeadlineExceeded) || personal.Failure != nil && (personal.Failure.Code == "network_timeout" || personal.Failure.Code == "network_error") {
			lease.Backoff(time.Minute)
			if nodeID, parseErr := uuid.Parse(lease.Candidate().ID); parseErr == nil && lease.Mode() == egress.ModeRequired {
				_, _ = w.Store.pool.Exec(ctx, `UPDATE tsw_proxy_pool_nodes SET state='pending',failure_reason='proxy_connection_failed',checked_at=now() WHERE id=$1 AND NOT retired`, nodeID)
			}
		}
		if transient && item.AttemptNo < 3 {
			return w.Store.RetryUnsentJoin(ctx, item, target, "recipient_login_retrying", false)
		}
		return finish("blocked", failureCode)
	}
	identity, err := platform.PersonalSessionIdentity(personal.Session)
	if err != nil || !strings.EqualFold(identity.Identifier, target.TargetIdentifier) || target.PlatformSubjectID != "" && target.PlatformSubjectID != identity.SubjectID {
		return finish("blocked", "recipient_identity_mismatch")
	}
	target.PlatformSubjectID = identity.SubjectID
	var acceptor platform.RotationCandidateJoiner
	if w.RecipientJoiner != nil {
		acceptor = w.RecipientJoiner(lease.Client())
	} else {
		acceptor = platform.OfficialRotationCandidateJoiner{Client: func(context.Context) (*http.Client, func(), error) { return lease.Client(), nil, nil }}
	}
	for _, stage := range []string{"request_join", "accept_join"} {
		if stage == "request_join" && target.RecipientRequestConfirmed {
			continue
		}
		if err = lease.Remeasure(ctx); err != nil {
			return finish("blocked", "proxy_egress_drift")
		}
		if err = w.Store.Renew(ctx, item.ID, item.LeaseToken, w.leaseDuration()); err != nil {
			return err
		}
		if err = w.Store.markRecipientStage(ctx, item, stage, identity.SubjectID); err != nil {
			return err
		}
		var result platform.JoinAttemptResult
		stageStarted := time.Now()
		if stage == "request_join" {
			result, err = acceptor.RequestCandidateJoin(ctx, personal.Session, target.PlatformWorkspace)
		} else {
			result, err = acceptor.AcceptCandidateJoin(ctx, personal.Session, target.PlatformWorkspace)
		}
		if recordErr := w.recordJoinStage(ctx, item, stage, result, err, time.Since(stageStarted)); recordErr != nil {
			return recordErr
		}
		if err != nil || !result.Success {
			if err != nil && !result.RequestSent && !result.RequestMayHaveEffect {
				if clearErr := w.Store.clearUnsentRecipientStage(ctx, item, stage); clearErr != nil {
					return clearErr
				}
				if item.AttemptNo < joinConfirmationAttempts {
					return w.Store.RetryUnsentJoin(ctx, item, target, "invitation_retrying", false)
				}
				return finish("blocked", "invitation_accept_unsent")
			}
			// 某些平台响应虽失败但已加入，先回读事实，不能再次发送请求。
			checkStarted = time.Now()
			verified, readErr := joiner.VerifyMembership(ctx, target.PlatformWorkspace, target.TargetIdentifier, identity.SubjectID)
			if logErr := w.recordMembershipCheck(ctx, item, target, verified, checkStarted); logErr != nil {
				return logErr
			}
			if readErr == nil && verified.Complete && verified.Present && verified.SeatType == target.SeatType {
				return w.Store.FinishJoin(ctx, item, target, "succeeded", "member_confirmed", "", "accept_invitation", &verified)
			}
			if err == nil && result.HTTPStatus >= 400 && result.HTTPStatus < 500 && result.HTTPStatus != 408 && result.HTTPStatus != 409 && result.HTTPStatus != 429 {
				return finish("blocked", "invitation_accept_rejected")
			}
			return confirm()
		}
	}
	// 先核对一次，其余核对交给持久队列，等待期间释放网络并发额度。
	{
		checkStarted = time.Now()
		member, err = joiner.VerifyMembership(ctx, target.PlatformWorkspace, target.TargetIdentifier, identity.SubjectID)
		if logErr := w.recordMembershipCheck(ctx, item, target, member, checkStarted); logErr != nil {
			return logErr
		}
		if err == nil && member.Complete && member.Present && member.SeatType == target.SeatType && member.PlatformMemberID == identity.SubjectID {
			if err = lease.Remeasure(ctx); err != nil {
				return finish("unknown", "proxy_egress_drift")
			}
			return w.Store.FinishJoin(ctx, item, target, "succeeded", "member_confirmed", "", "accept_invitation", &member)
		}
	}
	return confirm()
}

func recipientLoginFailure(personal accountsession.Result, err error) (string, bool) {
	switch personal.Status {
	case "invalid_login":
		return "recipient_login_invalid_credentials", false
	case "missing_credentials":
		return "recipient_login_missing_credentials", false
	case "verifying":
		return "recipient_login_retrying", true
	}
	if errors.Is(err, context.DeadlineExceeded) {
		return "recipient_login_timeout", true
	}
	if personal.Failure != nil {
		switch personal.Failure.Code {
		case "network_timeout":
			return "recipient_login_timeout", true
		case "platform_browser_challenge":
			return "recipient_login_browser_challenge", true
		case "network_error", "platform_unavailable", "platform_rate_limited", "login_request_failed":
			return "recipient_login_failed", true
		}
	}
	return "recipient_login_failed", personal.Status == "refresh_failed" && personal.Failure == nil
}
