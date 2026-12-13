package runtime

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/json"
	"errors"
	"fmt"
	"log/slog"
	"net/http"
	"sort"
	"strings"
	"sync"
	"time"

	"github.com/google/uuid"
	"github.com/jackc/pgx/v5"
	"github.com/xft0202/Apophis-TeamSeatWatch/internal/audit"
	"github.com/xft0202/Apophis-TeamSeatWatch/internal/egress"
	"github.com/xft0202/Apophis-TeamSeatWatch/internal/generated/ownerapi"
	"github.com/xft0202/Apophis-TeamSeatWatch/internal/platform"
)

var errOwnerGrantSync = errors.New("owner grant needs current workspace facts")

func (h *OwnerAuthHandler) GetBatchMemberOwnership(w http.ResponseWriter, r *http.Request, batchID uuid.UUID) {
	if _, ok := h.authenticated(w, r, false); !ok {
		return
	}
	tx, err := h.pool.BeginTx(r.Context(), pgx.TxOptions{IsoLevel: pgx.RepeatableRead, AccessMode: pgx.ReadOnly})
	if err != nil {
		h.workspaceFailure(w, r, err)
		return
	}
	defer tx.Rollback(r.Context())
	view, _, err := h.batchMemberOwnershipTx(r, tx, batchID)
	if err == nil {
		err = tx.Commit(r.Context())
	}
	if err != nil {
		h.ownerGrantError(w, r, err)
		return
	}
	writeJSON(w, http.StatusOK, view)
}

func (h *OwnerAuthHandler) ownerGrantError(w http.ResponseWriter, r *http.Request, err error) {
	if errors.Is(err, errOwnerGrantSync) || errors.Is(err, errWorkspaceTokenRequired) || errors.Is(err, pgx.ErrNoRows) {
		writeProblem(w, r, 409, "workspace_sync_required", "Workspace Sync Required", "请先同步当前母号的空间与成员信息", 0)
		return
	}
	h.workspaceFailure(w, r, err)
}

