package runtime

import (
	"encoding/json"
	"errors"
	"net/http"
	"strings"
	"time"

	"github.com/google/uuid"
	"github.com/jackc/pgx/v5"
	"github.com/xft0202/Apophis-TeamSeatWatch/internal/generated/ownerapi"
	"github.com/xft0202/Apophis-TeamSeatWatch/internal/migrations"
	"github.com/xft0202/Apophis-TeamSeatWatch/internal/platform"
)

// 仅关联本执行批次中选中的账号，包含入群后 target_account_id 已转为 membership_id 的记录。
const accountLogSourcesSQL = `WITH targets AS (
 SELECT t.* FROM tsw_operation_targets t JOIN tsw_operations op ON op.id=t.operation_id
 LEFT JOIN tsw_batch_memberships m ON m.id=t.membership_id
 WHERE op.batch_id=$1 AND op.operation_type='join' AND COALESCE(t.target_account_id,m.target_account_id)=$2
), jobs AS (
 SELECT q.*,CASE WHEN q.task_type='join_reconcile' THEN 'membership_reconcile'
 WHEN q.input_snapshot->>'accept_only'='true' THEN 'accept_invitation' ELSE 'send_invitation' END AS log_stage
 FROM tsw_tasks q JOIN targets t ON t.id=q.operation_target_id
), grants AS (
 SELECT i.*,g.created_at,g.id AS job_id FROM tsw_workspace_owner_grant_items i
 JOIN tsw_workspace_owner_grants g ON g.id=i.grant_id WHERE g.batch_id=$1 AND i.target_account_id=$2
), records AS (
 SELECT 'audit:'||e.id::text AS id,e.occurred_at,e.event_type,
 COALESCE(e.details->>'stage',j.log_stage,CASE WHEN e.event_type='workspace.owner_grant_settled' THEN 'owner_grant' ELSE 'send_invitation' END) AS stage,
 e.outcome AS status,e.correlation_id,e.details || jsonb_strip_nulls(jsonb_build_object('task_id',j.id)) AS details
 FROM tsw_audit_events e LEFT JOIN jobs j ON e.entity_type='task' AND e.entity_id=j.id
 WHERE e.expires_at>now() AND (
 e.entity_type='operation_target' AND e.entity_id IN(SELECT id FROM targets)
 OR e.entity_type='task' AND j.id IS NOT NULL
 OR e.entity_type='operation' AND e.entity_id IN(SELECT operation_id FROM targets) AND e.event_type='join.operation_authorized'
 OR e.entity_type='target_account' AND e.entity_id=$2 AND (
 e.event_type='workspace.owner_grant_settled' AND e.correlation_id IN(SELECT 'owner-grant:'||job_id::text FROM grants)
 OR e.event_type='operation.account_progress' AND e.details->>'batch_id'=$1::text)
 )
 UNION ALL
 SELECT 'queue:'||id::text,created_at,'operation.queued',log_stage,'queued',correlation_id,
 jsonb_build_object('task_id',id,'max_attempts',max_attempts) FROM jobs WHERE created_at>now()-interval '7 days'
 UNION ALL
 SELECT 'task:'||q.id::text,q.updated_at,'operation.task_state',q.log_stage,q.status,q.correlation_id,
 jsonb_build_object('task_id',q.id,'attempt_no',q.attempt_count,'max_attempts',q.max_attempts,
 'next_retry_at',CASE WHEN q.status='retry_wait' THEN q.available_at END)
 FROM jobs q WHERE q.status IN('queued','running','retry_wait','failed','interrupted') AND q.updated_at>now()-interval '7 days'
 UNION ALL
 SELECT 'target:'||t.id::text,t.updated_at,'operation.current_state',
 CASE WHEN t.membership_only THEN 'accept_invitation' ELSE 'send_invitation' END,t.status,'',
 jsonb_build_object('diagnostic_code',t.diagnostic_code,'request_may_have_effect',t.platform_request_may_have_reached,
 'recipient_request_sent',t.recipient_request_sent,'recipient_request_confirmed',t.recipient_request_confirmed,'recipient_accept_sent',t.recipient_accept_sent)
 FROM targets t WHERE t.updated_at>now()-interval '7 days'
 UNION ALL
 SELECT 'invited:'||t.id::text,t.invitation_confirmed_at,'operation.invitation_confirmed','send_invitation','succeeded','','{}'::jsonb
 FROM targets t WHERE t.invitation_confirmed_at>now()-interval '7 days'
 UNION ALL
 SELECT 'member:'||m.id::text,m.joined_at,'operation.member_confirmed','membership_reconcile','succeeded','','{}'::jsonb
 FROM tsw_batch_memberships m WHERE m.batch_id=$1 AND m.target_account_id=$2 AND m.joined_at>now()-interval '7 days'
 UNION ALL
 SELECT 'grant-queue:'||id::text,created_at,'operation.queued','owner_grant','queued','owner-grant:'||job_id::text,
 jsonb_build_object('task_id',id) FROM grants WHERE created_at>now()-interval '7 days'
 UNION ALL
 SELECT 'grant:'||id::text,updated_at,'operation.current_state','owner_grant',status,'owner-grant:'||job_id::text,
 jsonb_build_object('task_id',id,'diagnostic_code',diagnostic_code,'attempt_no',verification_attempts+1,
 'request_may_have_effect',may_have_effect,'next_retry_at',CASE WHEN status='queued' AND verification_attempts>0 THEN next_attempt_at END)
 FROM grants WHERE updated_at>now()-interval '7 days'
)
`

