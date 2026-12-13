//go:build integration

package runtime

import (
	"bytes"
	"encoding/json"
	"github.com/google/uuid"
	"github.com/xft0202/Apophis-TeamSeatWatch/internal/auth"
	"github.com/xft0202/Apophis-TeamSeatWatch/internal/generated/ownerapi"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
)

func cancelOwnerQueue(t *testing.T, f premiumFixture, csrf bool) *httptest.ResponseRecorder {
	t.Helper()
	r := httptest.NewRequest("POST", "/cancel", bytes.NewBufferString(`{"confirmed":true}`))
	r.Header.Set("Origin", "https://owner.test")
	r.AddCookie(&http.Cookie{Name: auth.SessionCookieName, Value: f.session})
	if csrf {
		r.Header.Set(auth.CSRFHeaderName, f.csrf)
		r.AddCookie(&http.Cookie{Name: auth.CSRFCookieName, Value: f.csrf})
	}
	w := httptest.NewRecorder()
	f.h.CancelPendingBatchOwnerGrants(w, r, f.batch, ownerapi.CancelPendingBatchOwnerGrantsParams{})
	return w
}

func TestOwnerGrantQueueReportsBlockingAndAllowsSafeCancelThenRetry(t *testing.T) {
	f := ownerGrantFixture(t, "account-owner", "member", "standard-user")
	if w := ownershipRequest(t, f, "POST", ownerGrantBody(f, "queued-grant-test", f.target)); w.Code != 202 {
		t.Fatal(w.Body.String())
	}
	if err := f.h.recordOwnerGrantQueueIssue(t.Context(), "owner_grant_waiting_egress"); err != nil {
		t.Fatal(err)
	}
	view := ownershipView(t, f)
	if view.QueuedGrantCount == nil || *view.QueuedGrantCount != 1 || view.CancellableGrantCount == nil || *view.CancellableGrantCount != 1 || view.Targets[0].DiagnosticCode == nil || *view.Targets[0].DiagnosticCode != "owner_grant_waiting_egress" || view.Targets[0].OwnerGrantQueuedAt == nil {
		t.Fatalf("排队原因或可取消状态缺失：%+v", view)
	}
	if w := cancelOwnerQueue(t, f, false); w.Code != 403 {
		t.Fatalf("取消缺少CSRF仍被接受：%d", w.Code)
	}
	for index := 0; index < 2; index++ {
		w := cancelOwnerQueue(t, f, true)
		var result struct {
			Cancelled int `json:"cancelled"`
		}
		if w.Code != 200 || json.Unmarshal(w.Body.Bytes(), &result) != nil || result.Cancelled != 1-index {
			t.Fatalf("取消不幂等：%d %s", w.Code, w.Body.String())
		}
	}
	view = ownershipView(t, f)
	if view.ActiveCount != 0 || view.EligibleCount != 1 {
		t.Fatalf("取消后应允许重试：%+v", view)
	}
	if w := ownershipRequest(t, f, "POST", ownerGrantBody(f, "retry-queued-grant", f.target)); w.Code != 202 {
		t.Fatalf("取消后无法重新授权：%d %s", w.Code, w.Body.String())
	}
	var writes int
	if err := f.h.pool.QueryRow(t.Context(), `SELECT count(*) FROM tsw_workspace_owner_grant_items WHERE may_have_effect`).Scan(&writes); err != nil || writes != 0 {
		t.Fatal("排队、取消和重新排队不应触发平台写入")
	}
}

func TestOwnerGrantCancelNeverTouchesRunningOrPossiblySentRequests(t *testing.T) {
	for _, scenario := range []string{"running", "possibly-sent"} {
		t.Run(scenario, func(t *testing.T) {
			f := ownerGrantFixture(t, "account-owner", "member", "standard-user")
			w := ownershipRequest(t, f, "POST", ownerGrantBody(f, "protected-grant-test", f.target))
			if w.Code != 202 {
				t.Fatal(w.Body.String())
			}
			if scenario == "running" {
				seatExec(t, f, `UPDATE tsw_workspace_owner_grant_items SET status='running',lease_token=$1,lease_expires_at=now()+interval '1 minute'`, uuid.New())
			} else {
				seatExec(t, f, `UPDATE tsw_workspace_owner_grant_items SET may_have_effect=true`)
				if err := f.h.recordOwnerGrantQueueIssue(t.Context(), "owner_grant_waiting_egress"); err != nil {
					t.Fatal(err)
				}
				view := ownershipView(t, f)
				if view.Targets[0].DiagnosticCode == nil || *view.Targets[0].DiagnosticCode != "owner_grant_verifying" {
					t.Fatal("已可能发送的请求必须保持核对状态")
				}
			}
			w = cancelOwnerQueue(t, f, true)
			if w.Code != 200 || !strings.Contains(w.Body.String(), `"cancelled":0`) {
				t.Fatalf("不应取消已开始的请求：%d %s", w.Code, w.Body.String())
			}
			if view := ownershipView(t, f); view.ActiveCount != 1 || view.CancellableGrantCount == nil || *view.CancellableGrantCount != 0 {
				t.Fatalf("取消影响了已执行或不确定请求：%+v", view)
			}
		})
	}
}
