package runtime

import (
	"context"
	"errors"

	"github.com/google/uuid"
	"github.com/jackc/pgx/v5"
	"github.com/xft0202/Apophis-TeamSeatWatch/internal/generated/ownerapi"
)

var errTargetOccupied = errors.New("target already invited or joined")

func (h *OwnerAuthHandler) loadTargetOccupancy(ctx context.Context, items []ownerapi.TargetAccount) error {
	ids := make([]uuid.UUID, 0, len(items))
	byID := map[uuid.UUID]*ownerapi.TargetAccount{}
	for i := range items {
		ids = append(ids, items[i].Id)
		items[i].WorkspaceAssignments = &[]ownerapi.TargetWorkspaceAssignment{}
		available := items[i].Status == "active"
		items[i].CanInvite = &available
		byID[items[i].Id] = &items[i]
	}
	if len(ids) == 0 {
		return nil
	}
	rows, err := h.pool.Query(ctx, `SELECT target_account_id,workspace_id,workspace_name,batch_id,COALESCE(source_batch_name,'第 '||sequence_no||' 批'),state FROM tsw_target_workspace_occupancy WHERE target_account_id=ANY($1) ORDER BY target_account_id,workspace_id,batch_id`, ids)
	if err != nil {
		return err
	}
	defer rows.Close()
	for rows.Next() {
		var id uuid.UUID
		var assignment ownerapi.TargetWorkspaceAssignment
		if err = rows.Scan(&id, &assignment.WorkspaceId, &assignment.WorkspaceName, &assignment.BatchId, &assignment.BatchName, &assignment.State); err != nil {
			return err
		}
		item := byID[id]
		*item.CanInvite = false
		*item.WorkspaceAssignments = append(*item.WorkspaceAssignments, assignment)
	}
	return rows.Err()
}

// 调用方先锁定账号行，再检查全空间占用；两次并发邀请不能各自占用同一个子号。
func checkTargetOccupancy(ctx context.Context, tx pgx.Tx, ids []uuid.UUID, ownBatch *uuid.UUID) error {
	var occupied bool
	err := tx.QueryRow(ctx, `SELECT EXISTS(SELECT 1 FROM tsw_target_workspace_occupancy WHERE target_account_id=ANY($1) AND ($2::uuid IS NULL OR batch_id<>$2))`, ids, ownBatch).Scan(&occupied)
	if err != nil {
		return err
	}
	if occupied {
		return errTargetOccupied
	}
	return nil
}
