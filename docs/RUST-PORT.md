# Go to Rust port

WittyBluray 0.10.0 is Rust on module API 7. The Go engine, the player package and the module are two crates:

- `crates/witty-bluray` is the engine: the disc's files and program, the navigation virtual machine, menus,
  subtitles, which playlist is the film, the disc check, the Java (BD-J) host, the disc session (`witty_bluray::session`)
  and the libbluray loader (feature `libbluray`, which the module turns on).
- `crates/wittybluray` is the module binary and the command-line tool. It is one program: a bare start is the module, a
  command name (`info`, `rank` and so on) is the tool.

The Java under `bdj/` stays Java. `bdj/runtime.jar` is built from `bdj/java/` and embedded in the engine with
`include_bytes!`; it is written to the module's data folder when Java is probed or started. Each part's name-by-name and
test-by-test mapping is in `docs/port-map/`.

## Budgets

Go measured the worst disc with benchmarks (`BenchmarkOpenAndRank2000Playlists` and friends). The
Rust port counts bytes instead, the way WittyDVD does: `crates/witty-bluray/tests/memory_budget.rs`
is a test binary of its own whose global allocator is wrapped by the `cap` crate (a dev-dependency),
so nothing else's allocations are counted. It builds the stress disc (`synth::big_disc(2000)`, the
2,000-playlist disc `large_disc_is_bounded` uses), then opens it and ranks it (`open_source` and
`Disc::analyze`) and asserts the peak and the total.

Run it with `cargo test -p witty-bluray --features synth --test memory_budget -- --nocapture`.

| What | Measured | Limit |
|---|---|---|
| Peak held at once, opening and ranking 2,000 playlists, above the disc's own files | 36.7 MiB | 56 MiB |
| Allocated in all while doing so | 68.5 MiB | 104 MiB |

Measured on 2026-12-17, macOS arm64; debug and release builds count the same bytes (the numbers
are deterministic). The limits leave about half as much again as the measurement as headroom for
other allocators and platforms. Time is held by `large_disc_is_bounded` (growth, not an absolute
figure); opening and ranking 2,000 playlists took about 48 ms in a release build.

## Decisions

