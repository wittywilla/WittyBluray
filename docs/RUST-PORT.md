# WittyBluray: design, budgets and gaps

WittyBluray is Rust on module API 7, in two crates:

- `crates/witty-bluray` is the engine: the disc's files and program, the navigation virtual machine, menus,
  subtitles, which playlist is the film, the disc check, the Java (BD-J) host, the disc session (`witty_bluray::session`)
  and what is asked of libbluray (feature `libbluray`, which the module turns on). libbluray itself is in `wittybluray-libbluray`.
- `crates/wittybluray` is the module binary and the command-line tool. A bare start is the module; a
  command name (`info`, `rank` and so on) is the tool.

The Java under `bdj/` stays Java. `bdj/runtime.jar` is built from `bdj/java/` and embedded in the engine with
`include_bytes!`; it is written to the module's data folder when Java is probed or started.

## Budgets

The worst disc's memory is counted in bytes: `crates/witty-bluray/tests/memory_budget.rs` is a test binary of its own,
whose global allocator is wrapped by the `cap` crate (a dev-dependency), so nothing else's allocations are counted.
It builds the stress disc (`synth::big_disc(2000)`), opens it and ranks it (`open_source` and `Disc::analyze`), and
asserts the peak and the total.

Run it with `cargo test -p witty-bluray --features synth --test memory_budget -- --nocapture`.

| What | Measured | Limit |
|---|---|---|
| Peak held at once, opening and ranking 2,000 playlists, above the disc's own files | 36.7 MiB | 56 MiB |
| Allocated in all while doing so | 68.5 MiB | 104 MiB |

Measured on 2026-12-17, macOS arm64; debug and release builds count the same bytes. Time is held by
`large_disc_is_bounded` (growth, not an absolute figure).

## Build facts

- `witty` (WittyModule) is pinned at one rev, spelled in full in `Cargo.toml`. `witty-disc-routes` (WittyDisc) is pinned there too, and must be built on the same `witty` crate so `Cx` and the routes are one type.
- Java comes in the package: `bundled/<platform>/java`, a `jlink` runtime of Eclipse Temurin's OpenJDK 25 (21 on Windows on Arm, which has no 25) with `java.base`, `java.desktop`, `java.xml` and `jdk.charsets`, without the classes and libraries that reach a network, start a program, print or make sound. It is the only Java ever started; tests alone can name another. `scripts/java-runtime.sh` makes it from the builds and checksums in `scripts/java-runtime.lock`; `build.bdj` in `witty.json` runs `scripts/build-bdj.sh` before the `bdj` program is built. The repository keeps only each folder's `NOTICE.txt`.
- Fonts: the Linux and macOS runtimes have four font files of their own. On Linux `lib/fontconfig.properties`, which the engine names as Java starts, says so: the system's fonts aren't used. In a room on macOS `witty/bdj/Letters.java` puts them in the place of the names every Java has; outside one, Java draws with the system's there.
- **The module has the server start Java, in a room (`startRoom`), and never starts it itself.** The room reads Java's folder, `runtime.jar` and the disc's extracted program, writes one folder of the session's, and has standard input and output and nothing else. The process `bdj` asks for it (`crates/wittybluray/src/rooms.rs`, `bdj/room.rs`), under the optional permission `rooms.run`. It asks `getRoomSupport` first; where a part of the room is missing nothing is started and the disc plays without its menus. A room tells nobody its process, so on Linux the platform in it says each second what memory, processor time and threads it uses (`Usage.java`), and the same limits as ever end it; a Java that says nothing is ended too. On every system the server itself holds the room to 840 MB, 2 cores over a minute, 512 threads and 12 hours (`rooms.bdj` in `witty.json`).
- **Where a disc's Java may run is one list, `PROVEN` in `bdj/here.rs`: Linux on x64 and macOS on Apple silicon, for the module's rooms and for Java the engine starts itself.** A pair is listed only when every limit is kept there and the run below has passed, with its record in `SANDBOX-RUNS.md`. Every other pair is off: those discs play without their menus. Programs that use the engine without a server start Java in a box of their own, as below.
- Java runs in a box of the system's (`bdj/confine.rs`; `outer_box()` says which parts there are). Linux: Landlock for files and programs (whole from kernel 6.2), seccomp for sockets and other processes, and user, network, IPC and name namespaces where they are allowed. macOS: `sandbox-exec` with `bdj/box.sb`, which names everything it allows itself and imports no profile of the system's. Windows: an AppContainer and a job (`witty-sandbox`). Inside somebody else's box there is no place for another, so `bdj::here()` says no there. **Java is started in two places (`bdj/proc.rs`, and `bdj/room.rs` by the server), and only where `here()` says yes**; no setting or program gets past it. Elsewhere there is no box. Where a part that `outer_box()` promised can't be put on, Java doesn't start.
- Libbluray is compiled from source in `wittybluray-libbluray`, so the decryption loaders, the Java host and the shared-library loader are left out.
- The engine has no `unsafe` except round a disc's Java, and the calls into libbluray (each block with a `SAFETY` note).

## Gaps

