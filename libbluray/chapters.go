// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

package libbluray

import (
	"fmt"
	"unsafe"
)

// chapterStarts reads the start, in seconds, of each of the library's n chapters. The caller has
// checked n against maxChapters, and the array is the library's until the title info is freed,
// so the values are copied out before then.
//
// libbluray 1.5.0 added each chapter's name (a pointer) after clip_ref, so from that version a
// chapter is a pointer longer than cChapter, and the array has to be stepped through by that size.
func chapterStarts(first *cChapter, n int, named bool) []float64 {
	size := unsafe.Sizeof(cChapter{})
	if named {
		size += unsafe.Sizeof(uintptr(0))
	}
	starts := make([]float64, 0, n)
	for i := range n {
		c := (*cChapter)(unsafe.Add(unsafe.Pointer(first), uintptr(i)*size))
		starts = append(starts, float64(c.start)/90000)
	}
	return starts
}

// namedChapters says whether a libbluray of this version ("1.5.0") has the chapter name field.
func namedChapters(version string) bool {
	var major, minor int
	if _, err := fmt.Sscanf(version, "%d.%d", &major, &minor); err != nil {
		return false
	}
	return major > 1 || major == 1 && minor >= 5
}
