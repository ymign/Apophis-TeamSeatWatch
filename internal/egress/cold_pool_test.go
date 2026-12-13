package egress

import (
	"context"
	"errors"
	"net/http"
	"net/http/httptest"
	"testing"
	"time"
)

func TestManagerColdPoolWaitsForVerifiedCapacity(t *testing.T) {
	proxy := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path == "/echo" {
			_, _ = w.Write([]byte("1.1.1.1"))
			return
		}
		w.WriteHeader(http.StatusOK)
	}))
	defer proxy.Close()
	router, err := NewManaged("http://platform.test/ready", "http://platform.test/echo", []byte("cold-pool-test-key"), "1")
	if err != nil {
		t.Fatal(err)
	}
	defer router.CloseIdleConnections()
	pool, _ := NewLeaseManager(router, Admission{})
	manager := NewManager(pool, router.Status(Admission{}))
	wake := make(chan struct{}, 1)
	manager.SetRefillSignal(func() {
		select {
		case wake <- struct{}{}:
		default:
		}
	})
	ctx, cancel := context.WithTimeout(t.Context(), 3*time.Second)
	defer cancel()
	type acquired struct {
		lease *Lease
		err   error
	}
	result := make(chan acquired, 1)
	go func() {
		lease, err := manager.Acquire(ctx)
		result <- acquired{lease, err}
	}()
	select {
	case <-wake:
	case <-ctx.Done():
		t.Fatal("没有唤醒按需连接准备")
	}
	select {
	case value := <-result:
		if value.lease != nil {
			value.lease.Release()
		}
		t.Fatal("没有可用连接时应等待准备完成，不能立即失败")
	case <-time.After(30 * time.Millisecond):
	}
	if _, err := manager.Reload(ctx, []Endpoint{{ID: "cold", URL: proxy.URL}}); err != nil {
		t.Fatal(err)
	}
	select {
	case value := <-result:
		if value.err != nil || value.lease == nil {
			t.Fatalf("连接就绪后同一次请求未继续：%v", value.err)
		}
		value.lease.Release()
	case <-ctx.Done():
		t.Fatal("可用连接未唤醒等待中的请求")
	}
}

func TestManagerColdPoolWaitIsBoundedAndDoesNotUseDirectRoutes(t *testing.T) {
	router, _ := NewManaged("http://platform.test/ready", "http://platform.test/echo", []byte("test-key"), "1")
	defer router.CloseIdleConnections()
	pool, _ := NewLeaseManager(router, Admission{})
	manager := NewManager(pool, router.Status(Admission{}))
	manager.SetRefillSignal(func() {})
	ctx, cancel := context.WithTimeout(t.Context(), 30*time.Millisecond)
	defer cancel()
	lease, err := manager.Acquire(ctx)
	if lease != nil || !errors.Is(err, context.DeadlineExceeded) || !errors.Is(err, ErrLeaseExhausted) || manager.ActiveCount() != 0 {
		t.Fatalf("等待超时必须保留连接不足分类且不占用连接：%v", err)
	}
}
