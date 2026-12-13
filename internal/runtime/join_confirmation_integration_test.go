//go:build integration

package runtime

import (
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"net/http"
	"strings"
	"testing"
	"time"

	"github.com/google/uuid"
	"github.com/jackc/pgx/v5"
	"github.com/xft0202/Apophis-TeamSeatWatch/internal/accountsession"
	"github.com/xft0202/Apophis-TeamSeatWatch/internal/egress"
	"github.com/xft0202/Apophis-TeamSeatWatch/internal/platform"
	"github.com/xft0202/Apophis-TeamSeatWatch/internal/task"
)

func confirmationWorker(t *testing.T, f premiumFixture, adapter platform.Joiner) *task.Worker {
	t.Helper()
	router, err := egress.New(egress.Config{Mode: egress.ModeDirect})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(router.CloseIdleConnections)
	leases, err := egress.NewLeaseManager(router, egress.Admission{})
	if err != nil {
		t.Fatal(err)
	}
	worker := &task.Worker{Store: task.NewStore(f.h.pool, f.h.keyRing), Egress: leases, ID: "confirmation-test", Joiner: func(context.Context, *http.Client, task.JoinTarget) (platform.Joiner, error) { return adapter, nil }}
	if recipient, ok := adapter.(platform.RotationCandidateJoiner); ok {
		worker.RecipientJoiner = func(*http.Client) platform.RotationCandidateJoiner { return recipient }
	}
	worker.DeliveryAdapter = func(*http.Client, platform.Credentials) (platform.DeliveryAdapter, error) {
		t.Fatal("本流程不能启动 OAuth")
		return nil, nil
	}
	return worker
}

func runConfirmation(t *testing.T, f premiumFixture, worker *task.Worker) {
	t.Helper()
	seatExec(t, f, `UPDATE tsw_tasks SET available_at=now()-interval '1 second' WHERE status IN ('queued','retry_wait')`)
	processed, err := worker.RunOnce(t.Context())
	if !processed || err != nil && !errors.Is(err, task.ErrAttemptFailed) {
		t.Fatalf("处理未完成 processed=%t err=%v", processed, err)
	}
}

func saveRecipientConfirmationSession(t *testing.T, f premiumFixture) {
	t.Helper()
	claims, _ := json.Marshal(map[string]any{"email": "candidate@premium.test", "exp": time.Now().Add(time.Hour).Unix(), "https://api.openai.com/auth": map[string]any{"client_id": "app_X8zY6vW2pQ9tR3dE7nK1jL5gH", "chatgpt_account_id": "personal-account", "chatgpt_user_id": "child-member", "chatgpt_plan_type": "free", "scp": strings.Fields("openid email profile offline_access model.request model.read organization.read organization.write"), "amr": []string{"urn:openai:amr:otp_totp"}}, "https://api.openai.com/mfa": map[string]any{"required": "yes"}})
	session := platform.PersonalSession{AccessToken: "header." + base64.RawURLEncoding.EncodeToString(claims) + ".signature", DeviceID: "device", ExpiresAt: time.Now().Add(time.Hour), Cookies: []platform.SessionCookie{{Name: "__Secure-next-auth.session-token", Value: "saved-cookie"}}}
	version, nonce, sealed, err := accountsession.Seal("target", f.h.keyRing, f.target, 1, session)
	if err != nil {
		t.Fatal(err)
	}
	seatExec(t, f, `INSERT INTO tsw_target_personal_access(target_account_id,secret_revision,status)VALUES($1,1,'ready')`, f.target)
	seatExec(t, f, `INSERT INTO tsw_target_personal_sessions(target_account_id,secret_revision,attempt,generation,key_version,nonce,sealed_session,expires_at)VALUES($1,1,1,$2,$3,$4,$5,$6)`, f.target, uuid.New(), version, nonce, sealed, session.ExpiresAt)
}

