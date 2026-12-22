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

- `witty` (WittyModule) is pinned at rev `1a48f7a96185fcec5dd194e1b4852981763abf12`, spelled in full. `witty-disc-routes` (WittyDisc) is pinned at rev `6f168e2e`, and must be built on the same `witty` crate so `Cx` and the routes are one type.
- Java comes in the package: `bundled/<platform>/java`, a `jlink` runtime of Eclipse Temurin's OpenJDK 21 with `java.base`, `java.desktop`, `java.rmi`, `java.xml` and `jdk.charsets`. `scripts/java-runtime.sh` makes it from the builds and checksums in `scripts/java-runtime.lock`; `build.bdj` in `witty.json` runs `scripts/build-bdj.sh` before the `bdj` program is built. The repository keeps only each folder's `NOTICE.txt`.
- Linux runtime: four font files and `lib/fontconfig.properties`, read only when fontconfig finds nothing.
- Java is confined by namespaces on Linux (`bdj/confine.rs`); where unprivileged user namespaces are refused, it runs in its own process group with a minimal environment and limits watched from outside.
- Libbluray is compiled from source in `wittybluray-libbluray`, so the decryption loaders, the Java host and the shared-library loader are left out.
- The engine has no `unsafe` except round a disc's Java, and the calls into libbluray (each block with a `SAFETY` note).

## Gaps

- **The bundled Java has not been run yet.** The runtime script, `build-bdj.sh`, the font fallback and a package made with them are written; no package has been built or tried.
- **Linux namespaces for Java (BLU-046):** the tests (`tests::confine`) run only on Linux and skip where unprivileged user namespaces are refused. Not yet seen run un-skipped. Linux limits (`/proc`) are covered by parser tests only.
- **HDR and picture height** of a playlist are in the session's `Media` and `StreamOptions`, but the pinned SDK's `TranscodeRequest` and `DiscMedia` have no field for them, so the server doesn't get them.
- **Secondary audio and picture in picture** are recorded, not mixed in: the pinned SDK's `DiscMedia` names one video and one audio stream of one input. The 2D view of a 3D disc plays.
- **The log topics write nothing.** `nav`, `menus` and `bdj` are declared, but the server keeps every line a module writes at one level.
- **A Windows package needs a newer `witty`.** `witty check` and `witty pack` refuse (WM1042) any `.exe` or `.dll` that imports the Visual C++ runtime, and OpenJDK's do. The SDK's rule has to accept the x64 and Arm runtimes as they are built.

## Windows handoff

Run on Windows: CI's `windows-latest` (with Java: the hostile-disc tests, `usage_of_a_running_process_is_read`, the link and `bdj` process tests, `bdj_runs_the_java_titles_with_a_real_java`) and the Windows build PC (`ssh windows-pc`, where the Java tests skip until the runtime is made or `WMS_TEST_JAVA` is set). Java's usage is read from Windows itself, and Java is ended with TerminateProcess. Not run there with a real library: the libbluray loader's `LoadLibraryExW` call (the tests load a file that is no library, which it refuses).

To build and test on the Windows PC (repositories in `D:\WittyDev\Github`):

1. Clone `wittywilla/WittyBluray`, branch `testing`, into `D:\WittyDev\Github\WittyBluray`. Install Rust 1.96 (MSVC) and the `witty` tool: `cargo install --locked --git https://github.com/wittywilla/WittyMediaSDK --branch testing witty-cli`.
2. Set `CARGO_TARGET_DIR` to a folder on D:. Set `TMP` (or `WITTYBLURAY_TMP`) to an NTFS folder on D: too: the synthetic discs are written there. The 90 GB sparse-file test is skipped on Windows by itself.
3. In Git Bash, make the module's own Java: `sh scripts/java-runtime.sh windows x64 bundled/windows-x64/java`. Set `WMS_REQUIRE_JAVA=1` so a missing Java fails instead of skipping.
4. Run `cargo test --workspace`, then `witty check --strict` and `witty test`.
5. By hand: `cargo run -p wittybluray -- bdj <disc> 20` on a disc with Java menus, and check that closing the module leaves no `java.exe` behind. Check a disc path with a drive letter and backslashes.
6. The real-disc tests (`real_disc`) need `WMS_TEST_BD` pointing at the tester's own disc; never commit or publish it.
