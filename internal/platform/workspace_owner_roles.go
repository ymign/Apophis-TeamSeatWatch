package platform

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"net/url"
	"strings"
	"time"
)

// 所有者授权只使用母号的空间凭据，不登录子号，也不获取子号的 OAuth 令牌。
type WorkspaceOwnerRoles interface {
	SnapshotWorkspaceMembers(context.Context, WorkspaceAccess, string) (ExactMemberSnapshot, error)
	GrantWorkspaceOwner(context.Context, WorkspaceAccess, string, string) (OwnerRoleMutation, error)
}

type OwnerRoleMutation struct {
	HTTPStatus     int
	Accepted       bool
	MayHaveEffect  bool
	DiagnosticCode string
}

type OfficialWorkspaceOwnerRoles struct{ Client DiscoveryClient }

func (a OfficialWorkspaceOwnerRoles) SnapshotWorkspaceMembers(ctx context.Context, access WorkspaceAccess, workspace string) (ExactMemberSnapshot, error) {
	return (OfficialWorkspaceMemberRemover{Client: a.Client}).SnapshotWorkspaceMembers(ctx, access, workspace)
}

// PATCH 与成员资料更新使用同一官方路由，只发送 account-owner，不提供任意角色更新入口。
// HTTP 成功不代表授权成功，调用方必须重新读取成员身份。
func (a OfficialWorkspaceOwnerRoles) GrantWorkspaceOwner(ctx context.Context, access WorkspaceAccess, workspace, memberID string) (OwnerRoleMutation, error) {
	result := OwnerRoleMutation{}
	if !validRemovalWorkspaceAccess(access, workspace, time.Now()) || memberID == "" || len(memberID) > 255 || strings.ContainsAny(memberID, "\r\n\x00") {
		return result, errors.New("owner role input invalid")
	}
	client, release, err := (OfficialWorkspaceMemberRemover{Client: a.Client}).client(ctx)
	if release != nil {
		defer release()
	}
	if err != nil {
		return result, errors.New("owner role client unavailable")
	}
	payload, _ := json.Marshal(map[string]string{"role": "account-owner"})
	path := "/backend-api/accounts/" + url.PathEscape(workspace) + "/users/" + url.PathEscape(memberID)
	req, err := http.NewRequestWithContext(ctx, http.MethodPatch, selectedWorkspaceOrigin+path, bytes.NewReader(payload))
	if err != nil {
		return result, errors.New("owner role request invalid")
	}
	req.Header.Set("Authorization", "Bearer "+access.AccessToken)
	req.Header.Set("ChatGPT-Account-ID", workspace)
	req.Header.Set("Content-Type", "application/json")
	req.Header.Set("Accept", "application/json")
	req.Header.Set("Origin", selectedWorkspaceOrigin)
	req.Header.Set("Referer", selectedWorkspaceOrigin+"/admin/members")
	req.Header.Set("User-Agent", browserAuthUA)
	req.Header.Set("Oai-Device-Id", access.DeviceID)
	result.MayHaveEffect = true
	response, err := client.Do(req)
	if err != nil {
		result.DiagnosticCode = "owner_grant_transport_unknown"
		return result, errors.New("owner role response unavailable")
	}
	defer response.Body.Close()
	result.HTTPStatus = response.StatusCode
	_, err = io.Copy(io.Discard, io.LimitReader(response.Body, maxResponseBody+1))
	if err != nil {
		result.DiagnosticCode = "owner_grant_response_incomplete"
		return result, errors.New("owner role response incomplete")
	}
	result.Accepted = response.StatusCode >= 200 && response.StatusCode < 300
	if !result.Accepted {
		result.DiagnosticCode = "owner_grant_rejected"
		result.MayHaveEffect = response.StatusCode == 408 || response.StatusCode == 409 || response.StatusCode == 429 || response.StatusCode >= 500
		if response.StatusCode == 401 || response.StatusCode == 403 {
			result.DiagnosticCode = "owner_grant_permission_denied"
		}
	}
	return result, nil
}
