//go:build integration

package runtime

import (
	"bytes"
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"

	"github.com/google/uuid"
	"github.com/xft0202/Apophis-TeamSeatWatch/internal/accountsession"
	"github.com/xft0202/Apophis-TeamSeatWatch/internal/auth"
	"github.com/xft0202/Apophis-TeamSeatWatch/internal/egress"
	"github.com/xft0202/Apophis-TeamSeatWatch/internal/generated/ownerapi"
	"github.com/xft0202/Apophis-TeamSeatWatch/internal/platform"
	"github.com/xft0202/Apophis-TeamSeatWatch/internal/task"
)

func acceptanceRequest(t *testing.T, f premiumFixture, key string) *httptest.ResponseRecorder {
	t.Helper()
	payload, _ := json.Marshal(map[string]any{"idempotencyKey": key, "concurrency": 3})
	r := httptest.NewRequest("POST", "/accept", bytes.NewReader(payload))
	r.Header.Set("Origin", "https://owner.test")
	r.Header.Set(auth.CSRFHeaderName, f.csrf)
	r.AddCookie(&http.Cookie{Name: auth.CSRFCookieName, Value: f.csrf})
	r.AddCookie(&http.Cookie{Name: auth.SessionCookieName, Value: f.session})
	w := httptest.NewRecorder()
	f.h.AcceptBatchInvitations(w, r, f.batch, ownerapi.AcceptBatchInvitationsParams{})
	return w
}

type recipientAcceptanceFixture struct {
	joined, crash                                 bool
	requests, accepts                             int
	delayedReads, readErrors, joinedReadErrors    int
	requestPreflightErrors, acceptPreflightErrors int
}

func (a *recipientAcceptanceFixture) Invite(context.Context, string, string) (platform.JoinAttemptResult, error) {
	return platform.JoinAttemptResult{}, errors.New("接受任务不能重发邀请")
}
func (a *recipientAcceptanceFixture) VerifyMembership(context.Context, string, string, string) (platform.MembershipResult, error) {
	if a.readErrors > 0 || a.joined && a.joinedReadErrors > 0 {
		if a.readErrors > 0 {
			a.readErrors--
		} else {
			a.joinedReadErrors--
		}
		return platform.MembershipResult{}, errors.New("模拟成员列表暂不可读")
	}
	present := a.joined
	if present && a.delayedReads > 0 {
		a.delayedReads--
		present = false
	}
	return platform.MembershipResult{Complete: true, Present: present, InvitationPresent: !present, InvitationListComplete: true, InvitationSeatType: "default", SeatType: "default", PlatformMemberID: "child-member", ObservedAt: time.Now()}, nil
}
func (a *recipientAcceptanceFixture) RequestCandidateJoin(context.Context, platform.PersonalSession, string) (platform.JoinAttemptResult, error) {
	if a.requestPreflightErrors > 0 {
		a.requestPreflightErrors--
		return platform.JoinAttemptResult{}, errors.New("申请尚未发送时连接失败")
	}
	a.requests++
	if a.crash {
		return platform.JoinAttemptResult{RequestSent: true, RequestMayHaveEffect: true}, errors.New("模拟请求结果不确定")
	}
	return platform.JoinAttemptResult{Success: true, RequestSent: true, RequestMayHaveEffect: true, HTTPStatus: 200}, nil
}
func (a *recipientAcceptanceFixture) AcceptCandidateJoin(context.Context, platform.PersonalSession, string) (platform.JoinAttemptResult, error) {
	if a.acceptPreflightErrors > 0 {
		a.acceptPreflightErrors--
		return platform.JoinAttemptResult{}, errors.New("接受尚未发送时连接失败")
	}
	a.accepts++
	a.joined = true
	return platform.JoinAttemptResult{Success: true, RequestSent: true, RequestMayHaveEffect: true, HTTPStatus: 200}, nil
}

