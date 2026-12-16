// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//go:build (darwin || (linux && libbluray)) && (amd64 || arm64) && !nolibbluray

package libbluray

import (
	"runtime"

	"github.com/ebitengine/purego"
)

// libraryNames are the names libbluray is looked for by, newest first. Its library version went
// from 2 to 4 without changing what this package calls: 1.5.0 (version 4) only made a chapter
// longer, which chapterStarts allows for.
func libraryNames() []string {
	versions := []string{"4", "3", "2"}
	var names []string
	if runtime.GOOS == "darwin" {
		// The loader's own search, then where Homebrew (Apple silicon, then Intel) and MacPorts
		// install, which the loader doesn't look in by itself.
		for _, dir := range []string{"", "/opt/homebrew/lib/", "/usr/local/lib/", "/opt/local/lib/"} {
			for _, v := range versions {
				names = append(names, dir+"libbluray."+v+".dylib")
			}
			names = append(names, dir+"libbluray.dylib")
		}
		return names
	}
	for _, v := range versions {
		names = append(names, "libbluray.so."+v)
	}
	return append(names, "libbluray.so")
}

func openLibrary(name string) (uintptr, error) {
	return purego.Dlopen(name, purego.RTLD_NOW|purego.RTLD_LOCAL)
}

// cSetenv is the C library's setenv, which is the environment libbluray
// reads; nil when it cannot be bound.
func cSetenv() func(name, value string) {
	libc := "libc.so.6"
	if runtime.GOOS == "darwin" {
		libc = "/usr/lib/libSystem.B.dylib"
	}
	h, err := purego.Dlopen(libc, purego.RTLD_NOW|purego.RTLD_GLOBAL)
	if err != nil {
		return nil
	}
	sym, err := purego.Dlsym(h, "setenv")
	if err != nil || sym == 0 {
		return nil
	}
	var setenv func(name, value string, overwrite int32) int32
	purego.RegisterFunc(&setenv, sym)
	return func(name, value string) { setenv(name, value, 1) }
}
