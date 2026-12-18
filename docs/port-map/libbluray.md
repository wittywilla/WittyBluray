# Port map: the libbluray second opinion

Go package `libbluray/` (`libbluray.go`, `chapters.go`, `load_purego.go`, `load_unix.go`,
`load_windows.go`, `load_stub.go`) -> `crates/witty-bluray/src/libbluray/` (`mod.rs`, `load.rs`),
compiled only with the crate feature `libbluray` (which pulls in the optional dependency
`libloading`). The module turns the feature on: its `libbluray` process
(`crates/wittybluray/src/libbluray_link.rs`) is where the library is loaded, and the command line's
`rank --libbluray <file>`. This is the only module of the crate that has `unsafe` code: the crate lint is
`deny`, and `src/libbluray/mod.rs` has `#![allow(unsafe_code)]`. Each `unsafe` block carries a
`SAFETY` comment; they are: loading the library and looking the eight functions up, calling them
and reading the records they return (`load.rs`), and `std::env::set_var` for `LIBAACS_PATH` and
`LIBBDPLUS_PATH` (`mod.rs`, under the module's mutex).

## Same behaviour as Go

- Loaded at run time, never at build time.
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
- Windows loads the library with `LoadLibraryExW` flags that never search the current folder.

## Differences from Go

- The library is loaded only from a full path the caller gives (`load_path`): in the module, the
  path the host's `findLibrary` answers; on the command line, `--libbluray <file>`. Go's
  environment variable (`WITTYBLURAY_LIBBLURAY`), its once-only loader and its search of the
  usual names and folders are gone, so `available`, `resolve` and the global seam are too: every
  call takes the library (`read(lib, d)`, `analyze(lib, d, opt)`, `cross_check(lib, d)`,
  `capability(lib)`).
- The module never hands libbluray the disc. Its main process checks policy (`allowed`), copies
  the navigation files (`export`: index, movie objects, playlists, clip information, META, BDJO
  and their BACKUP copies; empty stand-ins for the clips' streams; never a stream, AACS, BD+ or
  certificate file) into the data folder, and the `libbluray` process reads that folder
  (`read_folder`, which also refuses a folder with an AACS, BDSVM or CERTIFICATE folder).

- Go's names: `Capability`, `Allowed`, `Read`, `Analyze`, `CrossCheck`, `Compare`,
  `Info.SecondOpinion` are `capability`, `allowed`, `read`, `analyze`, `cross_check`, `compare`,
  `Info::second_opinion`; `ErrEncrypted` is `LibError::Encrypted` (plus `LibError::Failed`); a
  library that can't be loaded is `load_path`'s error, in words. Functions take a `&Disc`, so Go's nil-disc
  cases do not exist.
- The seam for tests is a `Lib` trait (and `TitleRec` for one title record, given back to the
  library on drop) in place of Go's struct of function values; the real loader implements it. The
  records' memory layout is `repr(C)` structs of the leading fields of `BLURAY_TITLE_INFO` and
  `BLURAY_TITLE_CHAPTER`.
- Go's build tags become the feature: with it, every platform (Linux and others alike) has the
  loader; without it the module is not compiled at all (Go's stub reported "this build cannot load
  libbluray"). 32-bit targets are no longer excluded (the structs are `repr(C)`).
- On Unix the C `setenv` Go bound is Rust's `std::env::set_var` already, so no second call is made.

## Go test -> Rust test

| Go | Rust |
|---|---|
| libbluray_test.go TestReadThroughTheLibrarySeam | tests/libbluray.rs `read_through_the_library_seam` |
| TestDisagreementsAreSurfaced | `disagreements_are_surfaced` |
| TestEncryptedDiscsNeverReachTheLibrary | `encrypted_discs_never_reach_the_library` (the nil-disc line dropped) |
| TestLibraryFailuresAreAnAnswer | `library_failures_are_an_answer` |
| TestNoLibraryIsGraceful, TestLoadingCanBeTurnedOffOrPointedElsewhere | `a_library_that_cant_be_loaded_is_an_answer` (no search; a missing file, a file that is no library, another library) |
| (new) | `export_copies_only_the_navigation_files` |
| crosscheck_test.go TestCrossCheckWithInstalledLibbluray | tests/crosscheck.rs `cross_check_with_installed_libbluray` |
| crosscheck_test.go TestHelperRankingCalls | tests/crosscheck.rs `helper_ranking_calls` (not feature-gated) |

The tests in tests/libbluray.rs and `cross_check_with_installed_libbluray` exist only with the feature.
`cross_check_with_installed_libbluray` looks for a libbluray in the usual places itself (the engine
never does) and skips without one.

The module's side: `crates/wittybluray/src/tests.rs` (`a_second_opinion_is_asked_only_when_the_setting_is_on`,
`the_libbluray_status_is_for_administrators`, `the_libbluray_link_speaks_small_json`,
`the_compare_row_is_there_when_a_libbluray_can_be_asked`,
`a_libblurays_second_opinion_reaches_the_ranking_and_the_rows`,
`an_encrypted_real_disc_is_ranked_but_has_no_page`) and the process on the SDK's test host,
`crates/wittybluray/tests/libbluray_process.rs`.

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
