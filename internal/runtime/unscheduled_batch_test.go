package runtime

import (
	"testing"
	"time"
)

func TestUnscheduledRedemptionKeepsAuthorizationChecks(t *testing.T) {
	now := time.Now()
	facts := redeemFacts{MaterialStatus: "complete", CardStatus: "active", MembershipState: "active", BatchStatus: "serving", AssetStatus: "ready", VersionID: "version"}
	if !facts.canClaim(now) {
		t.Fatal("无截止时间的有效卡密应可兑换")
	}
	expired := now.Add(-time.Minute)
	facts.Deadline = &expired
	if facts.canClaim(now) {
		t.Fatal("明确过期的卡密不应因批次长期使用而恢复")
	}
	facts.Deadline, facts.PlannedAt = nil, &expired
	if facts.canClaim(now) {
		t.Fatal("明确到期的批次不应继续首次兑换")
	}
	facts.PlannedAt = nil
	facts.MembershipState = "removed"
	if facts.canClaim(now) {
		t.Fatal("无截止时间不应绕过成员状态校验")
	}
}