// 名单严格限制在本轮已选账号。已加入和所有者身份都来自母号的成员事实，独立于子号 OAuth。
func (h *OwnerAuthHandler) batchMemberOwnershipTx(r *http.Request, tx pgx.Tx, batchID uuid.UUID) (ownerapi.BatchMemberOwnership, ownerapi.Batch, error) {
	view := ownerapi.BatchMemberOwnership{BatchId: batchID, MotherRole: "unknown", Targets: []ownerapi.MemberOwnershipTarget{}}
	batch, err := batchByIDTx(r, tx, batchID.String())
	if err != nil {
		return view, batch, err
	}
	if batch.MotherAccountId == nil {
		return view, batch, errOwnerGrantSync
	}
	facts, verification, _, err := h.selectedWorkspaceSnapshotTx(r.Context(), tx, batch.WorkspaceId, *batch.MotherAccountId)
	if err != nil {
		return view, batch, err
	}
	if facts.Status != "verified" {
		return view, batch, errOwnerGrantSync
	}
	role, _, err := selectedWorkspaceMotherAuthority(r.Context(), tx, verification, *batch.MotherAccountId)
	if err != nil {
		return view, batch, err
	}
	view.MotherRole, view.VerificationId, view.ObservedAt = role, &verification, facts.ObservedAt
	view.CanGrant = role == "owner" && (batch.Status == "joining" || batch.Status == "serving")
	canAccept := (role == "owner" || role == "admin") && (batch.Status == "joining" || batch.Status == "serving")
	var batchBusy bool
	if err = tx.QueryRow(r.Context(), `SELECT EXISTS(SELECT 1 FROM tsw_tasks q JOIN tsw_operation_targets t ON t.id=q.operation_target_id JOIN tsw_operations op ON op.id=t.operation_id WHERE op.batch_id=$1 AND q.status IN ('queued','running','retry_wait'))`, batchID).Scan(&batchBusy); err != nil {
		return view, batch, err
	}
	canAccept = canAccept && !batchBusy
	view.CanAccept = &canAccept
	queuedGrants, runningGrants, cancellableGrants := 0, 0, 0
	view.QueuedGrantCount, view.RunningGrantCount, view.CancellableGrantCount = &queuedGrants, &runningGrants, &cancellableGrants
	accepting := 0
	view.AcceptanceActiveCount = &accepting
	rows, err := tx.Query(r.Context(), `SELECT account.id,account.identifier,account.status,
 COALESCE(entry.kind,''),COALESCE(entry.platform_member_id,''),COALESCE(entry.role,''),COALESCE(entry.status,''),
 (SELECT count(*) FROM tsw_workspace_verification_entries e WHERE e.verification_id=$2 AND e.identifier=account.identifier),
 COALESCE(granted.status,''),granted.diagnostic_code,granted.observed_at,granted.platform_member_id,
 EXISTS(SELECT 1 FROM tsw_operations op JOIN tsw_operation_targets t ON t.operation_id=op.id LEFT JOIN tsw_batch_memberships m ON m.id=t.membership_id WHERE op.batch_id=$1 AND op.operation_type='join' AND COALESCE(t.target_account_id,m.target_account_id)=account.id AND t.invitation_confirmed_at IS NOT NULL),
 membership.platform_member_id,membership.joined_at,COALESCE(accept_task.status,''),accept_task.diagnostic_code,granted.queued_at,granted.next_attempt_at,COALESCE(granted.may_have_effect,false)
 FROM tsw_batch_targets chosen JOIN tsw_target_accounts account ON account.id=chosen.target_account_id
 LEFT JOIN LATERAL (SELECT * FROM tsw_workspace_verification_entries e WHERE e.verification_id=$2 AND e.identifier=account.identifier ORDER BY (e.kind='member') DESC LIMIT 1) entry ON true
 LEFT JOIN LATERAL (SELECT item.*,grant_job.created_at AS queued_at FROM tsw_workspace_owner_grant_items item JOIN tsw_workspace_owner_grants grant_job ON grant_job.id=item.grant_id WHERE grant_job.batch_id=$1 AND item.target_account_id=account.id ORDER BY item.updated_at DESC,item.id DESC LIMIT 1) granted ON true
 LEFT JOIN tsw_batch_memberships membership ON membership.batch_id=$1 AND membership.target_account_id=account.id AND membership.state='active'
 LEFT JOIN LATERAL (SELECT q.status,t.diagnostic_code FROM tsw_operations op JOIN tsw_operation_targets t ON t.operation_id=op.id JOIN tsw_tasks q ON q.operation_target_id=t.id LEFT JOIN tsw_batch_memberships tasks_member ON tasks_member.id=t.membership_id WHERE op.batch_id=$1 AND COALESCE(t.target_account_id,tasks_member.target_account_id)=account.id AND t.membership_only AND (q.input_snapshot->>'accept_only'='true' OR q.task_type='join_reconcile') ORDER BY q.created_at DESC LIMIT 1) accept_task ON true
 WHERE chosen.batch_id=$1 ORDER BY chosen.ordinal`, batchID, verification)
	if err != nil {
		return view, batch, err
	}
	defer rows.Close()
	for rows.Next() {
		item := ownerapi.MemberOwnershipTarget{Role: "unknown", Status: "not_joined"}
		var accountStatus, kind, memberID, rawRole, memberStatus, grantStatus string
		var count int
		var proofAt *time.Time
		var proofMember *string
		var invited bool
		var joinedID *string
		var joinedAt *time.Time
		var acceptanceTask string
		var grantMayHaveEffect bool
		if err = rows.Scan(&item.AccountId, &item.Identifier, &accountStatus, &kind, &memberID, &rawRole, &memberStatus, &count, &grantStatus, &item.DiagnosticCode, &proofAt, &proofMember, &invited, &joinedID, &joinedAt, &acceptanceTask, &item.AcceptanceDiagnostic, &item.OwnerGrantQueuedAt, &item.OwnerGrantNextRetryAt, &grantMayHaveEffect); err != nil {
			return view, batch, err
		}
		if count == 1 && kind == "member" && memberStatus == "listed" && memberID != "" {
			item.MemberId = &memberID
			item.Role = platform.NormalizeWorkspaceRole(rawRole)
			item.Status = "eligible"
			item.ObservedAt = facts.ObservedAt
			if item.Role == "owner" {
				item.Status = "owner"
			}
		} else if count == 1 && kind == "pending_invite" {
			item.Status = "pending_invite"
		}
		if item.MemberId == nil && joinedID != nil && joinedAt != nil && (facts.ObservedAt == nil || joinedAt.After(*facts.ObservedAt)) {
			item.MemberId = joinedID
			item.Role = "member"
			item.Status = "eligible"
			item.ObservedAt = joinedAt
		}
		acceptance := ownerapi.MemberOwnershipTargetAcceptanceStatus("pending")
		if item.MemberId != nil {
			acceptance = "joined"
		} else if acceptanceTask == "queued" || acceptanceTask == "running" || acceptanceTask == "retry_wait" {
			acceptance = "running"
			accepting++
		} else if item.AcceptanceDiagnostic != nil {
			acceptance = "failed"
		}
		item.AcceptanceStatus = &acceptance
		// 新的回读证明可补充旧快照；下一次空间同步会以更新的事实覆盖它。
		if (grantStatus == "succeeded" || grantStatus == "already_owner") && proofAt != nil && proofMember != nil && (facts.ObservedAt == nil || proofAt.After(*facts.ObservedAt)) {
			item.MemberId = proofMember
			item.Role = "owner"
			item.Status = "owner"
			item.ObservedAt = proofAt
		}
		if grantStatus == "queued" || grantStatus == "running" {
			item.Status = ownerapi.MemberOwnershipTargetStatus(grantStatus)
			view.ActiveCount++
			if grantStatus == "queued" {
				queuedGrants++
				if !grantMayHaveEffect {
					cancellableGrants++
				}
			} else {
				runningGrants++
			}
		} else if (grantStatus == "failed" || grantStatus == "unknown") && item.Role != "owner" {
			item.Status = ownerapi.MemberOwnershipTargetStatus(grantStatus)
		}
		if item.MemberId != nil {
			view.JoinedCount++
		} else {
			view.PendingCount++
		}
		if item.Role == "owner" {
			view.OwnerCount++
		}
		if item.MemberId != nil && item.Role != "owner" && item.Role != "unknown" && accountStatus == "active" && invited && grantStatus != "queued" && grantStatus != "running" {
			view.EligibleCount++
		}
		if !invited || accountStatus != "active" {
			if item.Status == "eligible" {
				item.Status = "not_joined"
				item.MemberId = nil
			}
		}
		view.Targets = append(view.Targets, item)
	}
	return view, batch, rows.Err()
}

