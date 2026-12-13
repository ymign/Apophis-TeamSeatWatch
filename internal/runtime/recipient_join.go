package runtime

import (
	"net/http"

	"github.com/google/uuid"
	"github.com/xft0202/Apophis-TeamSeatWatch/internal/audit"
	"github.com/xft0202/Apophis-TeamSeatWatch/internal/generated/ownerapi"
)

// 接受邀请仅授权网页账号加入已被邀请的空间，不启动 PKCE、OAuth 或卡密任务。
func (h *OwnerAuthHandler) AcceptBatchInvitations(w http.ResponseWriter, r *http.Request, batchID uuid.UUID, _ ownerapi.AcceptBatchInvitationsParams) {
	owner, ok := h.authenticated(w, r, true)
	if !ok {
		return
	}
	var input ownerapi.StartAccountLogin
	if !decodeJSON(w, r, &input) || !validLength(input.IdempotencyKey, 8, 64) || !validConcurrency(input.Concurrency) {
		writeProblem(w, r, 422, "invalid_accept_request", "Invalid Request", "请选择已确认邀请的账号", 0)
		return
	}
	tx, err := h.pool.Begin(r.Context())
	if err != nil {
		h.workspaceFailure(w, r, err)
		return
	}
	defer tx.Rollback(r.Context())
	var workspace uuid.UUID
	var status string
	err = tx.QueryRow(r.Context(), `SELECT binding.workspace_id,b.status FROM tsw_batches b JOIN tsw_mother_workspace_bindings binding ON binding.id=b.binding_id AND binding.status='active' AND binding.ended_at IS NULL WHERE b.id=$1 FOR UPDATE OF b`, batchID).Scan(&workspace, &status)
	if err != nil {
		h.workspaceFailure(w, r, err)
		return
	}
	if status != "joining" && status != "serving" {
		writeProblem(w, r, 409, "invitation_incomplete", "Invitation Required", "请先发送邀请", 0)
		return
	}
	var active bool
	err = tx.QueryRow(r.Context(), `SELECT EXISTS(SELECT 1 FROM tsw_tasks q JOIN tsw_operation_targets t ON t.id=q.operation_target_id JOIN tsw_operations op ON op.id=t.operation_id WHERE op.batch_id=$1 AND q.status IN ('queued','running','retry_wait'))`, batchID).Scan(&active)
	if err != nil {
		h.workspaceFailure(w, r, err)
		return
	}
	if active {
		writeProblem(w, r, 409, "acceptance_running", "Acceptance Running", "本轮正在处理，请等待完成", 0)
		return
	}
	if input.TargetAccountId != nil {
		var invited bool
		err = tx.QueryRow(r.Context(), `SELECT EXISTS(SELECT 1 FROM tsw_operations op JOIN tsw_operation_targets t ON t.operation_id=op.id WHERE op.batch_id=$1 AND op.operation_type='join' AND t.target_account_id=$2 AND t.invitation_confirmed_at IS NOT NULL AND t.membership_id IS NULL)`, batchID, input.TargetAccountId).Scan(&invited)
		if err != nil {
			h.workspaceFailure(w, r, err)
			return
		}
		if !invited {
			writeProblem(w, r, 422, "invalid_accept_target", "Invalid Target", "只能处理本轮已经收到邀请的子号", 0)
			return
		}
	}
	_, err = tx.Exec(r.Context(), `UPDATE tsw_batches SET login_task_concurrency=$2,updated_at=now(),version=version+1 WHERE id=$1`, batchID, selectedConcurrency(input.Concurrency))
	var queued int64
	if err == nil {
		command, e := tx.Exec(r.Context(), `INSERT INTO tsw_tasks(operation_target_id,workspace_id,target_account_id,task_type,dedupe_key,input_snapshot,correlation_id,max_attempts)
 SELECT t.id,$2::uuid,t.target_account_id,'join','accept-invitation:'||t.id||':'||$3,jsonb_build_object('operation_target_id',t.id,'workspace_id',$2::uuid,'target_account_id',t.target_account_id,'accept_only',true),$4,6
 FROM tsw_operations op JOIN tsw_operation_targets t ON t.operation_id=op.id
 WHERE op.batch_id=$1 AND op.operation_type='join' AND t.invitation_confirmed_at IS NOT NULL AND t.membership_id IS NULL
 AND ($5::uuid IS NULL OR t.target_account_id=$5) AND t.status IN ('invited','blocked','failed','unknown')
 AND NOT EXISTS(SELECT 1 FROM tsw_tasks q WHERE q.operation_target_id=t.id AND q.status IN ('queued','running','retry_wait'))
 ON CONFLICT(task_type,dedupe_key) DO NOTHING`, batchID, workspace, input.IdempotencyKey, correlation(r), input.TargetAccountId)
		err = e
		if e == nil {
			queued = command.RowsAffected()
		}
	}
	if err == nil && queued > 0 {
		_, err = tx.Exec(r.Context(), `UPDATE tsw_operation_targets t SET membership_only=true,status='queued',completed_at=NULL,diagnostic_code=NULL,updated_at=now(),version=t.version+1 FROM tsw_operations op WHERE op.id=t.operation_id AND op.batch_id=$1 AND EXISTS(SELECT 1 FROM tsw_tasks q WHERE q.operation_target_id=t.id AND q.dedupe_key='accept-invitation:'||t.id||':'||$2 AND q.status='queued')`, batchID, input.IdempotencyKey)
	}
	if err == nil && queued > 0 {
		_, err = audit.Write(r.Context(), tx, audit.Event{Type: audit.InvitationAcceptanceAuthorized, Actor: audit.ActorOwner, OwnerID: owner.OwnerID, RetentionScopeID: workspace.String(), EntityType: "batch", EntityID: batchID.String(), Outcome: audit.OutcomeSucceeded, CorrelationID: correlation(r), IdempotencyKey: batchID.String() + ":" + input.IdempotencyKey, Details: audit.BatchDetails{Result: "updated"}})
	}
	if err == nil {
		err = tx.Commit(r.Context())
	}
	if err != nil {
		h.workspaceFailure(w, r, err)
		return
	}
	writeJSON(w, 202, ownerapi.ProbeDeliveryResponse{BatchId: batchID, Queued: int(queued)})
}