func TestRecipientAcceptsInvitationsWithoutOAuthOrPhoneGrant(t *testing.T) {
	for _, scenario := range []string{"success", "old-oauth-attempt", "uncertain-request", "wrong-identity"} {
		t.Run(scenario, func(t *testing.T) {
			f := ownerGrantFixture(t, "account-owner", "pending_invite", "")
			ctx := t.Context()
			if scenario == "old-oauth-attempt" {
				seatExec(t, f, `UPDATE tsw_batches SET login_started_at=now() WHERE id=$1`, f.batch)
			}
			email := "candidate@premium.test"
			if scenario == "wrong-identity" {
				email = "other@example.test"
			}
			claims, _ := json.Marshal(map[string]any{"email": email, "exp": time.Now().Add(time.Hour).Unix(), "https://api.openai.com/auth": map[string]any{"client_id": "app_X8zY6vW2pQ9tR3dE7nK1jL5gH", "chatgpt_account_id": "personal-account", "chatgpt_user_id": "child-member", "chatgpt_plan_type": "free", "scp": strings.Fields("openid email profile offline_access model.request model.read organization.read organization.write"), "amr": []string{"urn:openai:amr:otp_totp"}}, "https://api.openai.com/mfa": map[string]any{"required": "yes"}})
			saved := platform.PersonalSession{AccessToken: "header." + base64.RawURLEncoding.EncodeToString(claims) + ".signature", DeviceID: "device", ExpiresAt: time.Now().Add(time.Hour), Cookies: []platform.SessionCookie{{Name: "__Secure-next-auth.session-token", Value: "saved-cookie"}}}
			version, nonce, sealed, err := accountsession.Seal("target", f.h.keyRing, f.target, 1, saved)
			if err != nil {
				t.Fatal(err)
			}
			seatExec(t, f, `INSERT INTO tsw_target_personal_access(target_account_id,secret_revision,status)VALUES($1,1,'ready')`, f.target)
			seatExec(t, f, `INSERT INTO tsw_target_personal_sessions(target_account_id,secret_revision,attempt,generation,key_version,nonce,sealed_session,expires_at)VALUES($1,1,1,$2,$3,$4,$5,$6)`, f.target, uuid.New(), version, nonce, sealed, saved.ExpiresAt)
			w := acceptanceRequest(t, f, "accept-without-oauth")
			if w.Code != 202 {
				t.Fatalf("接受授权失败：%d %s", w.Code, w.Body.String())
			}
			router, err := egress.New(egress.Config{Mode: egress.ModeDirect})
			if err != nil {
				t.Fatal(err)
			}
			defer router.CloseIdleConnections()
			leases, err := egress.NewLeaseManager(router, egress.Admission{})
			if err != nil {
				t.Fatal(err)
			}
			adapter := &recipientAcceptanceFixture{crash: scenario == "uncertain-request"}
			worker := task.Worker{Store: task.NewStore(f.h.pool, f.h.keyRing), Egress: leases, ID: "recipient-accept-test", Joiner: func(context.Context, *http.Client, task.JoinTarget) (platform.Joiner, error) { return adapter, nil }, RecipientJoiner: func(*http.Client) platform.RotationCandidateJoiner { return adapter }, DeliveryAdapter: func(*http.Client, platform.Credentials) (platform.DeliveryAdapter, error) {
				t.Fatal("接受邀请不允许获取 OAuth 凭据")
				return nil, nil
			}}
			processed, runErr := worker.RunOnce(ctx)
			if !processed {
				t.Fatalf("没有执行接受邀请任务：%v", runErr)
			}
			var memberships, assets, oauthTasks int
			if err = f.h.pool.QueryRow(ctx, `SELECT (SELECT count(*) FROM tsw_batch_memberships WHERE batch_id=$1),(SELECT count(*) FROM tsw_oauth_assets a JOIN tsw_batch_memberships m ON m.id=a.membership_id WHERE m.batch_id=$1),(SELECT count(*) FROM tsw_tasks WHERE task_type='oauth_generate')`, f.batch).Scan(&memberships, &assets, &oauthTasks); err != nil {
				t.Fatal(err)
			}
			success := scenario == "success" || scenario == "old-oauth-attempt"
			if success && (memberships != 1 || adapter.requests != 1 || adapter.accepts != 1) {
				t.Fatalf("入群未完成：members=%d request=%d accept=%d error=%v", memberships, adapter.requests, adapter.accepts, runErr)
			}
			if !success && memberships != 0 {
				t.Fatal("未确认成员被当作入群成功")
			}
			if assets != 0 || oauthTasks != 0 {
				t.Fatalf("创建了 OAuth 任务或资产：%d %d", assets, oauthTasks)
			}
			if scenario == "wrong-identity" && (adapter.requests != 0 || adapter.accepts != 0) {
				t.Fatal("错误账号身份接受了邀请")
			}
			if success {
				view := ownershipView(t, f)
				if view.JoinedCount != 1 || view.EligibleCount != 1 {
					t.Fatalf("无需等待 OAuth 就应能授权所有者：%+v", view)
				}
				if scenario == "success" {
					grant := ownershipRequest(t, f, http.MethodPost, ownerGrantBody(f, "grant-after-accept", f.target))
					if grant.Code != 202 {
						t.Fatalf("入群后所有者授权未启动：%d %s", grant.Code, grant.Body.String())
					}
					runOwnerGrant(t, f, &ownerRolesFixture{role: "standard-user", motherRole: "account-owner", memberID: "child-member", accepted: true})
					if result := ownershipView(t, f); result.OwnerCount != 1 {
						t.Fatalf("入群后所有者身份未确认：%+v", result)
					}
				}
			}
			if scenario == "uncertain-request" {
				seatExec(t, f, `UPDATE tsw_tasks SET status='failed',finished_at=now() WHERE task_type='join_reconcile'`)
				w = acceptanceRequest(t, f, "accept-reconcile-original")
				if w.Code != 202 {
					t.Fatal(w.Body.String())
				}
				_, _ = worker.RunOnce(ctx)
				if adapter.requests != 1 || adapter.accepts != 0 {
					t.Fatal("不确定请求被重放")
				}
			}
		})
	}
}