func (h *OwnerAuthHandler) CreateBatchOwnerGrant(w http.ResponseWriter, r *http.Request, batchID uuid.UUID, _ ownerapi.CreateBatchOwnerGrantParams) {
	owner, ok := h.authenticated(w, r, true)
	if !ok {
		return
	}
	var input ownerapi.OwnerGrantRequest
	if !decodeJSON(w, r, &input) || !input.Confirmed || !validLength(input.RequestId, 8, 64) || input.VerificationId < 1 || len(input.TargetAccountIds) == 0 || len(input.TargetAccountIds) > 1000 {
		writeProblem(w, r, 422, "invalid_owner_grant", "Invalid Owner Grant", "请选择本轮已加入空间的账号", 0)
		return
	}
	sort.Slice(input.TargetAccountIds, func(i, j int) bool { return input.TargetAccountIds[i].String() < input.TargetAccountIds[j].String() })
	for i, id := range input.TargetAccountIds {
		if id == uuid.Nil || i > 0 && id == input.TargetAccountIds[i-1] {
			writeProblem(w, r, 422, "invalid_owner_grant", "Invalid Owner Grant", "账号选择无效或重复", 0)
			return
		}
	}
	canonical, _ := json.Marshal(struct {
		Batch        uuid.UUID
		Verification int64
		Targets      []uuid.UUID
	}{batchID, input.VerificationId, input.TargetAccountIds})
	digest := sha256.Sum256(canonical)
	tx, err := h.pool.Begin(r.Context())
	if err != nil {
		h.workspaceFailure(w, r, err)
		return
	}
	defer tx.Rollback(r.Context())
	var existing ownerapi.OwnerGrantOperation
	var hash []byte
	err = tx.QueryRow(r.Context(), `SELECT id,batch_id,status,request_hash,(SELECT count(*) FROM tsw_workspace_owner_grant_items i WHERE i.grant_id=g.id) FROM tsw_workspace_owner_grants g WHERE owner_id=$1 AND request_id=$2`, owner.OwnerID, input.RequestId).Scan(&existing.Id, &existing.BatchId, &existing.Status, &hash, &existing.QueuedCount)
	if err == nil {
		if !bytes.Equal(hash, digest[:]) {
			writeProblem(w, r, 409, "idempotency_conflict", "Conflict", "请刷新原授权结果后重试", 0)
			return
		}
		writeJSON(w, http.StatusAccepted, existing)
		return
	}
	if !errors.Is(err, pgx.ErrNoRows) {
		h.workspaceFailure(w, r, err)
		return
	}
	view, batch, err := h.batchMemberOwnershipTx(r, tx, batchID)
	if err != nil {
		h.ownerGrantError(w, r, err)
		return
	}
	if !view.CanGrant {
		writeProblem(w, r, 409, "workspace_owner_required", "Owner Required", "当前母号必须是此空间的所有者", 0)
		return
	}
	if view.VerificationId == nil || *view.VerificationId != input.VerificationId {
		writeProblem(w, r, 409, "workspace_selection_changed", "Conflict", "成员信息已变化，请同步后重新核对", 0)
		return
	}
	_, err = tx.Exec(r.Context(), `SELECT pg_advisory_xact_lock(hashtextextended('tsw.owner-grant/'||$1::text,0))`, batch.WorkspaceId)
	if err != nil {
		h.workspaceFailure(w, r, err)
		return
	}
	var active bool
	if err = tx.QueryRow(r.Context(), `SELECT EXISTS(SELECT 1 FROM tsw_workspace_owner_grants WHERE workspace_id=$1 AND status='running')`, batch.WorkspaceId).Scan(&active); err != nil {
		h.workspaceFailure(w, r, err)
		return
	}
	if active {
		writeProblem(w, r, 409, "owner_grant_running", "Grant Running", "此空间的所有者授权正在执行，请等待结果", 0)
		return
	}
	selected := make(map[uuid.UUID]ownerapi.MemberOwnershipTarget)
	for _, item := range view.Targets {
		selected[item.AccountId] = item
	}
	for _, id := range input.TargetAccountIds {
		item, found := selected[id]
		if !found || item.MemberId == nil || item.Role == "unknown" || item.Status == "queued" || item.Status == "running" {
			writeProblem(w, r, 422, "owner_grant_member_required", "Member Required", "只能授权本轮已确认加入的成员，待接受邀请的账号需先加入空间", 0)
			return
		}
	}
	result := ownerapi.OwnerGrantOperation{Id: uuid.New(), BatchId: batchID, Status: "running", QueuedCount: len(input.TargetAccountIds)}
	_, err = tx.Exec(r.Context(), `INSERT INTO tsw_workspace_owner_grants(id,owner_id,owner_auth_version,batch_id,binding_id,workspace_id,mother_account_id,request_id,request_hash,verification_id) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)`, result.Id, owner.OwnerID, owner.AuthVersion, batchID, batch.BindingId, batch.WorkspaceId, batch.MotherAccountId, input.RequestId, digest[:], input.VerificationId)
	for _, id := range input.TargetAccountIds {
		if err != nil {
			break
		}
		item := selected[id]
		_, err = tx.Exec(r.Context(), `INSERT INTO tsw_workspace_owner_grant_items(grant_id,target_account_id,platform_member_id) VALUES($1,$2,$3)`, result.Id, id, item.MemberId)
	}
	if err == nil {
		_, err = audit.Write(r.Context(), tx, audit.Event{Type: audit.WorkspaceOwnerGrantAuthorized, Actor: audit.ActorOwner, OwnerID: owner.OwnerID, RetentionScopeID: batch.WorkspaceId.String(), EntityType: "batch", EntityID: batchID.String(), Outcome: audit.OutcomeSucceeded, CorrelationID: correlation(r), IdempotencyKey: result.Id.String(), Details: audit.OwnerGrantDetails{Result: "queued", Count: result.QueuedCount}})
	}
	if err == nil {
		err = tx.Commit(r.Context())
	}
	if err != nil {
		h.workspaceFailure(w, r, err)
		return
	}
	writeJSON(w, http.StatusAccepted, result)
}

