package runtime

import (
	"context"
	"github.com/xft0202/Apophis-TeamSeatWatch/internal/audit"
	"github.com/xft0202/Apophis-TeamSeatWatch/internal/platform"
	"time"
)

func (h *OwnerAuthHandler) recordOwnerGrantReceipt(ctx context.Context, item ownerGrantItem, receipt platform.OwnerRoleMutation, duration time.Duration) error {
	tx, err := h.pool.Begin(ctx)
	if err != nil {
		return err
	}
	defer tx.Rollback(ctx)
	var valid bool
	if err = tx.QueryRow(ctx, `SELECT EXISTS(SELECT 1 FROM tsw_workspace_owner_grant_items WHERE id=$1 AND lease_token=$2 AND status='running' AND lease_expires_at>now())`, item.id, item.token).Scan(&valid); err != nil {
		return err
	}
	if !valid {
		return errOwnerGrantSync
	}
	status := "unknown"
	if receipt.Accepted {
		status = "running"
	} else if !receipt.MayHaveEffect {
		status = "failed"
	}
	err = audit.WriteAccountProgress(ctx, tx, item.workspace.String(), item.target.String(), "owner-grant:"+item.grant.String(), item.id.String()+":role-request", audit.AccountProgressDetails{BatchID: item.batch.String(), TaskID: item.id.String(), Stage: "owner_grant", Status: status, DiagnosticCode: receipt.DiagnosticCode, HTTPStatus: receipt.HTTPStatus, AttemptNo: item.verificationAttempts + 1, DurationMS: duration.Milliseconds(), RequestSent: receipt.HTTPStatus > 0 || receipt.MayHaveEffect, RequestMayHaveEffect: receipt.MayHaveEffect})
	if err != nil {
		return err
	}
	return tx.Commit(ctx)
}