// 日志使用固定字段投影，原始审计 details、请求内容和响应正文都不返回客户端。
type accountLogDetails struct {
	Stage                     string     `json:"stage"`
	Status                    string     `json:"status"`
	Result                    string     `json:"result"`
	DiagnosticCode            string     `json:"diagnostic_code"`
	ErrorCode                 string     `json:"error_code"`
	HTTPStatus                *int       `json:"http_status"`
	AttemptNo                 *int       `json:"attempt_no"`
	MaxAttempts               *int       `json:"max_attempts"`
	DurationMS                *int64     `json:"duration_ms"`
	TaskID                    *string    `json:"task_id"`
	NextRetryAt               *time.Time `json:"next_retry_at"`
	Success                   *bool      `json:"success"`
	RequestSent               *bool      `json:"request_sent"`
	RequestMayHaveEffect      *bool      `json:"request_may_have_effect"`
	MembershipComplete        *bool      `json:"membership_complete"`
	MemberPresent             *bool      `json:"member_present"`
	InvitationPresent         *bool      `json:"invitation_present"`
	RecipientRequestSent      *bool      `json:"recipient_request_sent"`
	RecipientRequestConfirmed *bool      `json:"recipient_request_confirmed"`
	RecipientAcceptSent       *bool      `json:"recipient_accept_sent"`
}

func (h *OwnerAuthHandler) GetBatchAccountLogs(w http.ResponseWriter, r *http.Request, batchID, accountID uuid.UUID, params ownerapi.GetBatchAccountLogsParams) {
	if _, ok := h.authenticated(w, r, false); !ok {
		return
	}
	page, size, ok := pagination(params.Page, params.PageSize)
	if !ok {
		writeProblem(w, r, 422, "invalid_pagination", "Invalid Pagination", "日志分页无效", 0)
		return
	}
	tx, err := h.pool.BeginTx(r.Context(), pgx.TxOptions{IsoLevel: pgx.RepeatableRead, AccessMode: pgx.ReadOnly})
	if err != nil {
		h.workspaceFailure(w, r, err)
		return
	}
	defer tx.Rollback(r.Context())
	view := ownerapi.BatchAccountLogs{BatchId: batchID, AccountId: accountID, Items: []ownerapi.BatchAccountLogEntry{}, Page: page, PageSize: size, RetentionDays: 7, SchemaVersion: migrations.RequiredVersion}
	err = tx.QueryRow(r.Context(), `SELECT a.identifier,COALESCE(b.source_batch_name,'自选账号')||' · 第'||b.sequence_no::text||'批',w.display_name,COALESCE(c.login_identifier,m.display_name)
 FROM tsw_batch_targets selected JOIN tsw_target_accounts a ON a.id=selected.target_account_id
 JOIN tsw_batches b ON b.id=selected.batch_id JOIN tsw_mother_workspace_bindings binding ON binding.id=b.binding_id
 JOIN tsw_workspaces w ON w.id=binding.workspace_id JOIN tsw_mother_accounts m ON m.id=binding.mother_account_id
 LEFT JOIN tsw_mother_account_credentials c ON c.mother_account_id=m.id WHERE b.id=$1 AND a.id=$2`, batchID, accountID).Scan(&view.Identifier, &view.BatchName, &view.WorkspaceName, &view.MotherIdentifier)
	if errors.Is(err, pgx.ErrNoRows) {
		writeProblem(w, r, 404, "account_log_not_found", "Not Found", "本批次中没有这个账号", 0)
		return
	}
	if err != nil {
		h.workspaceFailure(w, r, err)
		return
	}
	if err = tx.QueryRow(r.Context(), accountLogSourcesSQL+`SELECT count(*) FROM records`, batchID, accountID).Scan(&view.Total); err != nil {
		h.workspaceFailure(w, r, err)
		return
	}
	rows, err := tx.Query(r.Context(), accountLogSourcesSQL+`SELECT id,occurred_at,event_type,stage,status,correlation_id,details FROM records ORDER BY occurred_at DESC,id DESC LIMIT $3 OFFSET $4`, batchID, accountID, size, (page-1)*size)
	if err != nil {
		h.workspaceFailure(w, r, err)
		return
	}
	for rows.Next() {
		var entry ownerapi.BatchAccountLogEntry
		var raw []byte
		if err = rows.Scan(&entry.Id, &entry.OccurredAt, &entry.EventType, &entry.Stage, &entry.Status, &entry.CorrelationId, &raw); err != nil {
			break
		}
		var detail accountLogDetails
		if err = json.Unmarshal(raw, &detail); err != nil {
			break
		}
		entry = projectAccountLog(entry, detail)
		view.Items = append(view.Items, entry)
	}
	if err == nil {
		err = rows.Err()
	}
	rows.Close()
	if err == nil {
		err = tx.Commit(r.Context())
	}
	if err != nil {
		h.workspaceFailure(w, r, err)
		return
	}
	writeJSON(w, 200, view)
}

