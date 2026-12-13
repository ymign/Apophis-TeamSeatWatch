package auth

import (
	"strings"
	"testing"
)

func TestHashPasswordMinimumLength(t *testing.T) {
	for _, test := range []struct {
		name     string
		password string
		accepted bool
	}{
		{"ascii_below_minimum", strings.Repeat("a", 11), false},
		{"ascii_at_minimum", strings.Repeat("a", 12), true},
		{"unicode_below_minimum", strings.Repeat("密", 11), false},
		{"unicode_at_minimum", strings.Repeat("密", 12), true},
	} {
		t.Run(test.name, func(t *testing.T) {
			hash, err := HashPassword(test.password)
			if !test.accepted {
				if err == nil || hash != "" {
					t.Fatal("不足 12 个字符的密码不应生成哈希")
				}
				return
			}
			if err != nil || !VerifyPassword(test.password, hash) {
				t.Fatal("12 个字符的密码应可设置和验证")
			}
		})
	}
}

func TestPasswordPreservesTrailingPeriods(t *testing.T) {
	password := strings.Repeat("a", 9) + "..."
	hash, err := HashPassword(password)
	if err != nil {
		t.Fatal(err)
	}
	if !VerifyPassword(password, hash) {
		t.Fatal("密码末尾的三个英文句点必须保留")
	}
	for _, different := range []string{
		strings.TrimSuffix(password, "."),
		password + ".",
		strings.TrimSuffix(password, "...") + "…",
	} {
		if VerifyPassword(different, hash) {
			t.Fatal("不同数量或类型的句点不应通过验证")
		}
	}
}