func TestAccountOccupancyFiltersInvitationsAcrossSpaces(t *testing.T) {
	f := ownerGrantFixture(t, "account-owner", "pending_invite", "")
	// 即使旧 OAuth 失败，已确认邀请仍然占用此账号。
	seatExec(t, f, `UPDATE tsw_operation_targets SET status='failed',diagnostic_code='oauth_authorize_failed',completed_at=now() WHERE target_account_id=$1`, f.target)
	list := func(available bool) ownerapi.TargetAccountList {
		r := httptest.NewRequest("GET", "/accounts", nil)
		r.AddCookie(&http.Cookie{Name: auth.SessionCookieName, Value: f.session})
		w := httptest.NewRecorder()
		f.h.listTargetAccounts(w, r, ownerapi.ListTargetAccountsParams{InvitationAvailable: &available})
		if w.Code != 200 {
			t.Fatalf("账号列表：%d %s", w.Code, w.Body.String())
		}
		var result ownerapi.TargetAccountList
		if json.Unmarshal(w.Body.Bytes(), &result) != nil {
			t.Fatal("无法解析账号列表")
		}
		return result
	}
	all := list(false)
	found := false
	for _, item := range all.Items {
		if item.Id == f.target {
			found = true
			if item.CanInvite == nil || *item.CanInvite || item.WorkspaceAssignments == nil || len(*item.WorkspaceAssignments) != 1 || (*item.WorkspaceAssignments)[0].WorkspaceId != f.workspace {
				t.Fatalf("空间归属未显示：%+v", item)
			}
		}
	}
	if !found {
		t.Fatal("账号归属列表遗漏目标")
	}
	for _, item := range list(true).Items {
		if item.Id == f.target {
			t.Fatal("已邀请账号出现在可邀请列表中")
		}
	}
	otherSpace, otherMother, binding, batch := uuid.New(), uuid.New(), uuid.New(), uuid.New()
	seatExec(t, f, `INSERT INTO tsw_mother_accounts(id,display_name)VALUES($1,'其他母号')`, otherMother)
	seatExec(t, f, `INSERT INTO tsw_workspaces(id,display_name,platform_workspace_id)VALUES($1,'其他空间',$1::uuid::text)`, otherSpace)
	seatExec(t, f, `INSERT INTO tsw_mother_workspace_bindings(id,mother_account_id,workspace_id)VALUES($1,$2,$3)`, binding, otherMother, otherSpace)
	seatExec(t, f, `INSERT INTO tsw_batches(id,binding_id,sequence_no,status)VALUES($1,$2,1,'planned')`, batch, binding)
	seatExec(t, f, `INSERT INTO tsw_batch_targets(batch_id,target_account_id,ordinal)VALUES($1,$2,1)`, batch, f.target)
	original, count, err := joinAccountConflict(t.Context(), f.h.pool, ownerapi.Batch{Id: batch, WorkspaceId: otherSpace})
	if err != nil || count != 1 || original != f.batch.String() {
		t.Fatalf("跨空间重复邀请未被拦截：%s %d %v", original, count, err)
	}
	// 单纯回到失败状态不能解除占用。
	tx, err := f.h.pool.Begin(t.Context())
	if err != nil {
		t.Fatal(err)
	}
	defer tx.Rollback(t.Context())
	if !errors.Is(checkTargetOccupancy(t.Context(), tx, []uuid.UUID{f.target}, nil), errTargetOccupied) {
		t.Fatal("准备阶段没有拦截已占用账号")
	}
}
