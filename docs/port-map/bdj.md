# Port map: BD-J (the Java menus)

Go `bdj/`, the Java parts of `helper/java.go`, and the server's `bdsession/bdj.go` + `bdremote/java.go` become
`crates/witty-bluray/src/bdj/` (the host: std only, no `unsafe`) and the Java seam of `src/session/bdj.rs`
(the session's side). The Java sources under `bdj/java/`, `bdj/runtime.jar` and `bdj/testdata/*.jar` stay as they
are; `runtime.jar` is embedded with `include_bytes!` and written to the cache folder when Java is probed or started.

## Shape

- `witty_bluray::bdj`: `Java` (`find`, `probe`, `refused`), `Host` (one Java process and its pipe protocol: the
  1920x1080 frame as PNG, keys/pointer lines, `sync`, `start_title`, the crash report through `on_exit`), `Options`,
  `Event`, `Limits`, `missing_classes` / `jdk_classes` (the Java programs report), `LocalJava` (+ `JavaProbe`,
  `storage_key`), and Java in another process: `RemoteJava`, `serve_link`, the link traits `LinkOpener`/`LinkOut`/`LinkMsg`,
  `export_program`, `sync_lines`, `title_lines` (`bdj/link.rs`).
- The session never assumes the Java process is its own child. `session::JavaLauncher::start(disc, session, sink) ->
  Arc<dyn JavaHost>`; `JavaHost` is lines in (`send`, `sync`, `start_title`), the picture out (`png`, `version`) and
  `close`; `JavaSink` is what hears the process (`event`, `frame`, `log`, `exit`). `bdj::LocalJava` is the one
  implementation that spawns Java directly (player, CLI, tests); the module runs Java in its `bdj` process through
  `bdj::RemoteJava`, which forwards over a link (the host's socket between the two processes). The limits watch stays with whoever
  spawns Java, i.e. inside `Host`.
- `session::opener_with_java(launcher)`, `open_session_with(fs, drive, prefs, Some(launcher))`; `opener()` and
  `open_session` run no Java. Java runs when `Prefs.bdj` is on and a launcher is given.
- `BluraySession` is now a handle on `Arc<Mutex<Core>>`. Java's requests (`play`, `stop`, `pause`, `seek`, `rate`,
  `video`, `pointer`, `sound`, `psr`, `gpr`, `title`, `appfailed`, `appdestroyed`, `limit`, `exit`) come from the
  host's threads, so a thread of the session's own (`event_loop`) takes them one at a time, newest-only and 150 ms
  apart for `play`/`title`, and locks the state like Go's `s.mu`. Everything else about `BluraySession` is unchanged
  for callers (`guide`, `choose`, `disc`, `sub_path_media`, the `Session` trait).
- `Session::bdj()` returns the `Link` (`Bdj`): `poll(since, wait)` waits on a change counter and says `change`,
  `frame` (a newer picture than the last told), `presentation` (when it differs from the last told), `sounds`, `pause`,
  `seek`, and `gone` once the process has ended; `frame()` is the PNG.
- Behaviour from `bdsession/bdj.go`, kept: apps failing -> the playlists with a reason; the process exiting while on
  screen -> the main feature (with the limit's words when one ended it); all applications ending -> the film goes on
  or the menu comes back, and a menu that closes more than 3 times in a minute gives way to the feature; `menu`
  action stays with the title under `MenuCallMask`; `plinfo`/`playfailed` lines; only the registers a disc's own
  commands may set are open to `psr`; video place checked against 1920x1080; a pointer only when asked for.
- After 3 minutes without a poll, a frame or an action the Java process is stopped (`BDJ_IDLE`, looked at every
  5 s by the event thread); the disc then plays from its playlists with the reason "nobody was watching". The whole
  session's 30-minute sweep belongs to witty-disc-routes.
- `Info.notes` says the disc's menus are Java when Java is off, when there is no launcher, or why it could not start.
  `BluraySession::java_log()` returns what Java printed and what the session said about it (the last 200 lines).

## Test map

| Go test | Rust test (crates/witty-bluray/src/tests/) |
| --- | --- |
| bdj/bdj_test.go TestParseOwnObject | bdj.rs::parse_own_object |
| TestProbe | bdj.rs::probe |
| TestApplication | bdj.rs::application (the reply `plinfo` is sent by the test thread after the play request, not from inside the callback) |
| TestCrashIsReported | bdj.rs::crash_is_reported (the test program is the "Java") |
| FuzzClassRefs | bdj.rs::fuzz_class_refs |
| TestMissingClasses | bdj.rs::missing_classes_of_the_test_jar |
| bdj/hostile_test.go TestHostileLimits (heap, native, threads, spin) | hostile.rs::hostile_limits_heap, _native, _threads, _spin |
| TestHostileFloods (flood-play, flood-title, flood-gpr, flood-log, flood-sound, direct, stack, hang-paint, kill-threads, disk) | hostile.rs::hostile_floods_flood_play, ..._flood_title, ..._flood_gpr, ..._flood_log, ..._flood_sound, ..._direct, ..._stack, ..._hang_paint, ..._kill_threads, ..._disk |
| TestHostileInit | hostile.rs::hostile_init |
| bdj/attack_test.go TestSandboxHolds | attack.rs::sandbox_holds |
| bdj/platform_test.go TestPlatformCalls | platform.rs::platform_calls |
| TestRefusedClasses | platform.rs::refused_classes |
| bdj/confine_linux_test.go TestConfinedHasNoNetwork | tests::confine::confined_has_no_network (+ confined_has_its_own_ipc_and_user) |
| helper/helper_test.go (TestNothingOpen, TestAnswersKeepPointersToFalse) | none: they test the helper process's call protocol and its JSON answers; there is no helper process in-process, and the guide's JSON shape is tested in player.rs. The helper had no Java tests. |
| (new) the readers of `/proc`, `ps`, the Windows question; the watch's three limits; SHA-256 and the query escape; the storage key; finding Java; the glob | bdj.rs::proc_stat_and_status_are_read, ps_answers_are_read, usage_of_a_running_process_is_read, limits_are_applied, the_process_can_be_looked_at, names_and_hashes_are_stable, storage_belongs_to_the_disc, java_is_found_where_told, globs_expand_whole_segments, a_program_that_is_not_java_cannot_run_bd_j |
| (new) the session's Java seam through a launcher | session.rs::a_java_title_starts_follows_requests_and_gives_up, a_java_process_that_stops_on_screen_plays_the_feature, a_menu_that_keeps_closing_gives_way_to_the_feature, the_menu_key_stays_with_a_title_that_masks_it, java_that_cannot_start_is_said_and_the_disc_plays_without_it, closing_the_session_ends_java |
| (new) a real Java through `LocalJava` and a session, picture and key | session.rs::local_java_runs_a_title_through_the_session |
| (new) Java in another process over a link: probe, a Java that can't start, a title with picture and key, the process dying | link.rs::a_probe_over_the_link_says_what_java_said, java_that_cannot_start_over_the_link_is_said, remote_java_runs_a_title_over_the_link, the_session_goes_on_when_the_java_process_dies; wittybluray tests/bdj_process.rs::the_java_status_is_asked_of_the_bdj_process, the_main_process_goes_on_when_bdj_dies |
| bdsession pointer_test.go | session.rs::taps_reach_only_applications_that_take_a_pointer (as before, on the new host trait) |

Tests that need Java find it with `WMS_TEST_JAVA` or JAVA_HOME, PATH and the usual folders, and skip with a message when
there is none (and print what was missing); with `WMS_REQUIRE_JAVA` set they fail instead, as in Go.

## Go source -> Rust

| Go | Rust |
| --- | --- |
| bdj.go `Find`, `installGlobs`, `writeRuntime`, `jvmArgs`, `Probe`, `lastLine` | bdj/mod.rs `Java::find`, `install_globs`, `write_runtime`, `jvm_args`, `Java::probe`, `last_line` |
| `Host`, `Start`, `read`, `write`, `drainLog`, `readLine`, `Send`, `Sync`, `StartTitle`, `Close`/`end`, `PNG`, `Pixel`, `WaitChange`, `Kick`, `Done` | bdj/host.rs `Host::start`, `read_pipe`/`read_loop`, `write_pipe`, `drain_log`, `read_line`, `send`, `sync`, `start_title`, `close`/`end` + `reap`, `png`, `pixel`, `wait_change`, `kick`, `wait_done`/`is_done` |
| `minimalEnv`, `javaCommand`, `hide`, proc_other/proc_windows | bdj/proc.rs `minimal_env`, `java_command`, `hide`, `kill_tree` |
| limits.go `Limits`, `DefaultLimits`, `watch`; usage_linux/usage_other/usagePS/threadsPS | bdj/limits.rs `Limits`, `Watch::check`, `usage`, `parse_proc`, `parse_ps`, `count_lines`, `parse_windows` |
| check.go `MissingClasses`, `JDKClasses`, `Refused`, `classRefs`, `platformName` | bdj/check.rs `missing_classes`, `jdk_classes`, `class_refs`, `platform_name`; `Java::refused` (bdj/mod.rs). The ZIP reader is the engine's own (`bdjstatic::Zip`, ZIP64 included). |
| helper/java.go `javaProbe`, `javaFind`, `javaStart`, `javaCall` (send, sync, title, frame, close), `storageKey`, `JavaProbe`, `Notify*` | bdj/local.rs `LocalJava::probe`/`find`, `JavaLauncher::start`, `LocalHost`, `storage_key`, `JavaProbe` (same JSON), and `JavaSink::{event, frame, log, exit}` |
| bdremote/java.go `javaHost` (the forwarding host) | not ported: it is the module's launcher (the Java process behind a host channel), to be written against `JavaLauncher`/`JavaHost` |
| bdsession/bdj.go `ensureHost`, `bdjLoop`, `bdjHandle`, `bdjEvent`, `bdjAppsEnded`, `bdjFallback`, `bdjView`, `bdjOver`, `startBDJTitle`, `bdjPlay`, `bdjAction`, `leaveBDJ`, `PollBDJ`, `BDJFrame`, `closeBDJ`, `bdjKeys`, `playerSetting`, `shortReason` | session/bdj.rs `ensure_host`, `event_loop`, `bdj_event`, `bdj_apps_ended`, `bdj_fallback`, `bdj_view`, `bdj_over`, `start_bdj_title`, `bdj_play`, `bdj_action`, `leave_bdj`, `Link::poll`, `Link::frame`, `close_bdj`, `bdj_key`, `player_setting`, `short_reason` |

## Where Go and Rust differ on purpose

- **Namespaces** (`confine_linux.go`, `confine_other.go`, `confine_linux_test.go`): ported as `bdj/confine.rs` (Linux; elsewhere
  `confine` does nothing, as `confine_other.go`). Not kept: `Pdeathsig`, which Linux sends when the starting thread ends. What replaces it: the runtime exits when its stdin closes, `Host`'s
  `Drop` ends the process, and on Unix the process leads a group of its own that closing takes down whole (`kill -KILL -- -pgid`);
  on Windows `taskkill /T /F` ends the tree. A host that is killed outright leaves Java to notice its pipe closing.
- **Windows install folders**: Go listed vendor folder names under Program Files. Here every `<ProgramFiles>/*/*` and
  `<ProgramFiles(x86)>/*/*` is looked at for `bin/java.exe` (newest-looking name first), and no vendor is named. On macOS the
  usual folder is `/Library/Java/JavaVirtualMachines/*/Contents/Home`, and also the two Homebrew `openjdk` prefixes.
- **The limits** (768 MiB, 512 threads, 90% of min(2, cores) over one minute, looked at once a second) apply to the Java child only,
  measured from the module side with no `unsafe`: Linux reads `/proc/<pid>/stat` (processor time at 100 ticks a second, as Go
  assumed) and `/proc/<pid>/status` (`VmRSS`, `Threads`); macOS and the BSDs ask `ps` for RSS and time, and `ps -M` / `ps -H` for
  threads (a thread count is 0 where `ps` cannot say). **Windows**, as Go did: `OpenProcess`, `K32GetProcessMemoryInfo` (the larger of the working set and the committed bytes), `GetProcessTimes`, and a ToolHelp process snapshot for the thread count, once a second (`bdj/limits.rs`). A `powershell` question each time cost a program start, too dear on a weak PC.
- Go's `Done()` channel closed when the pipe's reader ended; `Host::is_done`/`wait_done` become true when the process has been
  reaped (a moment later), so a caller that sees it can rely on the process being gone.
- `JavaHost` has no `kick` or `WaitChange`: those belong to the session's poll (`Link`), not to the process, so a forwarding host
  needs only lines, a picture and `close`. The events are pushed to the `JavaSink`.
- `Start` takes no context: the 30-second wait for the runtime's `ready` is the only wait, and the probe and `refused` have their
  own timeouts (20 s, 30 s) that kill a Java that hangs (a stand-in `java` on a Mac hangs, which is why tests always set JAVA_HOME).
- `storage_key` hashes the same things as Go's `storageKey` but its text differs (Rust's `Debug`), so a disc's saved scores start
  afresh. (Alpha: no migration.) SHA-256 is written out in `bdj/local.rs` because no hashing crate is allowed.
- `Limits::none()` is Go's `Limits{Every: time.Hour}`; `Options.limits: None` is Go's zero value, meaning the defaults.
- Nothing logs by itself: `Host`'s `log` callback and `BluraySession::java_log()` carry what Go sent to a logger.

## Not finished, and why

- The module's forwarding launcher (Go `bdremote/java.go`): belongs with the module; the seam it fills is `JavaLauncher`/`JavaHost`/`JavaSink`.
- Windows runs in CI (windows-latest): the hostile-disc limits and the usage reader run there. Java is ended with
  TerminateProcess, as Go did (Unix ends its process group); the `nice` wrapper is the only other program this starts.
- The 3-minute idle stop (`BDJ_IDLE`) is the link's own limit, looked at every 5 s or a quarter of the limit when it is shorter; `tests::session::java_nobody_watches_is_stopped` shortens it and proves a watched session keeps its Java and an unwatched one plays the feature with the reason.
- The tests that start real Java ran on macOS with Java 27 (`JAVA_HOME=/opt/homebrew/opt/openjdk`); Linux (`/proc`) is covered by
  parser tests only here.

## Extras

- `synth::SynDisc::slideshow(num, music_sec, repeat)`: a browsable slideshow playlist (picture clip, music clip in a type-2 sub-path
  with audio stream entry type 2). Test `session.rs::music_is_laid_out_and_loops_with_the_sub_path`: `Presentation.music` has the
  sub-path's extents, token `s0-1100`, a clock of its own, and `loop` is the sub-path's repeat flag (true, false).
- `synth`'s UDF writer seals every descriptor tag (ECMA-167 3/7.2: CRC length, CRC-ITU-T, checksum) and each file identifier
  descriptor has the block it lies in as its location. `tests/udf.rs::udf_crc_matches_the_standard` and
  `udf_descriptor_tags_are_sealed` check every descriptor in written images (plain, chained, embedded).
