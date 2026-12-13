//go:build integration

package runtime

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"net/http/httptest"
	"sync"
	"testing"
	"time"

	"github.com/google/uuid"
	"github.com/jackc/pgx/v5"
	"github.com/xft0202/Apophis-TeamSeatWatch/internal/auth"
	"github.com/xft0202/Apophis-TeamSeatWatch/internal/egress"
	"github.com/xft0202/Apophis-TeamSeatWatch/internal/generated/ownerapi"
	"github.com/xft0202/Apophis-TeamSeatWatch/internal/platform"
)

func ownerGrantFixture(t *testing.T, motherRole, childKind, childRole string) premiumFixture {
	t.Helper()
	f := operationFixtureWithSeatCapacity(t, "default", 5, 1, 0)
	ctx := t.Context()
	var next int64
	err := f.h.pool.QueryRow(ctx, `INSERT INTO tsw_workspace_verifications(workspace_id,mother_account_id,discovery_run_id,session_generation,secret_revision,token_attempt,token_exchange_id,source,outcome,permission,completeness,observed_at,expires_at,active_until,seat_limit,member_count,pending_invite_count,seat_type_counts,seat_entitlements)
 SELECT workspace_id,mother_account_id,discovery_run_id,session_generation,secret_revision,token_attempt,token_exchange_id,source,outcome,permission,completeness,now(),expires_at,active_until,seat_limit,member_count+CASE WHEN $2='member' THEN 1 ELSE 0 END,pending_invite_count+CASE WHEN $2='pending_invite' THEN 1 ELSE 0 END,jsonb_build_object('default',member_count+CASE WHEN $2='member' THEN 1 ELSE 0 END,'prolite',0),seat_entitlements FROM tsw_workspace_verifications WHERE id=$1 RETURNING id`, f.verification, childKind).Scan(&next)
	if err != nil {
		t.Fatal(err)
	}
	seatExec(t, f, `INSERT INTO tsw_workspace_verification_entries(verification_id,kind,identifier,identifier_hmac,identifier_key_version,status,role,platform_member_id,seat_type) SELECT $1,kind,identifier,identifier_hmac,identifier_key_version,status,$3,platform_member_id,seat_type FROM tsw_workspace_verification_entries WHERE verification_id=$2`, next, f.verification, motherRole)
	if childKind == "member" {
		seatExec(t, f, `INSERT INTO tsw_workspace_verification_entries(verification_id,kind,identifier,identifier_hmac,identifier_key_version,status,role,platform_member_id,seat_type) VALUES($1,'member','candidate@premium.test',decode(repeat('b1',32),'hex'),1,'listed',$2,'child-member','default')`, next, childRole)
	} else {
		seatExec(t, f, `INSERT INTO tsw_workspace_verification_entries(verification_id,kind,identifier,identifier_hmac,identifier_key_version,status,seat_type) VALUES($1,'pending_invite','candidate@premium.test',decode(repeat('b1',32),'hex'),1,'pending','default')`, next)
	}
	f.verification = next
	seatExec(t, f, `UPDATE tsw_batches SET status='joining',planned_at=NULL WHERE id=$1`, f.batch)
	op := uuid.New()
	seatExec(t, f, `INSERT INTO tsw_operations(id,owner_id,workspace_id,batch_id,operation_type,idempotency_key,request_hash,input_snapshot,correlation_id) SELECT $1,id,$2,$3,'join','owner-grant-invitation',decode(repeat('11',32),'hex'),jsonb_build_object('seat_type','default','verification_id',$4::bigint),'owner-grant-test' FROM tsw_owners LIMIT 1`, op, f.workspace, f.batch, f.verification)
	seatExec(t, f, `INSERT INTO tsw_operation_targets(operation_id,target_account_id,ordinal,status,invitation_confirmed_at) VALUES($1,$2,1,'invited',now())`, op, f.target)
	return f
}

func ownershipRequest(t *testing.T, f premiumFixture, method string, body any) *httptest.ResponseRecorder {
	t.Helper()
	payload, _ := json.Marshal(body)
	r := httptest.NewRequest(method, "/ownership", bytes.NewReader(payload))
	r.Header.Set("Origin", "https://owner.test")
	r.Header.Set(auth.CSRFHeaderName, f.csrf)
	r.AddCookie(&http.Cookie{Name: auth.CSRFCookieName, Value: f.csrf})
	r.AddCookie(&http.Cookie{Name: auth.SessionCookieName, Value: f.session})
	w := httptest.NewRecorder()
	if method == http.MethodGet {
		f.h.GetBatchMemberOwnership(w, r, f.batch)
	} else {
		f.h.CreateBatchOwnerGrant(w, r, f.batch, ownerapi.CreateBatchOwnerGrantParams{})
	}
	return w
}