type ownerGrantItem struct {
	id, grant, target, batch, mother, workspace, binding, token uuid.UUID
	memberID, identifier, motherIdentifier, platformID          string
	mayHaveEffect                                               bool
	verificationAttempts                                        int
}

// 三条轻量工作循环共享现有出口并发额度；页面关闭或服务重启不会丢失授权范围。
func (h *OwnerAuthHandler) runOwnerGrants(ctx context.Context) {
	if h.egress == nil {
		return
	}
	var group sync.WaitGroup
	for n := 0; n < 3; n++ {
		group.Add(1)
		go func() {
			defer group.Done()
			ticker := time.NewTicker(time.Second)
			var lastErrorLog time.Time
			defer ticker.Stop()
			for {
				select {
				case <-ctx.Done():
					return
				case <-ticker.C:
				}
				var pending bool
				if h.pool.QueryRow(ctx, `SELECT EXISTS(SELECT 1 FROM tsw_workspace_owner_grant_items i JOIN tsw_workspace_owner_grants g ON g.id=i.grant_id WHERE g.status='running' AND (i.status='queued' AND i.next_attempt_at<=now() OR i.status='running' AND i.lease_expires_at<now()) AND NOT EXISTS(SELECT 1 FROM tsw_workspace_owner_grant_items busy WHERE busy.grant_id=g.id AND busy.status='running' AND busy.lease_expires_at>now()))`).Scan(&pending) != nil || !pending {
					continue
				}
				lease, err := h.egress.Acquire(ctx)
				if err != nil {
					if ctx.Err() != nil {
						return
					}
					_ = h.recordOwnerGrantQueueIssue(ctx, "owner_grant_waiting_egress")
					if time.Since(lastErrorLog) > 30*time.Second {
						slog.WarnContext(ctx, "owner_grant_waiting_for_connection", "code", egress.ErrorCode(err))
						lastErrorLog = time.Now()
					}
					continue
				}
				_, _ = h.pool.Exec(ctx, `UPDATE tsw_workspace_owner_grant_items SET diagnostic_code=NULL WHERE status='queued' AND diagnostic_code IN('owner_grant_waiting_egress','owner_grant_dispatch_error')`)
				_, processErr := h.processOwnerGrant(ctx, lease)
				lease.Release()
				if processErr != nil && ctx.Err() == nil {
					_ = h.recordOwnerGrantQueueIssue(ctx, "owner_grant_dispatch_error")
					if time.Since(lastErrorLog) > 30*time.Second {
						slog.ErrorContext(ctx, "owner_grant_dispatch_failed", "code", "owner_grant_dispatch_error")
						lastErrorLog = time.Now()
					}
				}
			}
		}()
	}
	group.Wait()
}