| Decision | Why |
|---|---|
| A libbluray the owner installed is asked in a third process, `libbluray` (owner decision 25, through the coordinator): on demand, idle stop 2 minutes, 64 MB, only the `data` and `libraries` permissions, and run only when an administrator grants the optional `libraries` permission (`optIn`). The process asks the host where libbluray is (`findLibrary`) and loads exactly that file; the engine searches for none, and the old `WITTYBLURAY_LIBBLURAY` variable is gone. The main process checks policy first (an encrypted disc, or one with an AACS or BD+ folder, never starts the process), copies the disc's navigation files into `data/libbluray/<session>/BDMV` (`libbluray::export`: never a stream, AACS, BD+ or certificate file; empty stand-ins for the streams), asks over the route `libblurayLink` and removes the folder (`libbluray_link.rs`). The setting `blurayLibbluray` (off) turns it on; `GET /libbluray` says whether one can be asked. The command line names the file with `rank --libbluray <file>`. | Parity with 0.9 (BLU-004, BLU-008, BLU-015, BLU-072, DVD-007, DSC-023, SET-145, BIM-219), without letting a library near the host's media or the main process: a library that crashes takes down only its process. 64 MB: the process holds the library and one disc's titles; the test host measured about 1 MB on Windows (`a_library_that_cant_be_loaded_is_said` prints it and holds it under 64 MB); a real library and a disc's titles add a few MB. |
| Java confinement by namespaces is ported (`bdj/confine.rs`, Go `confine_linux.go`): on Linux, user, network and IPC namespaces, only the server's own ids mapped, groups refused. | Parity, and security: the host sandbox is not built yet, and even then gives a module's children no network namespace, so the module keeps its own wall. Where unprivileged user namespaces are refused, Java runs as 0.9 did then and as on macOS, FreeBSD and Windows: its own process group, a minimal environment, limits watched from outside, the runtime's own checks (`bdj::confined()` says which). Go's death signal is not kept: Linux sends it when the starting *thread* ends, and the module opens discs on worker threads; the runtime ends when its stdin closes instead. The only `unsafe` outside the libbluray loader is this module's `pre_exec`. |
| BD-J runs in a second process, `bdj` (on demand, idle stop 2 minutes, 840 MB, only the `data` and `programs` permissions), never in `main` (256 MB: up to four discs read at once, each measured under 56 MiB by tests/memory_budget.rs, and 32 analyses kept; no `programs`). The main process puts a session's program files in the data folder (`bdj::export_program`) and reaches `bdj` over a socket the host relays (route `bdjLink`, `x-witty-process: bdj`): `bdj::RemoteJava` on main's side, `bdj::serve_link` on Java's (`java_link.rs`). The Java status page asks `bdj` too. | A disc's code, or Java dying, takes down only `bdj`: the session hears an `exit`, says the menu stopped and plays the feature, and the next session starts `bdj` again. The 768 MiB Java limit and its namespaces stay with the `Host` inside `bdj`; 840 MB leaves `bdj` room for itself. `bdj` needs no disc reading or library access: it runs Java on the files main wrote. Main keeps the module's host client from its start hook, since the engine opens links outside any request. The session's `JavaLauncher` seam was unchanged. |
| The BD-J storage key text changed (the same things are hashed, in Rust's `Debug` text). | A disc's saved Java scores start again. This is alpha: no migration. |
| Test JARs are stored (not deflated), and the JAR reader reads stored, deflated and ZIP64 entries itself (`miniz_oxide` only inflates). | No ZIP crate is needed, and every length is checked against the file. |
| `commands/` and `helper/` are not ported. | They were API 6: a command list and a helper process with a JSON call protocol. In API 7 the operations are the `operationId`s of `api.json` and the buttons of `screens.json`, and the module links the engine in-process. |
| A bare binary starts the module. | The command line shares the program, as WittyDVD does. An argument that is not a command is left to the module, so a host that passes arguments keeps working. |
| The version is 0.10.0, the same as the server's. | The module ships with the server release that brings the Rust modules. |
| Disc sessions are served by WittyDisc's `witty-disc-routes` (its Decision 8), pinned at rev `a34508a`. | One session contract and one set of routes for every disc module and every app. The module gives it its own opener and streamer. |
| `witty` (WittyModule) is pinned at rev `f187cea`, spelled short. | It must be the same crate as the one `witty-disc-routes` is built on, so `Cx` and the routes are one type. A long spelling of the same rev counts as a different source. |
| `Menu`, `Sounds` and `Effect` travel as serde types, not gob. | There is no Go program left to speak to. Any serde format works; the decode-time checks are the same. |
| A synthetic disc's random numbers are an xorshift, not Go's. | No `rand` crate. Scenarios have the same structure, not the same clip names. |
| The engine has no `unsafe` except in `src/libbluray/`. | The lint is `deny`, and that one module allows it, each block with a `SAFETY` note. |
| A warning that named two companies now says "some retail discs". | No copyrighted names in code. |

## Go tests in Rust

Every Go test, fuzz target and benchmark has a Rust test with the same inputs, or a reason it has none. The tables are in
the port maps. Fuzz targets run their seeds as ordinary tests; benchmarks are one memory test (see Budgets).

| Part | Port map | What it holds |
|---|---|---|
| Disc files, index, playlists, clips, chapters, consistency, test discs | [core](port-map/core.md) | 11 robust, 2 UDF, 3 lead, 5 quirks, 1 integration and 1 no-network test, and 8 fuzz targets; all builders of the Go test files |
| VM, menus, subtitles, sounds, transfer | [vm](port-map/vm.md) | 7 quirks, 3 transfer, 2 limits and 3 new fuzz tests |
| Ranking, program reading, class constants, scenarios | [rank](port-map/rank.md) | 19 synthetic scenarios, 8 rank scenarios, 3 property tests, the ZIP64 tests, and the memory budget in place of 3 benchmarks |
| Navigator | [nav](port-map/nav.md) | 5 quirks, 2 fuzz tests and 1 new test; every quirks test is ported |
| Session and guide | [session](port-map/session.md) | the player tests, 4 session tests from the old server, and new tests for locks, menu views, items and Java discs |
| libbluray second opinion | [libbluray](port-map/libbluray.md) | 6 library tests and 2 cross-check tests, with the feature |
| BD-J host | [bdj](port-map/bdj.md) | the BD-J, hostile, attack and platform tests; `TestConfinedHasNoNetwork` is `tests::confine::confined_has_no_network` |
| Module routes, store, sources, prefs | [module](port-map/module.md) | the API tests, the sources tests, the data-with-module test, and `witty check --strict` and `witty test` for the routes and screens |
| Command line | [cli](port-map/cli.md) | 9 new tests (Go had none) |
| Disc check, `commands/`, `helper/`, the module's main | [diagnose](port-map/diagnose.md) | 12 engine tests and 4 module tests (Go had none); two Go tests of the helper wire have no counterpart |

## What differs from Go

- JSON writes `[]` where Go wrote `null` for an empty list (one case stays `null`: `rank json` of a disc with no inconsistencies).
- `serde_json` does not escape `<`, `>` and `&` as Go did.
- Errors that come from the engine are the Rust engine's words.
- A bare `wittybluray` is the module, where it used to print the usage.
- `render` says so and exits 1 when a menu page has nothing to draw.
- The session's timeline gives `Media.segments`; the old server's preroll, joins and holes for FFmpeg inputs have no field and are not ported.
- Tone mapping, the maximum height and the deinterlace choice belong to the host's transcode, which is given `hdr` and `pictureHeight`.
- A text subtitle's outline colour and a slideshow's music are in the session contract (`SubEvent.outline`, `Presentation.music`).
- `ButtonView.cmd` (debug only) is dropped.

## Per-disc views (WittyDisc a34508a)

WittyDisc's disc-settings and disc-names views are mounted with the routes and listed in `api.json`. The names have one store, `disc.<item>.names`: `PUT /discs/{item}/labels`, the names view and the player's chapter names (`StoredLabels`) all read and write it. Play links take the disc's own settings (`disc_play_query`): "Play the film" starts as they say, and every row keeps the insert effects. `witty.json` carries `manifest_fragment("views", KINDS)` (test `manifest_has_the_disc_dialogs`), `api.json` the contract's routes and named schemas, and `build.rs` writes the two views into `views/` (ignored by git) for `witty pack`. The host serving views is RS5c/f.

## Play addresses for the server's items (DSC-026)

The host finds Blu-ray images and folders itself, so the module does not claim them with scanIdentify. It declares `scan {libraryKinds: [movies, shows, anime, videos, discs], process: main, describe: true}`. Its scanDescribe (`scan.rs`) sets the play route `/play/disc/wittybluray/{item}` on `bluray-iso` and `bluray-folder` items, answers an empty `Described` and needs `library.write`.

The host lets a module that only described an item set its route while no other module's route is there (core's RS5b; witty-host f187cea). A refusal means another module owns the link, so it is not retried.

