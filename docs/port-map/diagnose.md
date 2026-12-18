# Port map: diagnose, commands, helper and the module's main

Go packages `diagnose/`, `commands/`, `helper/` and `cmd/wittybluray-module/`. Rust: `crates/witty-bluray/src/diagnose.rs` (the
engine's check), `crates/wittybluray/src/check.rs` (the module's use of it), and the decisions below.

## diagnose: ported

The check is pure logic over a disc, so it lives in the engine as `witty_bluray::diagnose`, as WittyDVD's does. The module
offers it two ways, as WittyDVD does (`check.rs`): `POST /discs/{item}/check` (`checkDisc`, administrators, body
`{crawl, damage, run}`; a `run` is told the progress, the crawl takes the part of the bar from 0.25, and the damage scan
comes last, from 0.25 or after the crawl at 0.6) and the host's
`disc` check (`witty.json` `extends.checks`, `runCheck`), which checks up to 20 of the library's Blu-rays and says whether any
has a problem. Both are new routes in `api.json` and `witty.json`; the Go Blu-ray API had neither (the old server called the
helper's `diagnose` call itself).

| Go | Rust (`diagnose.rs` unless said) |
|---|---|
| `check.go` `check`, `blurayEncryption`, `blurayDamaged`, `blurayStructure`, `blurayRanking`, `blurayClips`, `blurayBDJ`, `safeJarName` | `check`, `encryption`, `damaged`, `structure`, `ranking_report` (with `decoys_report`), `clips`, `bdj_report`, `safe_jar_name` |
| `check.go` `blurayConsistency` | `consistency_report` |
| `check.go` crawler (`igMenu`, `bdCrawler`, `settle`, `press`, `blurayCrawl`, `buttonStateKey`) | `IgMenu`, `Crawler`, `Crawler::settle`, `Crawler::press`, `crawl`, `button_state_key` |
| `check.go` `blurayWhere` | `where_words` (`CheckOutcome::where_fn`, Go's `Result.Where`) |
| `crawlshared.go` (`deadEndList`, `reportCrawl`, `plural`, `pathWords`, limits) | `DeadEnds`, `report_crawl`, `plural`, `path_words`, the `MAX_*` constants |
| `common.go` `discSource`, `openSource`, `bytesText`, `hms`, `plainErr` | the disc is a `DiscFs`: its label, `format()`, `is_image()` and file sizes replace `discSource`; `bytes_text`, `hms`, `plain_err` |
| `job.go` `Job`/`Finding`/`DiscOptions`/`Result` | `Job` (trait), `Collector`, `Finding`, `Severity`, `DiscOptions`, `CheckOutcome` |
| `libbluray.go` `libblurayCrossCheck` | `libbluray_cross_check` (only with the engine feature `libbluray`) |
| `handler.go` `Handler` ("diagnose", "where") | `check` + `CheckOutcome::where_fn`; the module's `check.rs` (`do_check`, `do_library_check`, `check_fs`) |

`diagnose/` had no Go tests. The Rust ones are new, on synthetic discs: `crates/witty-bluray/src/tests/diagnose.rs`
(`a_clean_disc_is_described`, `a_folder_that_is_not_a_bluray_is_a_problem`,
`encrypted_streams_are_a_problem_and_the_menus_are_not_pressed`, `missing_stream_files_of_the_feature_are_a_problem`,
`a_disc_with_no_menu_has_none_to_press`, `the_crawl_presses_buttons_and_finds_the_dead_end`,
`a_button_that_leads_back_to_the_menu_leads_somewhere`, `a_crawl_with_no_time_says_it_did_not_finish`, `a_stopped_check_stops`,
`java_menus_are_read_not_run`, `dead_ends_are_listed_once_with_a_count`, `words_for_sizes_and_times`) and the module's, in
`crates/wittybluray/src/tests.rs` `disc_check::{a_disc_is_checked_by_an_administrator,
the_hosts_disc_check_says_which_discs_have_problems, a_real_disc_is_checked_through_its_files, the_manifest_declares_the_check}`.

### Differences

- The Go check opened a path; the Rust one takes the item's files (`Arc<dyn DiscFs>`), so it runs on host items too. The disc's
  size in "This is a Blu-ray" is the sum of its files (an image's own size is not known to a `DiscFs`).
- `plain_err` (Go's `plainErr`, which took the path out of a file error) strips a leading `path: ` from an engine error by
  looking at its shape; Rust errors carry no path type.
- A crash in the engine is caught with `catch_unwind` (Go's `recover`), in `engine` and in a button press.
- The crawl's clock is `DiscOptions::crawl_budget` (default 10 minutes) and `Job::stopped` (Go: a context).
- "Read everything" (the old server's `internal/diagnose` damage scan) is WittyDisc's shared `witty_disc_check::scan_damage`,
  with its `M2ts` format (the sync byte of each 192-byte packet), told to the check's job and given the check's
  `where_fn`. Checks wait in `witty_disc_check::Line` (Go: `job.go`): one at a time, 8 waiting, the next answered 429
  `WB0429`; the library check is one turn. `Line::set_busy` makes a running scan rest after each read (tests
  `a_damage_check_reads_the_whole_disc_last`, `disc_checks_run_one_at_a_time`, `a_check_past_a_full_line_is_answered_429`,
  `the_body_asks_for_the_damage_scan`).
- The BD-J finding reads "Java was found" with `Java::find`; it does not run Java, as in Go. `DiscOptions` has `bdj`/`java`
  (the module fills them from its settings) and `second_opinion` (only honoured by a build with the `libbluray` feature).
- A disc whose feature clip is gone is a Warn, not a Problem: the feature is picked among readable playlists, so the
  missing clip is never the feature's. A short main clip is the Problem case, as in Go.

## commands: not ported

`commands/commands.go` built the old server's `core.CommandSpec` list (`wittybluray.choose`, `clearChoice`, `rank`, `compare`)
for API 6 integration. In API 7 the operations are the `operationId`s of `api.json` and the buttons of `screens.json`
(`chooseFilm`, `clearChoice`, `rankDisc`), already ported (module.md, TestCommands). `Unit(bluray)` ("Playlist") is in the
module's wording. `compare` has no Rust counterpart because a module cannot load libbluray (module.md, Gaps).

## helper: not ported

`helper/` was the subprocess the old server spoke to over a pipe: one JSON call per navigator method (`open`, `playlist`,
`start`, `pressbutton`, `ranking`, `menu`, `java*` and so on), with answers carrying the registers and timer, and Java run in
that process and reported by notifications. API 7 has no such process: the module links the engine and the disc session
(`witty_bluray::session`, `witty-disc-routes`) in-process, and Java runs in the module's second process `bdj`, reached
through `bdj::RemoteJava` (module.md). Its uses of other packages are covered:

| Go helper piece | Where it went |
|---|---|
| `open`, navigator calls, `menu`, `subtitles`, `text`, `sounds`, `extents`, `cliplead` | the engine's `Disc`, `Nav` and the session of `witty-disc-session` |
| `ranking`, `main`, `chapters`, `consistency`, `capabilities` | the module's `engine_glue.rs` (rank, labels, second-opinion gap) |
| `javastart`/`javaframe`/`javasend`/`javasync`/`javatitle`/`javaclose`, `javaprobe`, `javafind`, `storageKey` | `bdj::RemoteJava` and `bdj::serve_link` in the module, `bdj::LocalJava` elsewhere (`session.rs` JavaLauncher), `bdj::storage_key`, `/bdj/status` |
| `diagnose`/`where` (via `diagnose.Handler`) | this document, "diagnose" above |

Go tests: `TestNothingOpen` (no disc open answers `not-open`, unreadable parameters `bad-call`) and
`TestAnswersKeepPointersToFalse` (a step's `Still: &false` survives the JSON answer) are about that wire and have no Rust
counterpart; there is no JSON round trip of a step now. (`Effects::still` is an `Option<bool>`, which keeps `Some(false)`
apart from `None` by type.)

## cmd/wittybluray-module: covered

Go's `main` started `wittymodule.Main` with the manifest and `api.Dual` (API 7 routes, or the API 6 helper process with
`diagnose.Handler{Next: helper.Handle}`). The Rust `main` (`crates/wittybluray/src/main.rs`) is `witty::Module::new()` with the
routes (`routes::router()`), the `library.item.removed` event, the uninstall hook, the `source`s and now the `disc` check, then
`run()`; the manifest is `witty.json`, read by the host. Missing, by design: the API 6 helper mode and the `Dual` switch.
