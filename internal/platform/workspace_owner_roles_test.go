package platform

import (
	"context"
	"encoding/json"
	"io"
	"net/http"
	"net/http/cookiejar"
	"net/url"
	"strings"
	"testing"
	"time"
)

func TestOwnerRoleMutationPinsWorkspaceMemberAndOwnerRole(t *testing.T) {
	jar, _ := cookiejar.New(nil)
	origin, _ := url.Parse(officialChatBase)
	jar.SetCookies(origin, []*http.Cookie{{Name: "ambient", Value: "must-not-leak"}})
	calls := 0
	transport := accountsRoundTrip(func(req *http.Request) (*http.Response, error) {
		calls++
		if req.Method != http.MethodPatch || req.URL.String() != officialChatBase+"/backend-api/accounts/space-1/users/member-1" || req.Header.Get("Authorization") != "Bearer mother-token" || req.Header.Get("ChatGPT-Account-ID") != "space-1" || req.Header.Get("Cookie") != "" {
			t.Fatal("角色更新丢失了母号、成员或空间边界")
		}
		var body map[string]string
		if json.NewDecoder(req.Body).Decode(&body) != nil || len(body) != 1 || body["role"] != "account-owner" {
			t.Fatal("角色更新不能携带席位类型或其他角色")
		}
		return &http.Response{StatusCode: 302, Header: http.Header{"Location": []string{"https://other.example/private"}}, Body: io.NopCloser(strings.NewReader("private upstream content")), Request: req}, nil
	})
	adapter := OfficialWorkspaceOwnerRoles{Client: func(context.Context) (*http.Client, func(), error) {
		return &http.Client{Transport: transport, Jar: jar, Timeout: time.Second}, nil, nil
	}}
	access := WorkspaceAccess{WorkspaceID: "space-1", AccessToken: "mother-token", DeviceID: "device", ExpiresAt: time.Now().Add(time.Hour)}
	result, err := adapter.GrantWorkspaceOwner(t.Context(), access, "space-1", "member-1")
	if err != nil || result.Accepted || calls != 1 || result.DiagnosticCode != "owner_grant_rejected" {
		t.Fatalf("重定向不能跟随或被当作授权成功：%+v %v", result, err)
	}
	if _, err = adapter.GrantWorkspaceOwner(t.Context(), access, "other-space", "member-1"); err == nil || calls != 1 {
		t.Fatal("跨空间凭据不应进入网络")
	}
}