func ownershipView(t *testing.T, f premiumFixture) ownerapi.BatchMemberOwnership {
	t.Helper()
	w := ownershipRequest(t, f, http.MethodGet, nil)
	if w.Code != 200 {
		t.Fatalf("成员状态：%d %s", w.Code, w.Body.String())
	}
	var view ownerapi.BatchMemberOwnership
	if json.Unmarshal(w.Body.Bytes(), &view) != nil {
		t.Fatal("成员状态无法解析")
	}
	return view
}

func ownerGrantBody(f premiumFixture, key string, ids ...uuid.UUID) map[string]any {
	return map[string]any{"requestId": key, "confirmed": true, "verificationId": f.verification, "targetAccountIds": ids}
}

type ownerRolesFixture struct {
	calls                      int
	role, motherRole, memberID string
	accepted                   bool
	lostResponse               bool
	keepRole                   bool
	staleReads, failedReads    int
}

func (a *ownerRolesFixture) SnapshotWorkspaceMembers(context.Context, platform.WorkspaceAccess, string) (platform.ExactMemberSnapshot, error) {
	role := a.role
	if a.calls > 0 && a.failedReads > 0 {
		a.failedReads--
		return platform.ExactMemberSnapshot{}, errors.New("模拟平台成员列表暂时不可用")
	}
	if a.calls > 0 && a.staleReads > 0 {
		a.staleReads--
		role = "standard-user"
	}
	members := []platform.Member{{Kind: "member", Identifier: "mother@premium.test", PlatformMemberID: "mother-member", Role: a.motherRole, Status: "listed", SeatType: "default"}, {Kind: "member", Identifier: "candidate@premium.test", PlatformMemberID: a.memberID, Role: role, Status: "listed", SeatType: "default"}}
	return platform.ExactMemberSnapshot{Fact: platform.Result{Members: members, Completeness: platform.Complete, Outcome: platform.OutcomeOperational, ObservedAt: time.Now()}, DeclaredMemberCount: 2}, nil
}
func (a *ownerRolesFixture) GrantWorkspaceOwner(context.Context, platform.WorkspaceAccess, string, string) (platform.OwnerRoleMutation, error) {
	a.calls++
	if !a.keepRole {
		a.role = "account-owner"
	}
	if a.lostResponse {
		return platform.OwnerRoleMutation{MayHaveEffect: true}, errors.New("模拟响应丢失")
	}
	return platform.OwnerRoleMutation{HTTPStatus: 200, Accepted: a.accepted, MayHaveEffect: true}, nil
}

func runOwnerGrant(t *testing.T, f premiumFixture, adapter *ownerRolesFixture) {
	t.Helper()
	f.h.workspaceOwnerRoles = func(*http.Client) platform.WorkspaceOwnerRoles { return adapter }
	router, err := egress.New(egress.Config{Mode: egress.ModeDirect})
	if err != nil {
		t.Fatal(err)
	}
	defer router.CloseIdleConnections()
	manager, err := egress.NewLeaseManager(router, egress.Admission{})
	if err != nil {
		t.Fatal(err)
	}
	lease, err := manager.Acquire(t.Context())
	if err != nil {
		t.Fatal(err)
	}
	defer lease.Release()
	processed, err := f.h.processOwnerGrant(t.Context(), lease)
	if err != nil || !processed {
		t.Fatalf("授权执行：processed=%t error=%v", processed, err)
	}
}

func TestOwnerGrantRequiresJoinedSelectedMembersAndMotherOwner(t *testing.T) {
	for _, scenario := range []string{"pending", "mother-admin", "foreign-account", "stale-verification"} {
		t.Run(scenario, func(t *testing.T) {
			motherRole, kind := "account-owner", "member"
			if scenario == "pending" {
				kind = "pending_invite"
			}
			if scenario == "mother-admin" {
				motherRole = "account-admin"
			}
			f := ownerGrantFixture(t, motherRole, kind, "standard-user")
			view := ownershipView(t, f)
			if scenario == "pending" && (view.JoinedCount != 0 || view.EligibleCount != 0 || view.PendingCount != 1) {
				t.Fatalf("邀请不能冒充已入群：%+v", view)
			}
			ids := []uuid.UUID{f.target}
			if scenario == "foreign-account" {
				ids = []uuid.UUID{uuid.New()}
			}
			body := ownerGrantBody(f, "test-owner-grant", ids...)
			if scenario == "stale-verification" {
				body["verificationId"] = f.verification - 1
			}
			w := ownershipRequest(t, f, http.MethodPost, body)
			want := 422
			if scenario == "mother-admin" || scenario == "stale-verification" {
				want = 409
			}
			if w.Code != want {
				t.Fatalf("越界授权：%d %s", w.Code, w.Body.String())
			}
			var count int
			f.h.pool.QueryRow(t.Context(), `SELECT count(*) FROM tsw_workspace_owner_grants`).Scan(&count)
			if count != 0 {
				t.Fatal("无效请求创建了授权任务")
			}
		})
	}
}

