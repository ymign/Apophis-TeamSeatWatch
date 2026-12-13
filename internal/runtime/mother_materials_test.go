package runtime

import (
	"encoding/json"
	"strings"
	"testing"

	"github.com/xft0202/Apophis-TeamSeatWatch/internal/generated/ownerapi"
)

func TestMotherMaterialsSupportBothSeparatorsWithoutChangingPasswords(t *testing.T) {
	password := "  demo%Case*^_-  "
	for _, separator := range []string{"---", "----"} {
		t.Run(separator, func(t *testing.T) {
			materials, rows := parseMotherMaterialTXT("\ufeff\r\n\r\nexample@example.test" + separator + password + separator + "JBSWY3DPEHPK3PXP\r\n\n")
			if len(rows) != 1 || rows[0].Line != 3 || rows[0].Status != ownerapi.MotherAccountImportRowStatusImported || materials[0].password != password || materials[0].identifier != "example@example.test" {
				t.Fatal("分隔格式、行号或密码未正确保留")
			}
			encoded, _ := json.Marshal(rows)
			if strings.Contains(string(encoded), password) || strings.Contains(string(encoded), "JBSWY3DPEHPK3PXP") {
				t.Fatal("导入结果泄露资料")
			}
		})
	}
}

func TestParseMotherMaterialTXTReportsEveryLineWithoutSecrets(t *testing.T) {
	materials, rows := parseMotherMaterialTXT("one@example.com----pw----JBSWY3DPEHPK3PXP\nmalformed\nwaiting@example.com----pw----\n")
	if len(materials) != 3 || len(rows) != 3 {
		t.Fatalf("expected one result per physical line, got materials=%d rows=%d", len(materials), len(rows))
	}
	if rows[0].Status != ownerapi.MotherAccountImportRowStatusImported {
		t.Fatalf("valid row status = %q", rows[0].Status)
	}
	if rows[1].Status != ownerapi.MotherAccountImportRowStatusInvalid {
		t.Fatalf("malformed row status = %q", rows[1].Status)
	}
	if rows[2].Status != ownerapi.MotherAccountImportRowStatusNeedsTotp {
		t.Fatalf("missing TOTP row status = %q", rows[2].Status)
	}
	for _, row := range rows {
		if row.Message != nil && (containsSecret(*row.Message, "pw") || containsSecret(*row.Message, "JBSWY3D")) {
			t.Fatal("line feedback leaked sensitive material")
		}
	}
}

func TestParseMotherMaterialTXTMarksMalformedTotpAsRepairable(t *testing.T) {
	_, rows := parseMotherMaterialTXT("one@example.com----pw----not-base32")
	if len(rows) != 1 || rows[0].Status != ownerapi.MotherAccountImportRowStatusNeedsTotp {
		t.Fatalf("malformed TOTP must remain repairable, got %#v", rows)
	}
}

func containsSecret(value, secret string) bool {
	return len(secret) > 0 && len(value) >= len(secret) && stringIndex(value, secret) >= 0
}

func stringIndex(value, needle string) int {
	for index := 0; index+len(needle) <= len(value); index++ {
		if value[index:index+len(needle)] == needle {
			return index
		}
	}
	return -1
}
