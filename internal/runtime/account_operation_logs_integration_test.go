//go:build integration

package runtime

import (
	"encoding/json"
	"github.com/google/uuid"
	"github.com/xft0202/Apophis-TeamSeatWatch/internal/auth"
	"github.com/xft0202/Apophis-TeamSeatWatch/internal/generated/ownerapi"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
)

func accountLogsRequest(t *testing.T, f premiumFixture, account uuid.UUID, page, size int, authenticated bool) *httptest.ResponseRecorder {
	t.Helper()
	r := httptest.NewRequest("GET", "/logs", nil)
	if authenticated {
		r.AddCookie(&http.Cookie{Name: auth.SessionCookieName, Value: f.session})
	}
	w := httptest.NewRecorder()
	f.h.GetBatchAccountLogs(w, r, f.batch, account, ownerapi.GetBatchAccountLogsParams{Page: &page, PageSize: &size})
	return w
}

func TestAccountOperationLogsAreScopedRedactedAndReadOnly(t *testing.T) {
	f := ownerGrantFixture(t, "account-owner", "pending_invite", "")
	var target uuid.UUID
	if err := f.h.pool.QueryRow(t.Context(), `SELECT t.id FROM tsw_operation_targets t JOIN tsw_operations op ON op.id=t.operation_id WHERE op.batch_id=$1 AND t.target_account_id=$2`, f.batch, f.target).Scan(&target); err != nil {
		t.Fatal(err)
	}
	secret := "private-log-token-and-password"
	details, _ := json.Marshal(map[string]any{"stage": "send_invitation", "http_status": 403, "success": false, "request_sent": true, "request_may_have_effect": true, "diagnostic_code": "invitation_rejected", "attempt_no": 2, "duration_ms": 1234, "password": secret, "authorization": secret, "response_body": secret})
	seatExec(t, f, `INSERT INTO tsw_audit_events(event_key,retention_scope_type,retention_scope_id,actor_type,event_type,entity_type,entity_id,outcome,correlation_id,details,expires_at) VALUES(digest($1,'sha256'),'workspace',$2,'system','join.stage_finished','operation_target',$3,'failed','log-correlation',$4::jsonb,now()+interval '1 day')`, uuid.NewString(), f.workspace, target, details)
	seatExec(t, f, `INSERT INTO tsw_tasks(operation_target_id,workspace_id,target_account_id,task_type,dedupe_key,input_snapshot,correlation_id)VALUES($1,$2,$3,'join','log-read-only',$4::jsonb,'log-correlation')`, target, f.workspace, f.target, `{"password":"`+secret+`"}`)
	if w := accountLogsRequest(t, f, f.target, 1, 100, false); w.Code != 401 {
		t.Fatalf("未登录可读日志：%d", w.Code)
	}
	if w := accountLogsRequest(t, f, uuid.New(), 1, 100, true); w.Code != 404 {
		t.Fatalf("越过批次范围读取账号：%d", w.Code)
	}
	w := accountLogsRequest(t, f, f.target, 1, 100, true)
	if w.Code != 200 {
		t.Fatalf("日志读取失败：%d %s", w.Code, w.Body.String())
	}
	if strings.Contains(w.Body.String(), secret) || strings.Contains(w.Body.String(), "response_body") || strings.Contains(w.Body.String(), "authorization") {
		t.Fatal("日志泄露原始敏感内容")
	}
	var view ownerapi.BatchAccountLogs
	if err := json.Unmarshal(w.Body.Bytes(), &view); err != nil {
		t.Fatal(err)
	}
	if view.Identifier != "candidate@premium.test" || view.BatchId != f.batch || view.AccountId != f.target || view.Total < 3 || view.RetentionDays != 7 {
		t.Fatalf("日志上下文不完整：%+v", view)
	}
	found := false
	for _, entry := range view.Items {
		if entry.EventType == "join.stage_finished" {
			found = true
			if entry.HttpStatus == nil || *entry.HttpStatus != 403 || entry.Status != "unknown" || entry.DurationMs == nil || *entry.DurationMs != 1234 || entry.AttemptNo == nil || *entry.AttemptNo != 2 {
				t.Fatalf("请求回执未完整保留：%+v", entry)
			}
		}
	}
	if !found {
		t.Fatal("没有返回请求回执")
	}
	first, second := accountLogsRequest(t, f, f.target, 1, 2, true), accountLogsRequest(t, f, f.target, 2, 2, true)
	var a, b ownerapi.BatchAccountLogs
	if json.Unmarshal(first.Body.Bytes(), &a) != nil || json.Unmarshal(second.Body.Bytes(), &b) != nil || len(a.Items) != 2 || len(b.Items) == 0 || a.Items[0].Id == b.Items[0].Id || a.Total != b.Total {
		t.Fatal("日志分页不正确")
	}
	var status string
	if err := f.h.pool.QueryRow(t.Context(), `SELECT status FROM tsw_tasks WHERE dedupe_key='log-read-only'`).Scan(&status); err != nil || status != "queued" {
		t.Fatalf("读取日志触发了任务：%s %v", status, err)
	}
	membership := uuid.New()
	seatExec(t, f, `INSERT INTO tsw_batch_memberships(id,batch_id,target_account_id,join_operation_target_id,platform_member_id,seat_type,joined_at)VALUES($1,$2,$3,$4,'child-member','default',now())`, membership, f.batch, f.target, target)
	seatExec(t, f, `UPDATE tsw_operation_targets SET target_account_id=NULL,membership_id=$2,status='succeeded',completed_at=now() WHERE id=$1`, target, membership)
	if result := accountLogsRequest(t, f, f.target, 1, 100, true); result.Code != 200 || !strings.Contains(result.Body.String(), "join.stage_finished") || !strings.Contains(result.Body.String(), "operation.member_confirmed") {
		t.Fatalf("入群后历史日志丢失：%d %s", result.Code, result.Body.String())
	}
}