func (h *OwnerAuthHandler) claimOwnerGrant(ctx context.Context) (ownerGrantItem, error) {
	item := ownerGrantItem{token: uuid.New()}
	tx, err := h.pool.Begin(ctx)
	if err != nil {
		return item, err
	}
	defer tx.Rollback(ctx)
	// 先锁定授权批次，再用新语句检查正在执行的成员，避免并发领取使用旧快照。
	var grantID uuid.UUID
	err = tx.QueryRow(ctx, `SELECT g.id FROM tsw_workspace_owner_grants g WHERE g.status='running'
 AND EXISTS(SELECT 1 FROM tsw_workspace_owner_grant_items i WHERE i.grant_id=g.id AND (i.status='queued' AND i.next_attempt_at<=now() OR i.status='running' AND i.lease_expires_at<now()))
 AND NOT EXISTS(SELECT 1 FROM tsw_workspace_owner_grant_items busy WHERE busy.grant_id=g.id AND busy.status='running' AND busy.lease_expires_at>now())
 ORDER BY g.created_at FOR UPDATE OF g SKIP LOCKED LIMIT 1`).Scan(&grantID)
	if err != nil {
		return item, err
	}
	err = tx.QueryRow(ctx, `SELECT i.id,i.grant_id,i.target_account_id,i.platform_member_id,i.may_have_effect,g.batch_id,g.mother_account_id,g.workspace_id,g.binding_id,a.identifier,c.login_identifier,w.platform_workspace_id,i.verification_attempts
 FROM tsw_workspace_owner_grant_items i JOIN tsw_workspace_owner_grants g ON g.id=i.grant_id JOIN tsw_target_accounts a ON a.id=i.target_account_id JOIN tsw_mother_account_credentials c ON c.mother_account_id=g.mother_account_id JOIN tsw_workspaces w ON w.id=g.workspace_id
 WHERE g.id=$1 AND g.status='running' AND (i.status='queued' AND i.next_attempt_at<=now() OR i.status='running' AND i.lease_expires_at<now())
 AND NOT EXISTS(SELECT 1 FROM tsw_workspace_owner_grant_items busy WHERE busy.grant_id=g.id AND busy.status='running' AND busy.lease_expires_at>now())
 ORDER BY i.next_attempt_at,i.id FOR UPDATE OF i SKIP LOCKED LIMIT 1`, grantID).Scan(&item.id, &item.grant, &item.target, &item.memberID, &item.mayHaveEffect, &item.batch, &item.mother, &item.workspace, &item.binding, &item.identifier, &item.motherIdentifier, &item.platformID, &item.verificationAttempts)
	if err != nil {
		return item, err
	}
	_, err = tx.Exec(ctx, `UPDATE tsw_workspace_owner_grant_items SET status='running',diagnostic_code=CASE WHEN may_have_effect THEN 'owner_grant_verifying' ELSE NULL END,lease_token=$2,lease_expires_at=now()+interval '90 seconds',updated_at=now() WHERE id=$1`, item.id, item.token)
	if err == nil {
		err = tx.Commit(ctx)
	}
	return item, err
}

