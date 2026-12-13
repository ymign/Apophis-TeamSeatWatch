package platform

import (
	"context"
	"errors"
	"github.com/chromedp/cdproto/network"
	"io"
	"net/http"
	"net/url"
	"strings"
	"testing"
	"time"
)

type blockedOAuthHTTP struct{ token http.RoundTripper }

func (t blockedOAuthHTTP) RoundTrip(req *http.Request) (*http.Response, error) {
	if req.URL.Path == "/oauth/token" {
		return t.token.RoundTrip(req)
	}
	return &http.Response{StatusCode: 403, Header: http.Header{"Cf-Mitigated": []string{"challenge"}}, Body: io.NopCloser(strings.NewReader("edge verification")), Request: req}, nil
}

func TestDeliveryWorkspaceRejectionIsNotExpiredSession(t *testing.T) {
	protocol := &deliveryFlowTransport{}
	client := &http.Client{Timeout: time.Second, Transport: accountsRoundTrip(func(req *http.Request) (*http.Response, error) {
		if req.URL.Path == "/api/accounts/workspace/select" {
			return &http.Response{StatusCode: 401, Header: make(http.Header), Body: io.NopCloser(strings.NewReader(`{"error":{"code":"invalid_workspace_selected","message":"private upstream details"}}`)), Request: req}, nil
		}
		return protocol.RoundTrip(req)
	})}
	config, _ := NewHTTPConfig("https://chatgpt.com")
	config.workspaceBrowser = fixtureWorkspaceOAuthBrowser
	reader, _ := config.Reader(client, Credentials{LoginIdentifier: "member@example.com", Password: "pw"})
	session := PersonalSession{DeviceID: "device", AccessToken: "saved-at", ExpiresAt: time.Now().Add(time.Hour), Cookies: []SessionCookie{{Name: "__Secure-next-auth.session-token", Value: "saved-cookie"}}}
	_, err := reader.CreateDeliveryCredentials(t.Context(), DeliveryCredentialRequest{Identifier: "member@example.com", Password: "pw", TOTPSecret: "JBSWY3DPEHPK3PXP", Workspace: "workspace-1", PersonalSession: &session})
	if !errors.Is(err, ErrOAuthWorkspaceUnavailable) || errors.Is(err, ErrBrowserSessionExpired) || OAuthFailureCode(err) != "oauth_workspace_unavailable" || strings.Contains(err.Error(), "private") {
		t.Fatalf("workspace rejection misclassified or exposed: %v", err)
	}
	if NormalizeDiagnostic(OAuthFailureCode(err)) != "oauth_workspace_unavailable" || NormalizeDiagnostic("oauth_authorize_http_403 private-secret") != "diagnostic_other" {
		t.Fatal("persistence lost the bounded OAuth reason or accepted upstream text")
	}
}

func TestWorkspaceOAuthBrowserGuardsExactWorkspaceAndCallback(t *testing.T) {
	browser := &workspaceOAuthBrowser{workspace: "workspace-1"}
	initialState := "state"
	browser.state.Store(&initialState)
	for _, tc := range []struct {
		method, target, body string
		allowed              bool
	}{
		{"POST", officialAuthBase + "/api/accounts/workspace/select", `{"workspace_id":"workspace-1"}`, true},
		{"POST", officialAuthBase + "/api/accounts/workspace/select", `{"workspace_id":"other"}`, false},
		{"POST", officialAuthBase + "/api/accounts/workspace/select", `{"workspace_id":"workspace-1","extra":"value"}`, false},
		{"POST", officialChatBase + "/backend-api/accounts/workspace-1/invites/accept", `{}`, false},
		{"POST", officialChatBase + "/backend-api/accounts/workspace-1/requests", `{}`, false},
		{"GET", BuildWorkspaceAuthorizeURL("challenge", "state", "workspace-1"), "", true},
		{"GET", BuildWorkspaceAuthorizeURL("challenge", "state", "other"), "", false},
		{"GET", "https://other.example/", "", false},
	} {
		req, _ := http.NewRequest(tc.method, tc.target, strings.NewReader(tc.body))
		if (browser.validate(req) == nil) != tc.allowed {
			t.Fatalf("wrong request guard for %s %s", tc.method, req.URL.Path)
		}
	}
	state := "expected"
	browser.state.Store(&state)
	if browser.allowed(&network.Request{Method: "GET", URL: CodexRedirectURI + "?code=private-code&state=wrong"}) || browser.terminal.Load() != nil {
		t.Fatal("accepted callback with wrong state")
	}
	if browser.allowed(&network.Request{Method: "GET", URL: CodexRedirectURI + "?code=private-code&state=expected"}) || browser.terminal.Load() == nil {
		t.Fatal("callback must be captured without a localhost request")
	}
}

func fixtureWorkspaceOAuthBrowser(_ context.Context, source *http.Client, _ http.CookieJar, _ string) (http.RoundTripper, func(), error) {
	return source.Transport, func() {}, nil
}