func TestRecipientConfirmationHandlesDelayReadFailureAndRestart(t *testing.T) {
	for _, scenario := range []string{"delayed-member", "temporary-read-failure", "preflight-read-failure", "request-before-send-failure", "accept-before-send-failure", "unsent-retries-exhausted", "restart-after-request", "restart-after-accept", "never-confirmed"} {
		t.Run(scenario, func(t *testing.T) {
			f := ownerGrantFixture(t, "account-owner", "pending_invite", "")
			saveRecipientConfirmationSession(t, f)
			if w := acceptanceRequest(t, f, "confirmation-accept"); w.Code != 202 {
				t.Fatal(w.Body.String())
			}
			adapter := &recipientAcceptanceFixture{}
			switch scenario {
			case "delayed-member":
				adapter.delayedReads = 2
			case "temporary-read-failure":
				adapter.joinedReadErrors = 2
			case "preflight-read-failure":
				adapter.readErrors = 1
			case "request-before-send-failure":
				adapter.requestPreflightErrors = 1
			case "accept-before-send-failure":
				adapter.acceptPreflightErrors = 1
			case "unsent-retries-exhausted":
				adapter.acceptPreflightErrors = 100
			case "restart-after-request", "restart-after-accept":
				seatExec(t, f, `UPDATE tsw_operation_targets SET recipient_request_sent=true,recipient_request_confirmed=true,recipient_subject_id='child-member',recipient_accept_sent=$1`, scenario == "restart-after-accept")
				seatExec(t, f, `UPDATE tsw_tasks SET status='running',attempt_count=1,lease_owner='lost-worker',lease_token=gen_random_uuid(),lease_expires_at=now()-interval '1 second' WHERE task_type='join'`)
				adapter.joined = scenario == "restart-after-accept"
			case "never-confirmed":
				adapter.delayedReads = 100
			}
			worker := confirmationWorker(t, f, adapter)
			for n := 0; n < 9; n++ {
				var active int
				if err := f.h.pool.QueryRow(t.Context(), `SELECT count(*) FROM tsw_tasks WHERE status IN ('queued','running','retry_wait')`).Scan(&active); err != nil {
					t.Fatal(err)
				}
				if active == 0 {
					break
				}
				runConfirmation(t, f, worker)
				view := ownershipView(t, f)
				if view.AcceptanceActiveCount != nil && *view.AcceptanceActiveCount > 0 && view.Targets[0].AcceptanceStatus != nil && *view.Targets[0].AcceptanceStatus != "running" {
					t.Fatal("后台核对任务未显示为处理中")
				}
			}
			view := ownershipView(t, f)
			if scenario == "never-confirmed" || scenario == "unsent-retries-exhausted" {
				if view.JoinedCount != 0 || view.AcceptanceActiveCount == nil || *view.AcceptanceActiveCount != 0 {
					t.Fatalf("耗尽后应保留未确认结果：%+v", view)
				}
			} else if view.JoinedCount != 1 || view.EligibleCount != 1 {
				t.Fatalf("自动确认入群失败：%+v", view)
			}
			wantRequests, wantAccepts := 1, 1
			if scenario == "restart-after-request" {
				wantRequests = 0
			}
			if scenario == "restart-after-accept" {
				wantRequests, wantAccepts = 0, 0
			}
			if scenario == "unsent-retries-exhausted" {
				wantAccepts = 0
				var sent bool
				if err := f.h.pool.QueryRow(t.Context(), `SELECT recipient_accept_sent FROM tsw_operation_targets WHERE target_account_id=$1`, f.target).Scan(&sent); err != nil || sent {
					t.Fatalf("未发送步骤不应保持已发送标记：%t %v", sent, err)
				}
			}
			if adapter.requests != wantRequests || adapter.accepts != wantAccepts {
				t.Fatalf("发生重复写入：request=%d accept=%d", adapter.requests, adapter.accepts)
			}
			var assets int
			if err := f.h.pool.QueryRow(t.Context(), `SELECT count(*) FROM tsw_oauth_assets a JOIN tsw_batch_memberships m ON m.id=a.membership_id WHERE m.batch_id=$1`, f.batch).Scan(&assets); err != nil || assets != 0 {
				t.Fatalf("不应生成 OAuth 资产：%d %v", assets, err)
			}
		})
	}
}

type invitationConfirmationFixture struct{ calls, writes, absentReads, readErrors, preflightErrors int }

func (a *invitationConfirmationFixture) Invite(context.Context, string, string) (platform.JoinAttemptResult, error) {
	a.calls++
	if a.preflightErrors > 0 {
		a.preflightErrors--
		return platform.JoinAttemptResult{}, errors.New("发送前读取失败")
	}
	a.writes++
	return platform.JoinAttemptResult{HTTPStatus: 200, RequestSent: true, RequestMayHaveEffect: true, ErrorCode: "invitation_unconfirmed"}, nil
}
func (a *invitationConfirmationFixture) VerifyMembership(context.Context, string, string, string) (platform.MembershipResult, error) {
	if a.readErrors > 0 {
		a.readErrors--
		return platform.MembershipResult{}, errors.New("列表暂不可读")
	}
	pending := true
	if a.absentReads > 0 {
		a.absentReads--
		pending = false
	}
	return platform.MembershipResult{Complete: true, InvitationListComplete: true, InvitationPresent: pending, InvitationSeatType: "default"}, nil
}