func TestOwnerGrantReadsBackRoleAndDoesNotUseChildOAuth(t *testing.T) {
	for _, scenario := range []string{"confirmed", "already-owner", "http-success-without-role", "lost-response-with-confirmation", "mother-role-drift", "member-identity-drift", "crash-before-reconcile"} {
		t.Run(scenario, func(t *testing.T) {
			f := ownerGrantFixture(t, "account-owner", "member", "standard-user")
			initial := ownershipView(t, f)
			if initial.EligibleCount != 1 || !initial.CanGrant {
				t.Fatalf("成员应可授权：%+v", initial)
			}
			body := ownerGrantBody(f, "owner-grant-idempotent", f.target)
			for n := 0; n < 2; n++ {
				w := ownershipRequest(t, f, http.MethodPost, body)
				if w.Code != 202 {
					t.Fatalf("授权/重放：%d %s", w.Code, w.Body.String())
				}
			}
			adapter := &ownerRolesFixture{role: "standard-user", motherRole: "account-owner", memberID: "child-member", accepted: true}
			switch scenario {
			case "already-owner":
				adapter.role = "account-owner"
			case "http-success-without-role":
				adapter.keepRole = true
			case "lost-response-with-confirmation":
				adapter.lostResponse = true
			case "mother-role-drift":
				adapter.motherRole = "account-admin"
			case "member-identity-drift":
				adapter.memberID = "another-member"
			case "crash-before-reconcile":
				seatExec(t, f, `UPDATE tsw_workspace_owner_grant_items SET status='running',may_have_effect=true,lease_token=gen_random_uuid(),lease_expires_at=now()-interval '1 minute'`)
			}
			runOwnerGrant(t, f, adapter)
			if scenario == "http-success-without-role" || scenario == "crash-before-reconcile" {
				for retry := 0; retry < 5; retry++ {
					view := ownershipView(t, f)
					if view.ActiveCount != 1 {
						t.Fatalf("待确认任务应继续自动核对：%+v", view)
					}
					seatExec(t, f, `UPDATE tsw_workspace_owner_grant_items SET next_attempt_at=now()-interval '1 second' WHERE status='queued'`)
					runOwnerGrant(t, f, adapter)
				}
			}
			view := ownershipView(t, f)
			confirmed := scenario == "confirmed" || scenario == "already-owner" || scenario == "lost-response-with-confirmation"
			if confirmed && (view.OwnerCount != 1 || view.Targets[0].Status != "owner") {
				t.Fatalf("角色没有按回读确认：%+v", view)
			}
			if !confirmed && view.OwnerCount != 0 {
				t.Fatal("未确认的角色被当作成功")
			}
			wantCalls := 1
			if scenario == "already-owner" || scenario == "mother-role-drift" || scenario == "member-identity-drift" || scenario == "crash-before-reconcile" {
				wantCalls = 0
			}
			if adapter.calls != wantCalls {
				t.Fatalf("意外写入次数：%d", adapter.calls)
			}
			var tasks, sessions, grants, audits int
			f.h.pool.QueryRow(t.Context(), `SELECT (SELECT count(*) FROM tsw_tasks WHERE task_type IN ('join','oauth_generate')),(SELECT count(*) FROM tsw_target_personal_sessions WHERE target_account_id=$1),(SELECT count(*) FROM tsw_workspace_owner_grants),(SELECT count(*) FROM tsw_audit_events WHERE event_type IN ('workspace.owner_grant_authorized','workspace.owner_grant_settled'))`, f.target).Scan(&tasks, &sessions, &grants, &audits)
			if tasks != 0 || sessions != 0 || grants != 1 || audits != 2 || view.ActiveCount != 0 {
				t.Fatalf("授权不应登录子号或重复执行：tasks=%d sessions=%d grants=%d audits=%d active=%d", tasks, sessions, grants, audits, view.ActiveCount)
			}
		})
	}
}

