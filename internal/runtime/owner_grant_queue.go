package runtime

import (
	"context"
	"fmt"
	"github.com/google/uuid"
	"github.com/xft0202/Apophis-TeamSeatWatch/internal/audit"
	"github.com/xft0202/Apophis-TeamSeatWatch/internal/generated/ownerapi"
	"net/http"
)

func (h *OwnerAuthHandler) recordOwnerGrantQueueIssue(ctx context.Context, code string) error {
	tx, err := h.pool.Begin(ctx)
	if err != nil {
		return err
	}
	defer tx.Rollback(ctx)
	// 越过平台写入边界的项目仍在核对结果，不能将其描述为请求尚未发送。
	rows, err := tx.Query(ctx, `UPDATE tsw_workspace_owner_grant_items i SET diagnostic_code=CASE WHEN i.may_have_effect THEN 'owner_grant_verifying' ELSE $1 END,updated_at=now() FROM tsw_workspace_owner_grants g WHERE g.id=i.grant_id AND g.status='running' AND i.status='queued' AND i.next_attempt_at<=now() AND i.diagnostic_code IS DISTINCT FROM CASE WHEN i.may_have_effect THEN 'owner_grant_verifying' ELSE $1 END RETURNING i.id,i.target_account_id,g.batch_id,g.workspace_id,g.id,i.verification_attempts,i.may_have_effect,i.diagnostic_code`, code)
	if err != nil {
		return err
	}
	type waiting struct {
		id, target, batch, workspace, grant uuid.UUID
		attempt                             int
		may                                 bool
		code                                string
	}
	items := []waiting{}
	for rows.Next() {
		var item waiting
		if err = rows.Scan(&item.id, &item.target, &item.batch, &item.workspace, &item.grant, &item.attempt, &item.may, &item.code); err != nil {
			break
		}
		items = append(items, item)
	}
	if err == nil {
		err = rows.Err()
	}
	rows.Close()
	if err != nil {
		return err
	}
	for _, item := range items {
		err = audit.WriteAccountProgress(ctx, tx, item.workspace.String(), item.target.String(), "owner-grant:"+item.grant.String(), fmt.Sprintf("%s:queue:%s:%d", item.id, item.code, item.attempt), audit.AccountProgressDetails{BatchID: item.batch.String(), TaskID: item.id.String(), Stage: "owner_grant", Status: "queued", DiagnosticCode: item.code, AttemptNo: item.attempt + 1, RequestMayHaveEffect: item.may})
		if err != nil {
			return err
		}
	}
	return tx.Commit(ctx)
}

func (h *OwnerAuthHandler) CancelPendingBatchOwnerGrants(w http.ResponseWriter, r *http.Request, batchID uuid.UUID, _ ownerapi.CancelPendingBatchOwnerGrantsParams) {
	owner, ok := h.authenticated(w, r, true)
	if !ok {
		return
	}
	var input ownerapi.CancelPendingBatchOwnerGrantsJSONRequestBody
	if !decodeJSON(w, r, &input) || !input.Confirmed {
		writeProblem(w, r, 422, "confirmation_required", "Confirmation Required", "请确认取消未发送的授权", 0)
		return
	}
	tx, err := h.pool.Begin(r.Context())
	if err != nil {
		h.workspaceFailure(w, r, err)
		return
	}
	defer tx.Rollback(r.Context())
	locked, err := tx.Query(r.Context(), `SELECT id FROM tsw_workspace_owner_grants WHERE batch_id=$1 AND owner_id=$2 AND status='running' ORDER BY id FOR UPDATE`, batchID, owner.OwnerID)
	if err != nil {
		h.workspaceFailure(w, r, err)
		return
	}
	for locked.Next() {
	}
	err = locked.Err()
	locked.Close()
	if err != nil {
		h.workspaceFailure(w, r, err)
		return
	}
	rows, err := tx.Query(r.Context(), `UPDATE tsw_workspace_owner_grant_items i SET status='failed',diagnostic_code='owner_grant_cancelled',updated_at=now() FROM tsw_workspace_owner_grants g WHERE g.id=i.grant_id AND g.batch_id=$1 AND g.owner_id=$2 AND g.status='running' AND i.status='queued' AND NOT i.may_have_effect RETURNING i.id,i.target_account_id,g.workspace_id,g.id`, batchID, owner.OwnerID)
	if err != nil {
		h.workspaceFailure(w, r, err)
		return
	}
	type cancelled struct{ id, target, workspace, grant uuid.UUID }
	items := []cancelled{}
	for rows.Next() {
		var item cancelled
		if err = rows.Scan(&item.id, &item.target, &item.workspace, &item.grant); err != nil {
			break
		}
		items = append(items, item)
	}
	if err == nil {
		err = rows.Err()
	}
	rows.Close()
	for _, item := range items {
		if err != nil {
			break
		}
		_, err = audit.Write(r.Context(), tx, audit.Event{Type: audit.WorkspaceOwnerGrantSettled, Actor: audit.ActorSystem, RetentionScopeID: item.workspace.String(), EntityType: "target_account", EntityID: item.target.String(), Outcome: audit.OutcomeFailed, CorrelationID: "owner-grant:" + item.grant.String(), IdempotencyKey: item.id.String() + ":cancelled", Details: audit.OwnerGrantDetails{Result: "failed", Count: 1, DiagnosticCode: "owner_grant_cancelled"}})
	}
	if err == nil {
		_, err = tx.Exec(r.Context(), `UPDATE tsw_workspace_owner_grants g SET status='partial',completed_at=now() WHERE g.batch_id=$1 AND g.owner_id=$2 AND g.status='running' AND NOT EXISTS(SELECT 1 FROM tsw_workspace_owner_grant_items i WHERE i.grant_id=g.id AND i.status IN('queued','running'))`, batchID, owner.OwnerID)
	}
	if err == nil {
		err = tx.Commit(r.Context())
	}
	if err != nil {
		h.workspaceFailure(w, r, err)
		return
	}
	writeJSON(w, 200, struct {
		Cancelled int `json:"cancelled"`
	}{len(items)})
}
