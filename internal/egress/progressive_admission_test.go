package egress

import (
	"context"
	"net/http"
	"net/http/httptest"
	"testing"
	"time"
)

func TestManagerPublishesVerifiedProxyBeforeTheWholePoolFinishes(t *testing.T) {
	slowStarted := make(chan struct{}, 1)
	releaseSlow := make(chan struct{})
	defer close(releaseSlow)
	fast := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path == "/echo" {
			_, _ = w.Write([]byte("1.1.1.1"))
			return
		}
		w.WriteHeader(200)
	}))
	defer fast.Close()
	slow := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path == "/echo" {
			_, _ = w.Write([]byte("8.8.8.8"))
			return
		}
		select {
		case slowStarted <- struct{}{}:
		default:
		}
		select {
		case <-releaseSlow:
			w.WriteHeader(200)
		case <-r.Context().Done():
		}
	}))
	defer slow.Close()
	router, err := New(Config{Mode: ModeRequired, ReachabilityURL: "http://platform.test/ready", IPEchoURL: "http://platform.test/echo", HMACKey: []byte("test-key"), HMACKeyVersion: "1", ProbeConcurrency: 2})
	if err != nil {
		t.Fatal(err)
	}
	defer router.CloseIdleConnections()
	pool, err := NewLeaseManager(router, Admission{})
	if err != nil {
		t.Fatal(err)
	}
	manager := NewManager(pool, router.Status(Admission{}))
	ctx, cancel := context.WithTimeout(t.Context(), 5*time.Second)
	defer cancel()
	finished := make(chan error, 1)
	go func() {
		_, err := manager.ReloadSelected(ctx, []Endpoint{{ID: "fast", URL: fast.URL}, {ID: "slow", URL: slow.URL}}, nil)
		finished <- err
	}()
	select {
	case <-slowStarted:
	case <-ctx.Done():
		t.Fatal("慢节点探测未开始")
	}
	var lease *Lease
	for lease == nil && ctx.Err() == nil {
		lease, err = manager.Acquire(ctx)
		if err != nil {
			select {
			case <-time.After(10 * time.Millisecond):
			case <-ctx.Done():
			}
		}
	}
	if lease == nil {
		t.Fatal("已验证节点被未完成的整批探测阻塞")
	}
	defer lease.Release()
	if lease.Candidate().ID != "fast" {
		t.Fatal("使用了尚未验证的节点")
	}
	select {
	case err := <-finished:
		t.Fatalf("慢节点尚未完成，整批应仍在验证：%v", err)
	default:
	}
}
