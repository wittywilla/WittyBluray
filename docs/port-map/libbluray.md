# Port map: the libbluray second opinion

Go package `libbluray/` (`libbluray.go`, `chapters.go`, `load_purego.go`, `load_unix.go`,
`load_windows.go`, `load_stub.go`) -> `crates/witty-bluray/src/libbluray/` (`mod.rs`, `load.rs`),
compiled only with the crate feature `libbluray` (which pulls in the optional dependency
`libloading`). This is the only module of the crate that has `unsafe` code: the crate lint is
`deny`, and `src/libbluray/mod.rs` has `#![allow(unsafe_code)]`. Each `unsafe` block carries a
`SAFETY` comment; they are: loading the library and looking the eight functions up, calling them
and reading the records they return (`load.rs`), and `std::env::set_var` for `LIBAACS_PATH` and
`LIBBDPLUS_PATH` (`mod.rs`, under the module's mutex).

## Same behaviour as Go

- Loaded at run time, never at build time. `WITTYBLURAY_LIBBLURAY=off` (also `0`, `no`, `false`)
  turns it off, any other value names the one file to load.
- `LIBAACS_PATH` and `LIBBDPLUS_PATH` are set to a path that does not exist (in the program's
  environment, and on Windows in the C runtime's too) every time the library is used.
- No key file (`bd_open_disc` always gets a null key-file path, and the loader refuses any other).
  `bd_read` is never bound: only `bd_get_version`, `bd_init`, `bd_open_disc`, `bd_get_titles`,
  `bd_get_main_title`, `bd_get_title_info`, `bd_free_title_info` and `bd_close` are.
- A disc is handed over only when `Disc::encrypted`, `aacs_folder` and `bd_plus` are all false
  (`allowed`).
- Disagreements are listed (`compare`, `cross_check`) and lower confidence through
  `Disc::analyze`; WittyBluray's answer is never replaced. Failures (no library, refusal,
  `bd_init`/`bd_open_disc` failing, an unopenable path) are an answer: `cross_check` returns one
  disc-wide entry (`unavailable`, `refused`, `error`), `analyze` returns the plain ranking and a
  note.
- Limits: 20000 titles, 10000 chapters per title; a count over the limit is not followed.
- Windows loads a named library with `LoadLibraryExW` flags that never search the current folder.
  (Written, not compiled or run: this port was made on macOS.)

## Differences from Go

- Go's names: `Available`, `Capability`, `Allowed`, `Read`, `Analyze`, `CrossCheck`, `Compare`,
  `Info.SecondOpinion` are `available`, `capability`, `allowed`, `read`, `analyze`, `cross_check`,
  `compare`, `Info::second_opinion`; `ErrUnavailable`/`ErrEncrypted` are `LibError::Unavailable`
  and `LibError::Encrypted` (plus `LibError::Failed`). Functions take a `&Disc`, so Go's nil-disc
  cases do not exist.
- The seam for tests is a `Lib` trait (and `TitleRec` for one title record, given back to the
  library on drop) in place of Go's struct of function values; the real loader implements it. The
  records' memory layout is `repr(C)` structs of the leading fields of `BLURAY_TITLE_INFO` and
  `BLURAY_TITLE_CHAPTER`.
- Go's build tags become the feature: with it, every platform (Linux and others alike) has the
  loader; without it the module is not compiled at all (Go's stub reported "this build cannot load
  libbluray"). 32-bit targets are no longer excluded (the structs are `repr(C)`).
- The once-only loader cannot be reset in Rust, so the test that reset it calls `resolve(value)`,
  which the environment variable's value goes through, directly.
- The loader tries `libbluray.4.dylib` (Homebrew's libbluray 1.5 series) and `libbluray.so.4`
  after the `.2` names Go had, in the same places. Without that, Homebrew's installation was not
  found.
- On Unix the C `setenv` Go bound is Rust's `std::env::set_var` already, so no second call is made.

## Go test -> Rust test

| Go | Rust |
|---|---|
| libbluray_test.go TestReadThroughTheLibrarySeam | tests/libbluray.rs `read_through_the_library_seam` |
| TestDisagreementsAreSurfaced | `disagreements_are_surfaced` |
| TestEncryptedDiscsNeverReachTheLibrary | `encrypted_discs_never_reach_the_library` (the nil-disc line dropped) |
| TestLibraryFailuresAreAnAnswer | `library_failures_are_an_answer` |
| TestNoLibraryIsGraceful | `no_library_is_graceful` (prints a skip message when libbluray is installed) |
| TestLoadingCanBeTurnedOffOrPointedElsewhere | `loading_can_be_turned_off_or_pointed_elsewhere` |
| crosscheck_test.go TestCrossCheckWithInstalledLibbluray | tests/crosscheck.rs `cross_check_with_installed_libbluray` |
| crosscheck_test.go TestHelperRankingCalls | tests/crosscheck.rs `helper_ranking_calls` (not feature-gated) |

The tests in tests/libbluray.rs and `cross_check_with_installed_libbluray` exist only with the feature.

## Findings with a real library

Homebrew libbluray 1.5.0 is installed on the development Mac, and the loader works against it
(title list, main title, chapters). Two things the synthetic discs do that a real libbluray does
not accept, which Go's test never allowed for:

- It puts every chapter of a synthetic playlist at 0 s (`chapterTimes` disagreements), because it
  takes chapter times through each clip's entry-point map and synthetic clips have none. The test
  allows `chapterTimes` alongside `main` and `present`.
- It cannot open the synthetic UDF image ("Can't find Anchor Volume Descriptor Pointer"): the
  descriptor tags from `synth::write_udf` have no checksum or CRC, which this engine's reader does
  not check and libudfread does. The test says so and moves on to the folder. LEFT: give the
  synthetic UDF writer valid tags.