func TestDeliveryPhoneVerificationStopsWithoutReloginOrTokenRequests(t *testing.T) {
	for _, stage := range []string{"authorize_redirect", "account_selection", "browser_document"} {
		t.Run(stage, func(t *testing.T) {
			protocol := &deliveryFlowTransport{}
			client := &http.Client{Timeout: time.Second, Transport: accountsRoundTrip(func(req *http.Request) (*http.Response, error) {
				if req.URL.Path == "/add-phone" || req.URL.Path == "/oauth/token" || strings.Contains(req.URL.Path, "/verify") {
					t.Fatalf("手机号验证应交还人工处理，意外请求：%s", req.URL.Path)
				}
				if stage == "authorize_redirect" && req.URL.Path == "/oauth/authorize" {
					return &http.Response{StatusCode: http.StatusFound, Header: http.Header{"Location": []string{officialAuthBase + "/add-phone?private=never-persist"}}, Body: http.NoBody, Request: req}, nil
				}
				if stage == "browser_document" && req.URL.Path == "/oauth/authorize" {
					final, _ := http.NewRequest(http.MethodGet, officialAuthBase+"/add-phone", nil)
					return &http.Response{StatusCode: http.StatusOK, Header: make(http.Header), Body: http.NoBody, Request: final}, nil
				}
				if req.URL.Path == "/api/accounts/session/select" {
					return &http.Response{StatusCode: http.StatusOK, Header: make(http.Header), Body: io.NopCloser(strings.NewReader(`{"continue_url":"https://auth.openai.com/add-phone?private=never-persist"}`)), Request: req}, nil
				}
				return protocol.RoundTrip(req)
			})}
			config, _ := NewHTTPConfig(officialChatBase)
			config.workspaceBrowser = fixtureWorkspaceOAuthBrowser
			reader, _ := config.Reader(client, Credentials{LoginIdentifier: "member@example.com", Password: "pw"})
			saved := PersonalSession{AccessToken: personalFixtureToken(time.Now(), nil), DeviceID: "device", ExpiresAt: time.Now().Add(time.Hour), Cookies: []SessionCookie{{Name: "__Secure-next-auth.session-token", Value: "saved-cookie"}}}
			_, err := reader.CreateDeliveryCredentials(t.Context(), DeliveryCredentialRequest{Identifier: "member@example.com", Password: "pw", TOTPSecret: "JBSWY3DPEHPK3PXP", Workspace: "workspace-1", PersonalSession: &saved})
			if !errors.Is(err, ErrOAuthPhoneVerificationRequired) || errors.Is(err, ErrBrowserSessionExpired) || OAuthFailureCode(err) != "oauth_phone_verification_required" || NormalizeDiagnostic(OAuthFailureCode(err)) != "oauth_phone_verification_required" {
				t.Fatalf("手机号要求被错误分类：%v", err)
			}
			if protocol.loginRequests != 0 || protocol.workspaceSteps != 0 || strings.Contains(err.Error(), "never-persist") {
				t.Fatal("手机号要求不应触发重新登录、空间选择或暴露上游参数")
			}
		})
	}
}

func TestWorkspaceOAuthCapturesPhoneRedirectWithoutNavigatingToIt(t *testing.T) {
	browser := &workspaceOAuthBrowser{workspace: "workspace-1"}
	state := "expected"
	browser.state.Store(&state)
	request, _ := http.NewRequest(http.MethodGet, officialAuthBase+"/add-phone?private=never-persist", nil)
	if !errors.Is(browser.validate(request), ErrOAuthPhoneVerificationRequired) {
		t.Fatal("手机号页面应返回明确的人工验证要求")
	}
	if browser.allowed(&network.Request{Method: http.MethodGet, URL: request.URL.String()}) || browser.terminal.Load() == nil || *browser.terminal.Load() != officialAuthBase+"/add-phone" {
		t.Fatal("浏览器必须截获验证跳转并去掉参数")
	}
	for _, raw := range []string{"https://example.com/add-phone", "http://auth.openai.com/add-phone", "https://user@auth.openai.com/add-phone", "https://auth.openai.com:443/add-phone", "https://auth.openai.com/error?next=/add-phone"} {
		parsed, _ := url.Parse(raw)
		if authorizationInteractionError(parsed) != nil {
			t.Fatal("未确认的地址不能视为官方手机号验证要求")
		}
	}
}

func TestDeliveryOAuthKeepsBrowserContextAfterPersonalLogin(t *testing.T) {
	protocol := &deliveryFlowTransport{}
	source := &http.Client{Transport: blockedOAuthHTTP{token: protocol}, Timeout: time.Second}
	config, _ := NewHTTPConfig("https://chatgpt.com")
	opened, closed := false, false
	config.workspaceBrowser = func(_ context.Context, client *http.Client, jar http.CookieJar, workspace string) (http.RoundTripper, func(), error) {
		if client.Transport != source.Transport || jar == nil || workspace != "workspace-1" {
			t.Fatal("browser lost lease, cookies or target")
		}
		opened = true
		return protocol, func() { closed = true }, nil
	}
	reader, _ := config.Reader(source, Credentials{LoginIdentifier: "member@example.com", Password: "pw"})
	session := PersonalSession{DeviceID: "fixture-device", AccessToken: personalFixtureToken(time.Now(), nil), ExpiresAt: time.Now().Add(time.Hour), Cookies: []SessionCookie{{Name: "__Secure-next-auth.session-token", Value: "fixture", Host: "chatgpt.com"}}}
	result, err := reader.CreateDeliveryCredentials(t.Context(), DeliveryCredentialRequest{Identifier: "member@example.com", Password: "pw", TOTPSecret: "JBSWY3DPEHPK3PXP", Workspace: "workspace-1", PersonalSession: &session})
	if err != nil {
		t.Fatalf("saved Personal login must reach OAuth despite HTTP consent challenge: %v", err)
	}
	if !opened || !closed || result.RefreshToken != "refresh" || result.WorkspaceID != "workspace-1" {
		t.Fatal("workspace OAuth not completed through isolated browser")
	}
}
