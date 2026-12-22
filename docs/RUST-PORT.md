# Design: decisions, budgets and gaps

WittyBluray is Rust on module API 7, in two crates:

- `crates/witty-bluray` is the engine: the disc's files and program, the navigation virtual machine, menus,
  subtitles, which playlist is the film, the disc check, the Java (BD-J) host, the disc session (`witty_bluray::session`)
  and what is asked of libbluray (feature `libbluray`, which the module turns on); libbluray itself is in `wittybluray-libbluray`.
- `crates/wittybluray` is the module binary and the command-line tool. It is one program: a bare start is the module, a
  command name (`info`, `rank` and so on) is the tool.

The Java under `bdj/` stays Java. `bdj/runtime.jar` is built from `bdj/java/` and embedded in the engine with
`include_bytes!`; it is written to the module's data folder when Java is probed or started.

## Budgets

The worst disc's memory is counted in bytes, the way WittyDVD does: `crates/witty-bluray/tests/memory_budget.rs`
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
| libbluray is asked in a third process, `libbluray`: a helper program of its own (`crates/wittybluray-libbluray`, `helper: true`) with libbluray 1.5.0 compiled in from source, on demand, idle stop 2 minutes, 64 MB, only the `data` permission. The main process checks policy first (an encrypted disc, or one with an AACS or BD+ folder, never starts it), copies the disc's navigation files into `data/libbluray/<session>/BDMV` (`libbluray::export`: never a stream, AACS, BD+ or certificate file; empty stand-ins for the streams), asks over the route `libblurayLink` and removes the folder (`libbluray_link.rs`). The setting `libbluray` (off) turns it on. | An administrator can compare the engine's reading with libbluray's (BLU-004, BLU-008, BLU-015, BLU-072, DVD-007, DSC-023, SET-145, BIM-219) with nothing to install. A fault in the C code takes down only its process, which never sees the host's media. The source is built in rather than loaded, so the decryption loaders, the Java host and the shared-library loader can be left out altogether (`src/without.c`), and one build script serves every system. |
| Java is confined by namespaces (`bdj/confine.rs`): on Linux, user, network and IPC namespaces, only the server's own ids mapped, groups refused. | Security: the host sandbox is not built yet, and even then gives a module's children no network namespace, so the module keeps its own wall. It is the same for the package's Java and an administrator's own: nothing is allowed by path. Where unprivileged user namespaces are refused, Java runs as on macOS, FreeBSD and Windows: its own process group, a minimal environment, limits watched from outside, the runtime's own checks (`bdj::confined()` says which). No parent-death signal is set: Linux sends it when the starting *thread* ends, and the module opens discs on worker threads; the runtime ends when its stdin closes instead. The only `unsafe` in the engine is this module's `pre_exec`. |
| BD-J runs in a second process, `bdj` (on demand, idle stop 2 minutes, 840 MB, only the `data` and `programs` permissions), never in `main` (128 MB, the most `witty test` lets an always-running process declare: up to two discs read at once, each measured under 56 MiB by tests/memory_budget.rs, and 32 analyses kept; no `programs`). The main process puts a session's program files in the data folder (`bdj::export_program`) and reaches `bdj` over a socket the host relays (route `bdjLink`, `x-witty-process: bdj`): `bdj::RemoteJava` on main's side, `bdj::serve_link` on Java's (`java_link.rs`). The Java status page asks `bdj` too. | A disc's code, or Java dying, takes down only `bdj`: the session hears an `exit`, says the menu stopped and plays the feature, and the next session starts `bdj` again. The 768 MiB Java limit and its namespaces stay with the `Host` inside `bdj`; 840 MB leaves `bdj` room for itself. `bdj` needs no disc reading or library access: it runs Java on the files main wrote. Main keeps the module's host client from its start hook, since the engine opens links outside any request. |
| Java comes in the package: `bundled/<platform>/java`, a `jlink` runtime of Eclipse Temurin's OpenJDK 21 with the modules `runtime.jar` needs (`java.base`, `java.desktop`, `java.rmi`, `java.xml`) and `jdk.charsets` for old text encodings. `scripts/java-runtime.sh` makes it from the builds and checksums in `scripts/java-runtime.lock`; `build.bdj` in `witty.json` is a command (`scripts/build-bdj.sh`) that makes it before it builds the `bdj` program, so `witty test` and `witty pack` always have it. `programs` lists it as `java/bin/java`, and `bdj` asks the host where it is (`listTools`), else looks in its own package. The `javaPath` setting names another Java; `JAVA_HOME`, the `PATH` and install folders are never searched. The repository keeps only each folder's `NOTICE.txt`, so `witty check` finds the folders `bundled` lists. | Users install nothing, and a disc's code runs on a Java we chose. The setting stays for whoever wants their own. |
| The Linux runtime carries four font files and `lib/fontconfig.properties`. | A server may have no fontconfig and no fonts, and Java then can't draw text at all. Java asks fontconfig first and reads this file only when that finds nothing. |
| Test JARs are stored (not deflated), and the JAR reader reads stored, deflated and ZIP64 entries itself (`miniz_oxide` only inflates). | No ZIP crate is needed, and every length is checked against the file. |
| The operations are the `operationId`s of `api.json` and the buttons of `screens.json`. | The module links the engine in-process; there is no helper process or command list. |
| A bare binary starts the module. | The command line shares the program, as WittyDVD does. An argument that is not a command is left to the module, so a host that passes arguments keeps working. |
| The version is 0.10.0, the same as the server's. | The module ships with the server release that brings the Rust modules. |
| Disc sessions are served by WittyDisc's `witty-disc-routes` (its Decision 8), pinned at rev `6f168e2e`. | One session contract and one set of routes for every disc module and every app. The module gives it its own opener and streamer. |
| `witty` (WittyModule) is pinned at rev `1a48f7a96185fcec5dd194e1b4852981763abf12`, spelled in full. | It must be the same crate as the one `witty-disc-routes` is built on, so `Cx` and the routes are one type. Another spelling of the same rev counts as a different source. |
| `Menu`, `Sounds` and `Effect` travel as serde types. | Any serde format works; the checks are made as they are decoded. |
| A synthetic disc's random numbers are an xorshift. | No `rand` crate is needed, and the discs are the same on every machine. |
| The engine has no `unsafe` except round a disc's Java. | The calls into libbluray are in `wittybluray-libbluray`, in one file, each block with a `SAFETY` note. |
| Warnings say "some retail discs", never whose. | No copyrighted names in code. |

