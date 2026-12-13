//go:build integration

package runtime

import (
	"bytes"
	"encoding/base64"
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"testing"

	"github.com/google/uuid"
)

func TestOrdinaryOperationReservesOrdinarySeatsWithoutRemovalTime(t *testing.T) {
	f := operationFixtureWithSeatCapacity(t, "default", 5, 1, 0)
	seatExec(t, f, `UPDATE tsw_batches SET planned_at=NULL WHERE id=$1`, f.batch)
	for ordinal := 2; ordinal <= 5; ordinal++ {
		account := uuid.New()
		seatExec(t, f, `INSERT INTO tsw_target_accounts(id,identifier,identifier_hmac,identifier_key_version,display_label) VALUES($1,$2,digest($2,'sha256'),1,$2)`, account, fmt.Sprintf("ordinary-%d@example.test", ordinal))
		seatExec(t, f, `INSERT INTO tsw_target_credentials(target_account_id,password_secret,totp_secret,material_status,materials_sealed) SELECT $1,password_secret,totp_secret,material_status,materials_sealed FROM tsw_target_credentials WHERE target_account_id=$2`, account, f.target)
		if ordinal <= 4 {
			seatExec(t, f, `INSERT INTO tsw_batch_targets(batch_id,target_account_id,ordinal) VALUES($1,$2,$3)`, f.batch, account, ordinal)
		} else {
			other := uuid.New()
			seatExec(t, f, `INSERT INTO tsw_batches(id,binding_id,sequence_no,status) SELECT $1,binding_id,2,'planned' FROM tsw_batches WHERE id=$2`, other, f.batch)
			seatExec(t, f, `INSERT INTO tsw_batch_targets(batch_id,target_account_id,ordinal) VALUES($1,$2,1)`, other, account)
			defer func() {
				preview, err := f.h.joinPreview(httptest.NewRequest("GET", "/preview", nil), other.String())
				if err != nil || preview.CanProceed || preview.SeatCapacity == nil || preview.SeatCapacity.Remaining != 0 || preview.SeatCapacity.Reserved != 4 {
					t.Fatalf("普通席位预留必须阻止其他批次重复占用: %+v %v", preview, err)
				}
			}()
		}
	}
	preview, err := f.h.joinPreview(httptest.NewRequest("GET", "/preview", nil), f.batch.String())
	if err != nil || !preview.CanProceed || preview.TargetSeatType != "default" || preview.Batch.PlannedAt != nil || preview.SeatCapacity == nil || preview.SeatCapacity.Remaining != 4 || preview.PlannedInvitationCount == nil || *preview.PlannedInvitationCount != 4 {
		t.Fatalf("高级席位为零时应可使用四个普通席位: %+v %v", preview, err)
	}
	response := seatInvitationRequest(t, f, "ordinary-no-removal-date")
	if response.Code != http.StatusAccepted {
		t.Fatalf("普通邀请授权失败: %d %s", response.Code, response.Body.String())
	}
	var wrong int
	if err := f.h.pool.QueryRow(t.Context(), `SELECT count(*) FROM tsw_operations WHERE batch_id=$1 AND input_snapshot->>'seat_type'<>'default'`, f.batch).Scan(&wrong); err != nil || wrong != 0 {
		t.Fatal("邀请必须冻结普通席位类型")
	}
}

func TestUnscheduledCardActivationKeepsNoDeadline(t *testing.T) {
	pool, handler, _, session, csrf := childReviewFixture(t)
	var membership, batch string
	if err := pool.QueryRow(t.Context(), `SELECT membership.id,batch.id FROM tsw_batch_memberships membership JOIN tsw_batches batch ON batch.id=membership.batch_id LIMIT 1`).Scan(&membership, &batch); err != nil {
		t.Fatal(err)
	}
	if _, err := pool.Exec(t.Context(), `UPDATE tsw_batches SET planned_at=NULL WHERE id=$1`, batch); err != nil {
		t.Fatal(err)
	}
	secret := "TSW1-" + base64.RawURLEncoding.EncodeToString(bytes.Repeat([]byte{0x43}, 20))
	response := activateCardIntegrationRequest(t, handler, membership, session, csrf, secret, "unscheduled-card")
	if response.Code != http.StatusCreated {
		t.Fatalf("长期批次应能生成卡密: %d %s", response.Code, response.Body.String())
	}
	var body map[string]any
	if err := json.Unmarshal(response.Body.Bytes(), &body); err != nil {
		t.Fatal(err)
	}
	if _, present := body["redemptionDeadline"]; present {
		t.Fatal("长期卡密不应返回虚构的截止时间")
	}
	var noDeadline bool
	if err := pool.QueryRow(t.Context(), `SELECT redemption_deadline IS NULL FROM tsw_cards WHERE membership_id=$1`, membership).Scan(&noDeadline); err != nil || !noDeadline {
		t.Fatalf("长期卡密必须保留空截止时间: %v", err)
	}
}