func TestOwnerGrantAutomaticallyConfirmsDelayedRolesWithoutRepeatingMutation(t *testing.T) {
	for _, scenario := range []string{"delayed-role", "temporary-read-error", "restart-after-write"} {
		t.Run(scenario, func(t *testing.T) {
			f := ownerGrantFixture(t, "account-owner", "member", "standard-user")
			w := ownershipRequest(t, f, http.MethodPost, ownerGrantBody(f, "automatic-confirmation", f.target))
			if w.Code != http.StatusAccepted {
				t.Fatalf("创建授权失败：%s", w.Body.String())
			}
			adapter := &ownerRolesFixture{role: "standard-user", motherRole: "account-owner", memberID: "child-member", accepted: true}
			if scenario == "temporary-read-error" {
				adapter.failedReads = 2
			} else {
				adapter.staleReads = 2
			}
			runOwnerGrant(t, f, adapter)
			view := ownershipView(t, f)
			if view.OwnerCount != 0 || view.ActiveCount != 1 || view.Targets[0].DiagnosticCode == nil || *view.Targets[0].DiagnosticCode != "owner_grant_verifying" {
				t.Fatalf("更新延迟应显示自动核对中：%+v", view)
			}
			// 下次时间未到不占用工作线程，更不能再次发送角色变更。
			if _, err := f.h.claimOwnerGrant(t.Context()); !errors.Is(err, pgx.ErrNoRows) {
				t.Fatalf("提前领取等待中的核对任务：%v", err)
			}
			for retry := 0; retry < 2; retry++ {
				if scenario == "restart-after-write" && retry == 0 {
					seatExec(t, f, `UPDATE tsw_workspace_owner_grant_items SET status='running',lease_token=gen_random_uuid(),lease_expires_at=now()-interval '1 second'`)
				} else {
					seatExec(t, f, `UPDATE tsw_workspace_owner_grant_items SET next_attempt_at=now()-interval '1 second'`)
				}
				runOwnerGrant(t, f, adapter)
			}
			view = ownershipView(t, f)
			if view.OwnerCount != 1 || view.ActiveCount != 0 || adapter.calls != 1 {
				t.Fatalf("自动核对应成功且只写一次：owners=%d active=%d writes=%d", view.OwnerCount, view.ActiveCount, adapter.calls)
			}
		})
	}
}

func TestOwnerGrantSerializesMembersInTheSameWorkspace(t *testing.T) {
	f := ownerGrantFixture(t, "account-owner", "member", "standard-user")
	w := ownershipRequest(t, f, http.MethodPost, ownerGrantBody(f, "serial-members-test", f.target))
	if w.Code != http.StatusAccepted {
		t.Fatalf("创建授权失败：%s", w.Body.String())
	}
	second := uuid.New()
	seatExec(t, f, `INSERT INTO tsw_target_accounts(id,identifier,identifier_hmac,identifier_key_version,display_label) VALUES($1,'second@example.test',digest('second@example.test','sha256'),1,'second')`, second)
	seatExec(t, f, `INSERT INTO tsw_workspace_owner_grant_items(grant_id,target_account_id,platform_member_id) SELECT id,$1,'second-member' FROM tsw_workspace_owner_grants`, second)
	type claim struct {
		item ownerGrantItem
		err  error
	}
	results := make(chan claim, 6)
	start := make(chan struct{})
	var group sync.WaitGroup
	for n := 0; n < 6; n++ {
		group.Add(1)
		go func() {
			defer group.Done()
			<-start
			item, err := f.h.claimOwnerGrant(t.Context())
			results <- claim{item, err}
		}()
	}
	close(start)
	group.Wait()
	close(results)
	var first ownerGrantItem
	count := 0
	for result := range results {
		if result.err == nil {
			count++
			first = result.item
		} else if !errors.Is(result.err, pgx.ErrNoRows) {
			t.Fatal(result.err)
		}
	}
	if count != 1 {
		t.Fatalf("同一空间只能有一个正在执行的授权，实际为 %d", count)
	}
	if err := f.h.finishOwnerGrant(t.Context(), first, "succeeded", "", nil); err != nil {
		t.Fatal(err)
	}
	if _, err := f.h.claimOwnerGrant(t.Context()); err != nil {
		t.Fatalf("前一个成员处理完成后应能继续：%v", err)
	}
}