func (h *OwnerAuthHandler) ownerGrantAccess(ctx context.Context, item ownerGrantItem) (platform.WorkspaceAccess, error) {
	tx, err := h.pool.BeginTx(ctx, pgx.TxOptions{IsoLevel: pgx.RepeatableRead, AccessMode: pgx.ReadOnly})
	if err != nil {
		return platform.WorkspaceAccess{}, err
	}
	defer tx.Rollback(ctx)
	var valid bool
	err = tx.QueryRow(ctx, `SELECT EXISTS(SELECT 1 FROM tsw_workspace_owner_grants g JOIN tsw_owners o ON o.id=g.owner_id AND o.auth_version=g.owner_auth_version JOIN tsw_batches b ON b.id=g.batch_id AND b.binding_id=g.binding_id AND b.status IN ('joining','serving') JOIN tsw_mother_workspace_bindings binding ON binding.id=g.binding_id AND binding.mother_account_id=g.mother_account_id AND binding.workspace_id=g.workspace_id AND binding.status='active' AND binding.ended_at IS NULL JOIN tsw_target_accounts a ON a.id=$2 AND a.status='active' WHERE g.id=$1 AND g.status='running')`, item.grant, item.target).Scan(&valid)
	if err != nil || !valid {
		return platform.WorkspaceAccess{}, errOwnerGrantSync
	}
	facts, verification, access, err := h.selectedWorkspaceSnapshotTx(ctx, tx, item.workspace, item.mother)
	if err != nil || facts.Status != "verified" {
		return platform.WorkspaceAccess{}, errOwnerGrantSync
	}
	role, _, err := selectedWorkspaceMotherAuthority(ctx, tx, verification, item.mother)
	if err != nil || role != "owner" {
		return platform.WorkspaceAccess{}, errOwnerGrantSync
	}
	if err = tx.Commit(ctx); err != nil {
		return platform.WorkspaceAccess{}, err
	}
	return access, nil
}

func ownerGrantMembers(snapshot platform.ExactMemberSnapshot, item ownerGrantItem) (bool, bool) {
	if snapshot.Fact.Completeness != platform.Complete || snapshot.Fact.Outcome != platform.OutcomeOperational || snapshot.DeclaredMemberCount != len(snapshot.Fact.Members) {
		return false, false
	}
	motherCount, targetCount := 0, 0
	already := false
	for _, member := range snapshot.Fact.Members {
		if member.Kind != "member" || member.Status != "listed" {
			continue
		}
		if strings.EqualFold(member.Identifier, item.motherIdentifier) && platform.NormalizeWorkspaceRole(member.Role) == "owner" {
			motherCount++
		}
		if member.PlatformMemberID == item.memberID && strings.EqualFold(member.Identifier, item.identifier) && !strings.EqualFold(member.Identifier, item.motherIdentifier) {
			if platform.NormalizeWorkspaceRole(member.Role) == "unknown" {
				return false, false
			}
			targetCount++
			already = platform.NormalizeWorkspaceRole(member.Role) == "owner"
		}
	}
	return motherCount == 1 && targetCount == 1, already
}