A 5xx from the host is returned as an error. The tests are `tests::describe_sets_a_blurays_play_route`, with a fake host, and `tests::describe_on_the_host_sets_or_leaves_the_play_route`. The second runs on the SDK's test host (`Options::described`, `Options::play_route_by`): the route is set on a described item, and refused with 403 WM4009 over another module's route, which stays. DSC-026 stays partial until the server's RS5b lands with a test.

## The shared feature disc.playback

The module offers WittyDisc's `disc.playback` 1.1.0 (what WittyTV's disc channels and previews call): `main.rs` wraps the module with `witty_disc_routes::playback::playback`, `witty.json` carries its `provides` and `features.provide`, and `build.rs` writes `disc.playback.json` (ignored by git). Test: `tests::manifest_offers_disc_playback`; the calls are WittyDisc's (`tests/http.rs::another_module_lists_a_discs_titles_and_streams_one_through_disc_playback`).

## Gaps

- **The Windows libbluray loader** is compiled and its refusals are tested on Windows, but no real libbluray has been loaded there: the build PC has none.
- **Linux limits** (`/proc`) are covered by parser tests only; the real-Java tests ran on macOS.
- **The transcode request** at the pinned SDK has no `hdr` or picture height, so the module does not send them.
- **Secondary audio and picture in picture** are recorded, not mixed in; the 2D view of a 3D disc plays.
- **A sub-path audio stream** is laid out as its own `Media`, but a `Presentation` holds one, so only a slideshow's music is carried.
- **The cross-check with a real libbluray** is proven against libbluray 1.3.4 on the build PC's Linux: the engine's `crosscheck::cross_check_with_installed_libbluray` and, through the `libbluray` process as the host runs it, `libbluray_process::a_real_libbluray_reads_the_disc_as_wittybluray_does` agree with WittyBluray on the synthetic folder (the same feature; lengths, chapter counts and angles). libbluray still refuses the synthetic UDF image (its Logical Volume Descriptor carries no OSTA domain ID), so the image is compared by this engine only; that stays a gap.
- **`declares.logTopics`** carries ids only; the topics' labels are in `docs/description.md`.
- **No `check`, guide or play routes** existed in the Go Blu-ray API; the check is new in Rust.