- **The bundled Java runs a disc's menus on Linux (x64) and macOS (Apple silicon).** The others are built by the same script and checked for what they must not hold, and have not been run.
- **Two walls, each tried by itself (`tests::attack`):** `sandbox_holds` is both; `the_rules_in_java_hold_alone` has no box, `the_box_holds_alone` has a plain Java program in the platform's place. That program also runs with neither, where each attempt must succeed. Only this crate's own tests can take a wall away. `WITTY_WHOLE_JAVA` names a whole JDK to run them with as well: the package's Java lacks the classes many attempts need.
- **The run that proves a room is `scripts/room-trial.py`:** it packs trial builds, has a real server install them, and opens the test disc that tries every way out, with both walls and with the room by itself (the package's Java and a whole JDK), then Java that takes too much processor time or too many threads, which the server has to end, then the disc that calls what real discs call. It has to pass on a system and processor before `PROVEN` may list them, and again after every change of the SDK, Java or `bdj/`. Trial builds have a feature of their own (`trial`); `scripts/check-package.py` refuses a package with one.
- **A disc's storage (`bdj/keep.rs`)** is a folder of its session, gone with it. When the session ends well, the files in its applications' own folders (`<organisation>/<application>`, 1 MB at most) are kept for the same disc's next session, under a name worked out from its whole program. The player ends a menu that holds more than 72 MB or 4096 files.
- **What crosses the pipe (`bdj/said.rs`):** every message from Java is in one list, with its number of arguments and the bounds of each; they are numbers, and are written anew. Anything else ends the process. Text of a disc's goes to the log only. Lines to Java are in a list too, and disc code sees its files as `/disc`, `/store` and `/temp`. A new message goes into that list first.
- **Before any release, `tests::attack::sandbox_holds` must pass on the bundled Java of every platform** (25; 21 on Windows on Arm), run with `WMS_REQUIRE_JAVA=1` so it can't skip, with `tests::bdj::this_java_knows_every_limit_it_is_given`. The box round a disc's Java rests on no security manager and no policy file, which Java 24 dropped: it is `Sandbox.java`'s list, `ClassPatch.java`, `NoNetwork.java` and, outside Java, `confine.rs` and `limits.rs`. The list allows whole classes, and `Sandbox.refusedCall` single methods of them not. Read what the allowed classes gained each time the bundled Java moves on.
- **`bdj/runtime.jar` and `bdj/testdata/attack.jar` are built, not written:** after any change in `bdj/java` run `JDK=<folder> sh bdj/java/build.sh` (a JDK 21 or newer) and commit them with it.
- **The box outside Java (BLU-046):** `tests::confine` and `sandbox_holds` pass on macOS and Linux with the bundled Java 25. On Windows Java stays off: run them there, then list it in `bdj/here.rs`. Run with `WITTY_REQUIRE_BOX=1`, so that a part that is missing fails instead of skipping (and `WITTY_REQUIRE_NAMESPACES=1` on Linux), with `tests::attack::sandbox_holds`, which starts a real Java in the box.
- **Picture in picture** stays in the place it has when it is first seen: the host takes one place, so a disc that moves its picture in the middle of a scene is followed at the next jump only. A picture with see-through parts (luma key) is shown as a rectangle. The 2D view of a 3D disc plays.

## Windows handoff

Run on Windows: CI's `windows-latest` (with Java: the hostile-disc tests, `usage_of_a_running_process_is_read`, the link and `bdj` process tests, `bdj_runs_the_java_titles_with_a_real_java`) and the Windows build PC (`ssh windows-pc`, where the Java tests skip until the runtime is made or `WMS_TEST_JAVA` is set). Java's usage is read from Windows itself, and Java is ended with TerminateProcess. Not run there with a real library: the libbluray loader's `LoadLibraryExW` call (the tests load a file that is no library, which it refuses).

To build and test on the Windows PC (repositories in `D:\WittyDev\Github`):

1. Clone `wittywilla/WittyBluray`, branch `testing`, into `D:\WittyDev\Github\WittyBluray`. Install Rust 1.100.1 (MSVC) and the `witty` tool: `cargo install --locked --git https://github.com/wittywilla/WittyMediaSDK --branch testing witty-cli`.
2. Set `CARGO_TARGET_DIR` to a folder on D:. Set `TMP` (or `WITTYBLURAY_TMP`) to an NTFS folder on D: too: the synthetic discs are written there. The 90 GB sparse-file test is skipped on Windows by itself.
3. In Git Bash, make the module's own Java: `sh scripts/java-runtime.sh windows x64 bundled/windows-x64/java`. Set `WMS_REQUIRE_JAVA=1` so a missing Java fails instead of skipping.
4. Run `cargo test --workspace`, then `witty check --strict` and `witty test`.
5. By hand: `cargo run -p wittybluray -- bdj <disc> 20` on a disc with Java menus, and check that closing the module leaves no `java.exe` behind. Check a disc path with a drive letter and backslashes.
6. The real-disc tests (`real_disc`) need `WMS_TEST_BD` pointing at the tester's own disc; never commit or publish it.