func (h *OwnerAuthHandler) processOwnerGrant(ctx context.Context, lease *egress.Lease) (bool, error) {
	item, err := h.claimOwnerGrant(ctx)
	if errors.Is(err, pgx.ErrNoRows) {
		return false, nil
	}
	if err != nil {
		return false, err
	}
	bounded, cancel := context.WithTimeout(ctx, 45*time.Second)
	defer cancel()
	finish := func(status, code string, observed *time.Time) (bool, error) {
		final, stop := context.WithTimeout(context.WithoutCancel(ctx), 5*time.Second)
		defer stop()
		return true, h.finishOwnerGrant(final, item, status, code, observed)
	}
	access, err := h.ownerGrantAccess(bounded, item)
	if err != nil {
		return finish("failed", "owner_grant_authority_changed", nil)
	}
	factory := h.workspaceOwnerRoles
	if factory == nil {
		factory = func(client *http.Client) platform.WorkspaceOwnerRoles {
			return platform.OfficialWorkspaceOwnerRoles{Client: func(context.Context) (*http.Client, func(), error) { return client, nil, nil }}
		}
	}
	adapter := factory(lease.Client())
	before, err := adapter.SnapshotWorkspaceMembers(bounded, access, item.platformID)
	valid, already := ownerGrantMembers(before, item)
	if err != nil || before.Fact.Completeness != platform.Complete || before.Fact.Outcome != platform.OutcomeOperational {
		return true, h.deferOwnerGrant(ctx, item, "owner_grant_member_read_retry")
	}
	if !valid {
		return finish("failed", "owner_grant_member_not_confirmed", nil)
	}
	if already {
		now := time.Now().UTC()
		return finish("already_owner", "", &now)
	}
	// 崩溃后已越过写入边界的任务只核对结果，不能自动再次发送角色变更。
	if item.mayHaveEffect {
		return true, h.deferOwnerGrant(ctx, item, "owner_grant_verifying")
	}
	if err = lease.Remeasure(bounded); err != nil {
		return finish("failed", "owner_grant_egress_changed", nil)
	}
	if _, err = h.ownerGrantAccess(bounded, item); err != nil {
		return finish("failed", "owner_grant_authority_changed", nil)
	}
	command, err := h.pool.Exec(bounded, `UPDATE tsw_workspace_owner_grant_items SET may_have_effect=true,updated_at=now() WHERE id=$1 AND status='running' AND lease_token=$2 AND lease_expires_at>now()`, item.id, item.token)
	if err != nil || command.RowsAffected() != 1 {
		return true, err
	}
	item.mayHaveEffect = true
	requestStarted := time.Now()
	mutation, mutationErr := adapter.GrantWorkspaceOwner(bounded, access, item.platformID, item.memberID)
	if err = h.recordOwnerGrantReceipt(bounded, item, mutation, time.Since(requestStarted)); err != nil {
		return true, err
	}
	after, readErr := adapter.SnapshotWorkspaceMembers(bounded, access, item.platformID)
	valid, nowOwner := ownerGrantMembers(after, item)
	if readErr == nil && valid && nowOwner {
		if lease.Remeasure(bounded) != nil {
			return finish("unknown", "owner_grant_egress_changed", nil)
		}
		observed := time.Now().UTC()
		return finish("succeeded", "", &observed)
	}
	if mutationErr == nil && !mutation.Accepted && !mutation.MayHaveEffect {
		code := mutation.DiagnosticCode
		if code == "" {
			code = "owner_grant_rejected"
		}
		return finish("failed", code, nil)
	}
	return true, h.deferOwnerGrant(ctx, item, "owner_grant_verifying")
}

