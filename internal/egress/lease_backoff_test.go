package egress

import (
	"context"
	"net/http"
	"net/http/httptest"
	"testing"
	"time"
)

func TestLeaseBackoffSurvivesReloadAndKeepsActiveRoute(t *testing.T) {
	endpoints := []Endpoint{}
	for _, exit := range []string{"1.1.1.1", "8.8.8.8"} {
		server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			if r.URL.Path == "/echo" {
				_, _ = w.Write([]byte(exit))
				return
			}
			w.WriteHeader(http.StatusOK)
		}))
		t.Cleanup(server.Close)
		endpoints = append(endpoints, Endpoint{ID: exit, URL: server.URL})
	}
	router, _ := NewManaged("http://platform.test/ready", "http://platform.test/echo", []byte("backoff-key"), "1")
	defer router.CloseIdleConnections()
	admission, err := router.AdmitEndpoints(t.Context(), endpoints)
	if err != nil {
		t.Fatal(err)
	}
	pool, _ := NewLeaseManager(router, admission)
	first, err := pool.Acquire(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	first.Backoff(time.Minute)
	if err := first.Remeasure(t.Context()); err != nil {
		t.Fatal("临时避让不能改变已领取连接的出口")
	}
	first.Release()
	pool.ReplaceAdmission(admission)
	second, err := pool.Acquire(t.Context())
	if err != nil {
		t.Fatal(err)
	}
	if second.Candidate().ID == first.Candidate().ID {
		t.Fatal("刷新代理池不应取消失败节点的避让")
	}
	second.Release()
	pool.mu.Lock()
	pool.cooldownUntil[first.Candidate().ID] = time.Now().Add(-time.Second)
	pool.mu.Unlock()
	recovered, err := pool.Acquire(t.Context())
	if err != nil {
		t.Fatal(err)
	}
	defer recovered.Release()
	if recovered.Candidate().ID != first.Candidate().ID {
		t.Fatal("避让到期后未恢复可用节点")
	}
}
