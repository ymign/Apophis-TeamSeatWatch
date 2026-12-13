package runtime

import (
	"context"
	"fmt"

	"github.com/jackc/pgx/v5"
	"github.com/xft0202/Apophis-TeamSeatWatch/internal/generated/ownerapi"
)

type joinScopeReader interface {
	QueryRow(context.Context, string, ...any) pgx.Row
}

// Independent batches share a workspace. Only the selected account's existing
// membership or unresolved invitation can conflict with a new authorization.
func joinAccountConflict(ctx context.Context, query joinScopeReader, batch ownerapi.Batch) (string, int, error) {
	var original string
	var count int
	err := query.QueryRow(ctx, `WITH conflicts AS (SELECT occupied.batch_id,chosen.target_account_id
 FROM tsw_batch_targets chosen JOIN tsw_target_workspace_occupancy occupied ON occupied.target_account_id=chosen.target_account_id AND occupied.batch_id<>chosen.batch_id
 WHERE chosen.batch_id=$1) SELECT COALESCE((SELECT batch_id::text FROM conflicts ORDER BY batch_id LIMIT 1),''),count(DISTINCT target_account_id) FROM conflicts`, batch.Id).Scan(&original, &count)
	return original, count, err
}

func joinAccountConflictMessage(count int) string {
	return fmt.Sprintf("所选账号中有 %d 个已被邀请、已入群或正在其他操作中，不能重复邀请到其他空间或批次", count)
}