// 重试仅回读成员身份。写入边界仍保留 may_have_effect，服务重启也不会重发 PATCH。
func (h *OwnerAuthHandler) deferOwnerGrant(ctx context.Context, item ownerGrantItem, code string) error {
	delays := [...]time.Duration{2 * time.Second, 4 * time.Second, 8 * time.Second, 15 * time.Second, 30 * time.Second}
	final, stop := context.WithTimeout(context.WithoutCancel(ctx), 5*time.Second)
	defer stop()
	if item.verificationAttempts >= len(delays) {
		if item.mayHaveEffect {
			return h.finishOwnerGrant(final, item, "unknown", "owner_grant_unconfirmed", nil)
		}
		return h.finishOwnerGrant(final, item, "failed", "owner_grant_member_read_failed", nil)
	}
	tx, err := h.pool.Begin(final)
	if err != nil {
		return err
	}
	defer tx.Rollback(final)
	result, err := tx.Exec(final, `UPDATE tsw_workspace_owner_grant_items SET status='queued',diagnostic_code=$3,
 verification_attempts=verification_attempts+1,next_attempt_at=now()+$4*interval '1 second',
 lease_token=NULL,lease_expires_at=NULL,updated_at=now()
 WHERE id=$1 AND lease_token=$2 AND status='running'`, item.id, item.token, code, delays[item.verificationAttempts].Seconds())
	if err == nil && result.RowsAffected() != 1 {
		return errors.New("owner grant retry fenced")
	}
	if err != nil {
		return err
	}
	next := time.Now().UTC().Add(delays[item.verificationAttempts])
	err = audit.WriteAccountProgress(final, tx, item.workspace.String(), item.target.String(), "owner-grant:"+item.grant.String(), item.id.String()+":retry:"+fmt.Sprint(item.verificationAttempts), audit.AccountProgressDetails{BatchID: item.batch.String(), TaskID: item.id.String(), Stage: "owner_grant_reconcile", Status: "retry_wait", DiagnosticCode: code, AttemptNo: item.verificationAttempts + 1, NextRetryAt: &next, RequestMayHaveEffect: item.mayHaveEffect})
	if err != nil {
		return err
	}
	return tx.Commit(final)
}

func (h *OwnerAuthHandler) finishOwnerGrant(ctx context.Context, item ownerGrantItem, status, code string, observed *time.Time) error {
	tx, err := h.pool.Begin(ctx)
	if err != nil {
		return err
	}
	defer tx.Rollback(ctx)
	result, err := tx.Exec(ctx, `UPDATE tsw_workspace_owner_grant_items SET status=$3,diagnostic_code=NULLIF($4,''),observed_at=$5,lease_token=NULL,lease_expires_at=NULL,updated_at=now() WHERE id=$1 AND lease_token=$2 AND status='running'`, item.id, item.token, status, code, observed)
	if err != nil {
		return err
	}
	if result.RowsAffected() != 1 {
		return errors.New("owner grant publication fenced")
	}
	_, err = tx.Exec(ctx, `SELECT id FROM tsw_workspace_owner_grants WHERE id=$1 FOR UPDATE`, item.grant)
	if err == nil {
		_, err = tx.Exec(ctx, `UPDATE tsw_workspace_owner_grants SET status=CASE WHEN EXISTS(SELECT 1 FROM tsw_workspace_owner_grant_items WHERE grant_id=$1 AND status IN ('failed','unknown')) THEN 'partial' ELSE 'completed' END,completed_at=now() WHERE id=$1 AND NOT EXISTS(SELECT 1 FROM tsw_workspace_owner_grant_items WHERE grant_id=$1 AND status IN ('queued','running'))`, item.grant)
	}
	if err == nil {
		outcome := audit.OutcomeFailed
		if status == "succeeded" || status == "already_owner" {
			outcome = audit.OutcomeSucceeded
		}
		_, err = audit.Write(ctx, tx, audit.Event{Type: audit.WorkspaceOwnerGrantSettled, Actor: audit.ActorSystem, RetentionScopeID: item.workspace.String(), EntityType: "target_account", EntityID: item.target.String(), Outcome: outcome, CorrelationID: "owner-grant:" + item.grant.String(), IdempotencyKey: item.id.String(), Details: audit.OwnerGrantDetails{Result: status, Count: 1, DiagnosticCode: code, AttemptNo: item.verificationAttempts + 1}})
	}
	if err == nil {
		err = tx.Commit(ctx)
	}
	return err
}
