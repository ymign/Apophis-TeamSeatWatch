package platform

import (
	"context"
	"errors"
	"io"
	"net/http"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"
)

func TestInvitationPreflightReadsRunTogetherBeforeOneMutation(t *testing.T) {
	ctx, cancel := context.WithTimeout(t.Context(), 2*time.Second)
	defer cancel()
	members, invites, subscription, counts := make(chan struct{}), make(chan struct{}), make(chan struct{}), make(chan struct{})
	var membersOnce, invitesOnce, subscriptionOnce, countsOnce sync.Once
	var posts atomic.Int32
	wait := func(signal chan struct{}, once *sync.Once, other chan struct{}) error {
		once.Do(func() { close(signal) })
		select {
		case <-other:
			return nil
		case <-ctx.Done():
			return errors.New("独立读取被串行阻塞")
		}
	}
	transport := invitationTransport(func(r *http.Request) (*http.Response, error) {
		body := `{"total":0,"limit":100,"offset":0,"items":[]}`
		var err error
		switch {
		case r.Method == http.MethodPost:
			posts.Add(1)
			body = `{}`
		case strings.HasSuffix(r.URL.Path, "/users"):
			err = wait(members, &membersOnce, invites)
		case strings.HasSuffix(r.URL.Path, "/invites"):
			err = wait(invites, &invitesOnce, members)
			if posts.Load() > 0 {
				body = `{"total":1,"limit":100,"offset":0,"items":[{"email_address":"candidate@example.test","status":2,"seat_type":"default"}]}`
			}
		case r.URL.Path == "/backend-api/subscriptions":
			err = wait(subscription, &subscriptionOnce, counts)
			body = `{"active_until":"2027-11-02T00:00:00Z","seats_in_use":1,"seats_entitled":5,"seat_capacity":[{"type":"default","paid":5}]}`
		case strings.HasSuffix(r.URL.Path, "/seat_type_counts"):
			err = wait(counts, &countsOnce, subscription)
			body = `{"seat_type_counts":{"default":1,"prolite":0,"usage_based":0,"automation":0}}`
		}
		if err != nil {
			return nil, err
		}
		return &http.Response{StatusCode: 200, Header: http.Header{}, Body: io.NopCloser(strings.NewReader(body)), Request: r}, nil
	})
	result, err := (WorkspaceInvitation{Client: &http.Client{Transport: transport, Timeout: time.Second}, Access: selectedSession(), Workspace: "canonical-space", SeatType: "default"}).Send(ctx, "candidate@example.test")
	if err != nil || !result.Success || posts.Load() != 1 {
		t.Fatalf("并行读取必须在完成容量核对后只发送一次邀请：%+v %v", result, err)
	}
}