## Tests

Fuzz targets run their seeds as ordinary tests; the memory budget is a test of its own (see Budgets).

## What a reader should know

- JSON writes `[]` for an empty list, and leaves out a playlist number that is not there (the film when none was found,
  the runner-up, the play-all playlist).
- `serde_json` does not escape `<`, `>` and `&`.
- A bare `wittybluray` is the module.
- `render` says so and exits 1 when a menu page has nothing to draw.
- The session's timeline gives `Media.segments`; the host's transcode is given the segments, not FFmpeg inputs.
- Tone mapping, the maximum height and the deinterlace choice belong to the host's transcode, which is given `hdr` and `pictureHeight`.
- A text subtitle's outline colour and a slideshow's music are in the session contract (`SubEvent.outline`, `Presentation.music`).

## Per-disc views (WittyDisc a34508a)

WittyDisc's disc-settings and disc-names views are mounted with the routes and listed in `api.json`. The names have one store, `disc.<item>.names`: `PUT /discs/{item}/labels`, the names view and the player's chapter names (`StoredLabels`) all read and write it. Play links take the disc's own settings (`disc_play_query`): "Play the film" starts as they say, and every row keeps the insert effects. `witty.json` carries `manifest_fragment("views", KINDS)` (test `manifest_has_the_disc_dialogs`), `api.json` the contract's routes and named schemas, and `build.rs` writes the two views into `views/` (ignored by git) for `witty pack`. The host serving views is RS5c/f.

## Play addresses for the server's items (DSC-026)

The host finds Blu-ray images and folders itself, so the module does not claim them with scanIdentify. It declares `scan {libraryKinds: [movies, shows, anime, videos, discs], process: main, describe: true}`. Its scanDescribe (`scan.rs`) sets the play route `/play/disc/wittybluray/{item}` on `bluray-iso` and `bluray-folder` items, answers an empty `Described` and needs `library.write`.

The host lets a module that only described an item set its route while no other module's route is there (core's RS5b; witty-host f187cea). A refusal means another module owns the link, so it is not retried.

A 5xx from the host is returned as an error. The tests are `tests::describe_sets_a_blurays_play_route`, with a fake host, and `tests::describe_on_the_host_sets_or_leaves_the_play_route`. The second runs on the SDK's test host (`Options::described`, `Options::play_route_by`): the route is set on a described item, and refused with 403 WM4009 over another module's route, which stays. DSC-026 stays partial until the server's RS5b lands with a test.

## The shared feature disc.playback