func TestDirectImportedSelectionSupportsUnassignedAndCrossBatchAccounts(t *testing.T) {
	f := operationFixtureWithSeatCapacity(t, "default", 5, 1, 0)
	other, unassigned, firstSource, secondSource := uuid.New(), uuid.New(), uuid.New(), uuid.New()
	seatExec(t, f, `INSERT INTO tsw_standby_child_batches(id,name) VALUES($1,'来源甲'),($2,'来源乙')`, firstSource, secondSource)
	for index, id := range []uuid.UUID{other, unassigned} {
		identifier := []string{"cross-batch@example.test", "unassigned@example.test"}[index]
		seatExec(t, f, `INSERT INTO tsw_target_accounts(id,identifier,identifier_hmac,identifier_key_version,display_label) VALUES($1,$2,digest($2,'sha256'),1,$2)`, id, identifier)
		seatExec(t, f, `INSERT INTO tsw_target_credentials(target_account_id,password_secret,totp_secret,material_status,materials_sealed) SELECT $1,password_secret,totp_secret,material_status,materials_sealed FROM tsw_target_credentials WHERE target_account_id=$2`, id, f.target)
	}
	seatExec(t, f, `INSERT INTO tsw_standby_child_memberships(target_account_id,batch_id) VALUES($1,$2),($3,$4)`, f.target, firstSource, other, secondSource)
	d := draftResult(t, operationDraftRequest(t, f.h, f.session, f.csrf, "POST", nil), 200)
	change := func(fields map[string]any) {
		fields["expectedVersion"] = d.Version
		d = draftResult(t, operationDraftRequest(t, f.h, f.session, f.csrf, "PATCH", fields), 200)
	}
	change(map[string]any{"choice": "mother", "motherAccountId": f.mother})
	change(map[string]any{"choice": "workspace", "workspaceId": f.workspace})
	change(map[string]any{"choice": "children", "children": []map[string]any{{"accountId": f.target, "membershipVersion": 1}, {"accountId": other, "membershipVersion": 1}, {"accountId": unassigned, "membershipVersion": 0}}})
	if d.BatchId != nil || !d.BatchCurrent || len(d.Children) != 3 {
		t.Fatalf("未分批账号无法直接选择：%+v", d)
	}
	var binding uuid.UUID
	f.h.pool.QueryRow(t.Context(), `SELECT binding_id FROM tsw_batches WHERE id=$1`, f.batch).Scan(&binding)
	body, _ := json.Marshal(map[string]any{"expectedVersion": d.Version, "bindingId": binding})
	r := httptest.NewRequest("POST", "/prepare", bytes.NewReader(body))
	r.Header.Set("Origin", "https://owner.test")
	r.Header.Set(auth.CSRFHeaderName, f.csrf)
	r.AddCookie(&http.Cookie{Name: auth.CSRFCookieName, Value: f.csrf})
	r.AddCookie(&http.Cookie{Name: auth.SessionCookieName, Value: f.session})
	w := httptest.NewRecorder()
	f.h.PrepareOperationDraft(w, r, ownerapi.PrepareOperationDraftParams{})
	if w.Code != 200 {
		t.Fatalf("自选账号计划：%d %s", w.Code, w.Body.String())
	}
	var result ownerapi.Batch
	if json.Unmarshal(w.Body.Bytes(), &result) != nil || result.SourceBatchId != nil || result.SourceBatchName == nil || *result.SourceBatchName != "自选账号" || result.PlannedAt != nil {
		t.Fatalf("自选账号计划异常：%s", w.Body.String())
	}
	if result.TargetCount != 3 {
		t.Fatal("跨批次所选账号未全部保存")
	}
	var unchanged int
	if err := f.h.pool.QueryRow(t.Context(), `SELECT count(*) FROM tsw_standby_child_memberships WHERE (target_account_id=$1 AND batch_id=$2) OR (target_account_id=$3 AND batch_id=$4)`, f.target, firstSource, other, secondSource).Scan(&unchanged); err != nil || unchanged != 2 {
		t.Fatal("直接邀请不应移动账号的原批次归属")
	}
	replay := httptest.NewRequest("POST", "/prepare", bytes.NewReader(body))
	replay.Header = r.Header.Clone()
	replayed := httptest.NewRecorder()
	f.h.PrepareOperationDraft(replayed, replay, ownerapi.PrepareOperationDraftParams{})
	if replayed.Code != 200 {
		t.Fatalf("响应丢失后应恢复同一自选计划：%d %s", replayed.Code, replayed.Body.String())
	}
}