func TestInvitationConfirmationRetriesCompleteAbsenceWithoutResending(t *testing.T) {
	for _, scenario := range []string{"delayed-invitation", "temporary-read-failure", "preflight-failure", "unsent-retries-exhausted", "never-confirmed"} {
		t.Run(scenario, func(t *testing.T) {
			f := ownerGrantFixture(t, "account-owner", "pending_invite", "")
			seatExec(t, f, `UPDATE tsw_operation_targets SET status='queued',invitation_confirmed_at=NULL,completed_at=NULL WHERE target_account_id=$1 AND operation_id IN (SELECT id FROM tsw_operations WHERE batch_id=$2)`, f.target, f.batch)
			seatExec(t, f, `INSERT INTO tsw_tasks(operation_target_id,workspace_id,target_account_id,task_type,dedupe_key,input_snapshot,correlation_id,max_attempts) SELECT id,$1,$2,'join','invite-confirmation','{}','invite-test',3 FROM tsw_operation_targets WHERE target_account_id=$2 AND operation_id IN (SELECT id FROM tsw_operations WHERE batch_id=$3)`, f.workspace, f.target, f.batch)
			adapter := &invitationConfirmationFixture{absentReads: 2}
			if scenario == "temporary-read-failure" {
				adapter.readErrors = 2
			}
			if scenario == "preflight-failure" {
				adapter.preflightErrors = 1
			}
			if scenario == "unsent-retries-exhausted" {
				adapter.preflightErrors = 100
			}
			if scenario == "never-confirmed" {
				adapter.absentReads = 100
			}
			worker := confirmationWorker(t, f, adapter)
			for n := 0; n < 9; n++ {
				var active int
				if err := f.h.pool.QueryRow(t.Context(), `SELECT count(*) FROM tsw_tasks WHERE status IN ('queued','running','retry_wait')`).Scan(&active); err != nil {
					t.Fatal(err)
				}
				if active == 0 {
					break
				}
				runConfirmation(t, f, worker)
			}
			var confirmed bool
			var status string
			if err := f.h.pool.QueryRow(t.Context(), `SELECT invitation_confirmed_at IS NOT NULL,status FROM tsw_operation_targets WHERE target_account_id=$1 AND operation_id IN (SELECT id FROM tsw_operations WHERE batch_id=$2)`, f.target, f.batch).Scan(&confirmed, &status); err != nil {
				t.Fatal(err)
			}
			wantWrites := 1
			if scenario == "unsent-retries-exhausted" {
				wantWrites = 0
				var sent bool
				if err := f.h.pool.QueryRow(t.Context(), `SELECT platform_request_may_have_reached FROM tsw_operation_targets WHERE target_account_id=$1`, f.target).Scan(&sent); err != nil || sent || confirmed || status != "failed" {
					t.Fatalf("未发送邀请应允许后续重试：sent=%t confirmed=%t status=%s err=%v", sent, confirmed, status, err)
				}
			} else if scenario == "never-confirmed" {
				if confirmed || status != "unknown" {
					t.Fatalf("未确认邀请被当作成功：%s", status)
				}
			} else if !confirmed || status != "invited" {
				t.Fatalf("邀请没有自动确认：%s", status)
			}
			if adapter.writes != wantWrites {
				t.Fatalf("邀请重复发送：%d", adapter.writes)
			}
		})
	}
}

func TestInvitationClaimsSerializeWritesInOneWorkspace(t *testing.T) {
	f := ownerGrantFixture(t, "account-owner", "pending_invite", "")
	second := uuid.New()
	seatExec(t, f, `INSERT INTO tsw_target_accounts(id,identifier,identifier_hmac,identifier_key_version,display_label) VALUES($1,'another@example.test',digest('another@example.test','sha256'),1,'another')`, second)
	seatExec(t, f, `INSERT INTO tsw_operation_targets(operation_id,target_account_id,ordinal) SELECT operation_id,$2,2 FROM tsw_operation_targets WHERE target_account_id=$1 AND operation_id IN(SELECT id FROM tsw_operations WHERE batch_id=$3)`, f.target, second, f.batch)
	seatExec(t, f, `INSERT INTO tsw_tasks(operation_target_id,workspace_id,target_account_id,task_type,dedupe_key,input_snapshot,correlation_id) SELECT t.id,$1,t.target_account_id,'join','serial-invite:'||t.id::text,'{}','serial-test' FROM tsw_operation_targets t JOIN tsw_operations op ON op.id=t.operation_id WHERE op.batch_id=$2`, f.workspace, f.batch)
	store := task.NewStore(f.h.pool, f.h.keyRing)
	if _, err := store.ClaimJoin(t.Context(), "first-worker", time.Minute, task.AttemptRoute{Mode: "direct"}); err != nil {
		t.Fatal(err)
	}
	if _, err := store.ClaimJoin(t.Context(), "second-worker", time.Minute, task.AttemptRoute{Mode: "direct"}); !errors.Is(err, pgx.ErrNoRows) {
		t.Fatalf("同一空间不能并发发送邀请：%v", err)
	}
}
