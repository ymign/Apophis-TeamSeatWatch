package task

import (
	"context"
	"testing"

	"github.com/xft0202/Apophis-TeamSeatWatch/internal/accountsession"
	"github.com/xft0202/Apophis-TeamSeatWatch/internal/platform"
)

func TestRecipientLoginDistinguishesCredentialsFromTransientFailures(t *testing.T) {
	for _, scenario := range []struct {
		name, status, failure, code string
		err                         error
		retry                       bool
	}{
		{name: "password rejected", status: "invalid_login", code: "recipient_login_invalid_credentials"},
		{name: "missing material", status: "missing_credentials", code: "recipient_login_missing_credentials"},
		{name: "another login is running", status: "verifying", code: "recipient_login_retrying", retry: true},
		{name: "network timeout", status: "refresh_failed", failure: "network_timeout", code: "recipient_login_timeout", retry: true},
		{name: "cancelled by deadline", err: context.DeadlineExceeded, code: "recipient_login_timeout", retry: true},
		{name: "browser challenge", status: "refresh_failed", failure: "platform_browser_challenge", code: "recipient_login_browser_challenge", retry: true},
		{name: "temporary network failure", status: "refresh_failed", failure: "network_error", code: "recipient_login_failed", retry: true},
		{name: "platform rejects access", status: "refresh_failed", failure: "platform_access_denied", code: "recipient_login_failed"},
	} {
		t.Run(scenario.name, func(t *testing.T) {
			result := accountsession.Result{Status: scenario.status}
			if scenario.failure != "" {
				result.Failure = &platform.PersonalRefreshFailure{Code: scenario.failure}
			}
			code, retry := recipientLoginFailure(result, scenario.err)
			if code != scenario.code || retry != scenario.retry {
				t.Fatalf("失败分类或重试策略错误：code=%s retry=%t", code, retry)
			}
		})
	}
}