The module offers WittyDisc's `disc.playback` 1.2.0 (what WittyTV's disc channels and previews call: titles with their scenes' ends and pictures, and a title's stream from a chapter or a second, to a second, or as a cheap preview at most 360 lines tall, which goes to the host's transcode as `maxHeight`): `main.rs` wraps the module with `witty_disc_routes::playback::playback`, `witty.json` carries its `provides` and `features.provide`, and `build.rs` writes `disc.playback.json` (ignored by git). Test: `tests::manifest_offers_disc_playback`; the calls are WittyDisc's (`tests/http.rs::another_module_lists_a_discs_titles_and_streams_one_through_disc_playback`).

## Checking a disc

- An administrator's **Check this disc** is the module's own route, `POST /discs/{item}/check`; the host's library check (`extends.checks` `disc`) works through every Blu-ray in the library, and stops when it is cancelled.
- `wittybluray:diagnose` (`extends.diagnose`) checks a folder or an image an administrator picks by its path, in a library or not. WittyDisc's `check_path` opens it, and the engine's check runs on it, with libbluray's second opinion when that setting is on. Its two options come with WittyDisc's dialogs (`views/disc-settings/diagnose-options.json`): look for damage (on), press every menu button (off).

## Gaps

- **Linux limits** (`/proc`) are covered by parser tests only; the real-Java tests ran on macOS.
- **HDR and picture height** of a playlist are in the session's `Media` and in `StreamOptions`, but the pinned SDK's `TranscodeRequest` and `DiscMedia` have no field for them, so the server doesn't get them. It finds them in the stream. `StreamOptions.length` and `max_height` are sent.
- **Secondary audio and picture in picture** are recorded, not mixed in: the pinned SDK's `DiscMedia` names one video and one audio stream of one input, with no second input, mixing or placement. The 2D view of a 3D disc plays.
- **The log topics write nothing.** `nav`, `menus` and `bdj` are declared, but the pinned SDK doesn't tell a module which topics an administrator turned on, and the server keeps every line a module writes at one level. Writing each step always would fill the log.

- **Linux namespaces for Java (BLU-046):** the tests (`tests::confine`) run only on Linux and skip where unprivileged user namespaces are refused (Ubuntu 24.04 refuses them by default through AppArmor). Not yet seen run un-skipped.

- **The bundled Java has not been run yet.** The runtime script, `build-bdj.sh`, the font fallback and a package made with them are written, and no package has been built or tried.
- **A Windows package needs a newer `witty`.** `witty check` and `witty pack` refuse (WM1042) any `.exe` or `.dll` that imports the Visual C++ runtime, and OpenJDK's do. The x64 runtime carries all of it, beside each file that imports it. The Arm one carries `vcruntime140.dll` and `msvcp140.dll`, and uses the `api-ms-win-crt-*` part of Windows itself. The SDK's rule has to accept both.

## Windows handoff

Run on Windows: CI's `windows-latest` (with Java: the hostile-disc tests, `usage_of_a_running_process_is_read`, the link and `bdj` process tests, `bdj_runs_the_java_titles_with_a_real_java`) and the Windows build PC (`ssh windows-pc`, where the Java tests skip until the runtime is made or `WMS_TEST_JAVA` is set: `wb.ps1`, or a clone in `D:\WittyDev\Github\rust-bluray` with `CARGO_TARGET_DIR` on D:). Java's usage is read from Windows itself (starting a tool every second for each disc would cost more than the watch) and Java is ended with TerminateProcess (a disc's code can start no process, so there is no tree to end). Not run there with a real library: the libbluray loader's `LoadLibraryExW` call (the tests load a file that is no library, which it refuses).

To build and test on the Windows PC (`ssh windows-pc`, repositories in `D:\WittyDev\Github`):

1. Clone `wittywilla/WittyBluray`, branch `rust-0.10`, into `D:\WittyDev\Github\WittyBluray`. Install Rust 1.96 (MSVC) and the `witty` tool: `cargo install --locked --git https://github.com/wittywilla/WittyMediaSDK --branch testing witty-cli`.
2. Set `CARGO_TARGET_DIR` to a folder on D:. Set `TMP` (or `WITTYBLURAY_TMP`) to an NTFS folder on D: too: the synthetic discs are written there. The 90 GB sparse-file test is skipped on Windows by itself.
3. In Git Bash, make the module's own Java: `sh scripts/java-runtime.sh windows x64 bundled/windows-x64/java`. Set `WMS_REQUIRE_JAVA=1` so a missing Java fails instead of skipping.
4. Run `cargo test --workspace`, then `witty check --strict` and `witty test`.
5. By hand: `cargo run -p wittybluray -- bdj <disc> 20` on a disc with Java menus, and watch that closing the module leaves no `java.exe` behind. Check a disc path with a drive letter and backslashes.
6. The real-disc tests (`real_disc`) need `WMS_TEST_BD` pointing at the tester's own disc; never commit or publish it.