- **The play address of server-built items (DSC-026, partial).** The page rows go to `/play/disc/wittybluray/{item}?mode=…` and carry it as `playRoute`; the film's row adds `&t=` from a resume point (`tests::rows_that_play_carry_play_route`). Library rows and item pages are built by the server, and the SDK has no hook yet for a module to give them `playRoute`. The `fx=` part waits for the disc settings view.

- **Linux namespaces for Java (BLU-046):** ported; the tests (`tests::confine`) run only on Linux and skip where unprivileged user namespaces are refused (Ubuntu 24.04 refuses them by default through AppArmor). Not yet seen run un-skipped.

## Windows handoff

Run on Windows: CI's `windows-latest` (with Java: the hostile-disc tests, `usage_of_a_running_process_is_read`, the link and `bdj` process tests, `bdj_runs_the_java_titles_with_a_real_java`) and the Windows build PC (`ssh windows-pc`, no Java there, so the Java tests skip: `wb.ps1`, or a clone in `D:\WittyDev\Github\rust-bluray` with `CARGO_TARGET_DIR` on D:). Java's usage is read from Windows itself and Java is ended with TerminateProcess, as 0.9 did. Not run there with a real library: the libbluray loader's `LoadLibraryExW` call (the tests load a file that is no library, which it refuses).

To build and test on the Windows PC (`ssh windows-pc`, repositories in `D:\WittyDev\Github`):

1. Clone `wittywilla/WittyBluray`, branch `rust-0.10`, into `D:\WittyDev\Github\WittyBluray`. Install Rust 1.96 (MSVC) and the `witty` tool: `cargo install --locked --git https://github.com/wittywilla/WittyModule --branch sdk/witty-0.10 witty-cli`.
2. Set `CARGO_TARGET_DIR` to a folder on D:. Set `TMP` (or `WITTYBLURAY_TMP`) to an NTFS folder on D: too: the synthetic discs are written there. The 90 GB sparse-file test is skipped on Windows by itself.
3. Install a Java 8 or newer and set `JAVA_HOME` to it. Set `WMS_REQUIRE_JAVA=1` so a missing Java fails instead of skipping.
4. Run `cargo test --workspace`, then `witty check --strict` and `witty test`.
5. By hand: `cargo run -p wittybluray -- bdj <disc> 20` on a disc with Java menus, and watch that closing the module leaves no `java.exe` behind. Check a disc path with a drive letter and backslashes.
6. The real-disc tests (`real_disc`) need `WMS_TEST_BD` pointing at the tester's own disc; never commit or publish it.
