//go:build integration

package runtime

import (
	"context"
	"testing"
	"time"

	"github.com/xft0202/Apophis-TeamSeatWatch/internal/accountsession"
	"github.com/xft0202/Apophis-TeamSeatWatch/internal/platform"
)

type deadlinePersonalRefresh struct{}

func (deadlinePersonalRefresh) RefreshPersonal(ctx context.Context, _ platform.MotherMaterial) (platform.PersonalRefreshResult, error) {
	<-ctx.Done()
	return platform.PersonalRefreshResult{}, ctx.Err()
}

func TestAccountSessionTimeoutPersistsRetryableFailureAndReleasesReservation(t *testing.T) {
	pool, h, id, _ := targetReuseFixture(t)
	store := accountsession.Store{Pool: pool, KeyRing: h.keyRing}
	ctx, cancel := context.WithTimeout(t.Context(), 200*time.Millisecond)
	defer cancel()
	result, err := store.Ensure(ctx, id, deadlinePersonalRefresh{}, false, nil)
	if err != nil || result.Status != "refresh_failed" || result.Failure == nil || result.Failure.Code != "network_timeout" {
		t.Fatalf("登录超时原因丢失或未成功落库：%+v %v", result, err)
	}
	var status string
	if err := pool.QueryRow(t.Context(), `SELECT status FROM tsw_target_personal_access WHERE target_account_id=$1`, id).Scan(&status); err != nil || status != "refresh_failed" {
		t.Fatal("超时后不应残留 verifying 预留")
	}
	fixture := &targetRefreshFixture{session: platform.PersonalSession{AccessToken: "fixture-at", DeviceID: "fixture-device", Cookies: []platform.SessionCookie{{Name: "__Secure-next-auth.session-token", Value: "fixture-cookie"}}, ExpiresAt: time.Now().Add(time.Hour)}}
	result, err = store.Ensure(t.Context(), id, fixture, false, nil)
	if err != nil || result.Status != "ready" || fixture.calls != 1 {
		t.Fatal("登录超时后必须允许下一次正常登录")
	}
}
