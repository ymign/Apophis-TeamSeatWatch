package platform

// InvitationCapacity keeps paid seats, actual occupants and outstanding
// invitations separate. An invitation reserves a future seat, not membership.
type InvitationCapacity struct {
	Opened, Occupied, Reserved, Remaining int
	Known                                 bool
}

func PremiumInvitationCapacity(entitlements, occupants map[string]int, reserved int) InvitationCapacity {
	return InvitationCapacityForSeat(entitlements, occupants, reserved, "prolite")
}

func ValidInvitationSeatType(seatType string) bool {
	return seatType == "default" || seatType == "prolite"
}

func InvitationCapacityForSeat(entitlements, occupants map[string]int, reserved int, seatType string) InvitationCapacity {
	opened, openedKnown := entitlements[seatType]
	occupied, occupiedKnown := occupants[seatType]
	capacity := InvitationCapacity{Opened: opened, Occupied: occupied, Reserved: reserved}
	if !ValidInvitationSeatType(seatType) || !openedKnown || !occupiedKnown || opened < 0 || occupied < 0 || reserved < 0 {
		return capacity
	}
	capacity.Known = true
	capacity.Remaining = max(0, opened-occupied-reserved)
	return capacity
}

func InvitationCapacityCode(capacity InvitationCapacity, seatType string) string {
	prefix := "seat_capacity_"
	if seatType == "prolite" {
		prefix = "premium_capacity_"
	}
	if !capacity.Known {
		return prefix + "unknown"
	}
	if capacity.Remaining == 0 {
		return prefix + "exceeded"
	}
	return ""
}