func projectAccountLog(entry ownerapi.BatchAccountLogEntry, d accountLogDetails) ownerapi.BatchAccountLogEntry {
	entry.HttpStatus, entry.AttemptNo, entry.MaxAttempts, entry.DurationMs, entry.TaskId, entry.NextRetryAt = d.HTTPStatus, d.AttemptNo, d.MaxAttempts, d.DurationMS, d.TaskID, d.NextRetryAt
	entry.RequestSent, entry.RequestMayHaveEffect = d.RequestSent, d.RequestMayHaveEffect
	entry.MembershipComplete, entry.MemberPresent, entry.InvitationPresent = d.MembershipComplete, d.MemberPresent, d.InvitationPresent
	entry.RecipientRequestSent, entry.RecipientRequestConfirmed, entry.RecipientAcceptSent = d.RecipientRequestSent, d.RecipientRequestConfirmed, d.RecipientAcceptSent
	code := d.DiagnosticCode
	if code == "" {
		code = d.ErrorCode
	}
	if code != "" {
		normalized := logDiagnosticCode(code)
		entry.DiagnosticCode = &normalized
	}
	if d.Status != "" {
		entry.Status = d.Status
	} else if d.Result != "" {
		entry.Status = d.Result
	}
	switch entry.EventType {
	case "task.started":
		entry.Status = "running"
	case "join.operation_authorized", "join.reconciliation_queued":
		entry.Status = "queued"
	case "join.stage_finished":
		if d.Success != nil && *d.Success {
			entry.Status = "succeeded"
		} else if d.RequestMayHaveEffect != nil && *d.RequestMayHaveEffect {
			entry.Status = "unknown"
		} else {
			entry.Status = "failed"
		}
	case "join.reconciliation_done":
		if d.Result == "membership_unknown" {
			entry.Status = "retry_wait"
		} else if d.Result == "reconciliation_attempts_exhausted" {
			entry.Status = "unknown"
		} else if d.Result == "member_not_confirmed" || d.Result == "seat_type_mismatch" {
			entry.Status = "unknown"
		} else {
			entry.Status = "succeeded"
		}
	}
	if entry.TaskId != nil {
		if id, err := uuid.Parse(*entry.TaskId); err != nil || id == uuid.Nil {
			entry.TaskId = nil
		}
	}
	switch entry.Stage {
	case "send_invitation", "recipient_login", "request_join", "accept_join", "accept_invitation", "membership_reconcile", "membership_check", "before_platform_request", "before_join_request", "credential_resolution", "prepare", "owner_grant", "owner_grant_reconcile", "oauth_login", "crash_recovery", "send_invitation_reconcile":
	default:
		entry.Stage = "other"
	}
	switch entry.Status {
	case "queued", "running", "retry_wait", "succeeded", "invited", "already_owner", "failed", "blocked", "unknown", "interrupted":
	default:
		entry.Status = "info"
	}
	return entry
}

func logDiagnosticCode(code string) string {
	if strings.HasPrefix(code, "owner_grant_") {
		switch code {
		case "owner_grant_waiting_egress", "owner_grant_dispatch_error", "owner_grant_cancelled", "owner_grant_authority_changed", "owner_grant_member_not_confirmed", "owner_grant_rejected", "owner_grant_permission_denied", "owner_grant_unconfirmed", "owner_grant_egress_changed", "owner_grant_member_read_failed", "owner_grant_member_read_retry", "owner_grant_verifying", "owner_grant_transport_unknown", "owner_grant_response_incomplete":
			return code
		}
	}
	switch code {
	case "network_error", "network_timeout", "platform_browser_challenge", "platform_access_denied", "platform_rate_limited", "platform_unavailable", "login_request_failed":
		return code
	}
	return platform.NormalizeDiagnostic(code)
}
