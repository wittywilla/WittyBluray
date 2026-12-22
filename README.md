# WittyBluray

Plays Blu-ray images and `BDMV` folders in WittyMediaServer the way a player does, with their menus, including 4K, HDR and 3D discs. You need it if your disc libraries hold Blu-rays.

It's a module of [WittyMediaServer](https://github.com/wittywilla/WittyMediaServer) ([wittymediaserver.com](https://wittymediaserver.com)), on module API 7: the server starts it when a Blu-ray is wanted and stops it when it is idle. This version is for WittyMediaServer 0.10.0-alpha and later, as its `witty.json` says.

<!-- pictures -->

![A Blu-ray playing in a browser](docs/images/bluray-menu.webp)

<sub>A Blu-ray image, in a browser. [Sita Sings the Blues](https://archive.org/details/SitaSingsTheBlues_201812), Nina Paley, [CC0](https://creativecommons.org/publicdomain/zero/1.0/).</sub>

![A Blu-ray's page](docs/images/bluray-item.webp)

<sub>A disc's page in WittyMediaServer. [Sita Sings the Blues](https://archive.org/details/SitaSingsTheBlues_201812), Nina Paley, [CC0](https://creativecommons.org/publicdomain/zero/1.0/).</sub>

![A message saying the disc is encrypted](docs/images/bluray-refused.webp)

<sub>An encrypted pressing gets a plain message, and nothing unlocks it. [Big Buck Bunny](https://peach.blender.org/), Blender Foundation, [CC BY 3.0](https://creativecommons.org/licenses/by/3.0/), from a disc pressed by Imagion AG.</sub>

<!-- /pictures -->

## What it does

- **Plays the disc's own program:** first play, titles, interactive and pop-up menus with animated highlights, chapters and the navigation timer, through a virtual machine for the disc's commands.
- **Reads without mounting:** `.iso` and `.img` images and `BDMV` folders, through WittyDisc.
- **4K and HDR:** it reads 2160p HEVC streams with their HDR10, HDR10+ and Dolby Vision flags, and tells the server, so a player can choose what to do on an SDR screen.
- **Subtitles** from the disc's presentation graphics and text subtitles, read in windows so a large film is never scanned whole.
- **Java (BD-J) menus,** when you turn this on. The Java they need comes with the module, so there is nothing to install. They run through the host's sandbox; when they are off, or can't run, the disc plays from its playlists, with a note saying why.
- **Finds the feature among decoys.** Every playlist is scored from the disc's unencrypted navigation alone: distinct versus total time; repeated, shuffled or missing clips; fake short clips; how each clip joins the next; chapters, streams and file sizes; and where the disc's HDMV program leads, read by following its registers without running it, or what its Java program names, read from its class files. The real film is picked among the hundreds or thousands of decoy playlists some discs carry, each cut of a film with several is listed, a TV disc's episodes come in order, and the answer comes with its reasons and a confidence. See [docs/PLAYLIST-HEURISTICS.md](docs/PLAYLIST-HEURISTICS.md).
- **Reads copies that went wrong.** Every length in every file is checked, a damaged part of a file is left out and named, each structure falls back on its `BACKUP` copy when it is missing, unreadable or contradicts the rest of the disc, and playlists, clip information and stream file sizes are checked against each other. A copy with no `index.bdmv` or `MovieObject.bdmv` plays from its playlists.
- **Refuses encrypted discs.** AACS-encrypted discs are refused and BD+ is not run. Nothing is decrypted. The server makes its own check as well, whatever a module says.
- **Checks a disc.** An administrator's **Check this disc** (and the host's library check) reports what is wrong with a copy, presses every menu button and lists the dead ends.
- **Diagnoses a folder or an image.** An administrator picks one, in a library or not, and learns what is on it, what is damaged and whether it is copy-protected.
- **Tells you what's on a disc.** The `wittybluray` command-line tool reports all of this, simulates the menus and draws menu pages.

It doesn't do these yet:

| Not yet | What happens instead |
|---|---|
| A second opinion from libbluray | Yes, when the setting is on; it comes with the module; never for an encrypted disc |
| Java menus in a process of their own | They run inside the module's process until the host offers a way to start a second one |
| Secondary audio, picture in picture | The disc's choice is recorded, not mixed in |
| The second view of a 3D disc | The 2D view plays, and the second view is reported |

Every open gap is listed in [docs/RUST-PORT.md](docs/RUST-PORT.md). How to use it is in **Help** inside WittyMediaServer: see Blu-rays.

## How to get it

An admin adds it from the module store inside WittyMediaServer: **Settings, Module store**, then **Browse**, then **Install** on WittyBluray. This version is built for module API 7 and fits WittyMediaServer 0.10.0-alpha and later. Servers 0.9.x keep the 0.6.x line.

## What it needs

- The server's `transcode`, which turns a playlist into a stream.
- [WittyDisc](https://github.com/wittywilla/WittyDisc)'s crates, which read the images (`witty-isofs`, `witty-disc-fs`) and serve the disc session's routes (`witty-disc-session`, `witty-disc-routes`). They are built in.
- No media comes with it.

It's written in Rust, from the published disc structure, and contains no code from other players. The engine has no network code. The calls into libbluray are in a program of their own, `wittybluray-libbluray`, which runs as the module's `libbluray` process.

## Settings

The host draws these from `settings.json`.

| Setting | What it does |
|---|---|
| Java menus (BD-J) | Runs the Java programs some Blu-rays use for their menus. Off by default. Off: those discs play from their playlists |
| Your own Java | Empty: the Java that comes with the module. Otherwise a Java of yours (8 or newer) to run instead: the program, or its folder. No other Java on the machine is looked for |
| Region | A, B or C: the region the player says it is, for discs that check |
| Age for parental checks | The age the player gives discs that check it. 0: no limit |
| Audio, subtitle and menu language | The language a disc starts in when it has it, as a two or three letter code. Each person's own |
| Country | The two-letter country the player says it is in, for discs that ask |
| Low power | Cheaper picture handling, for a small computer: faster to start, a little less sharp |

## Its part of every app

A Blu-ray's page in every WittyMediaServer app comes from this module's `screens.json` and its `GET /discs/{id}` answer. Between the title's header and its cast, in this order, each section is left out when it has nothing to show:

| Section | What it shows |
|---|---|
| This disc can't be played | An encrypted disc: what happened, that nothing was changed or copied, and what the disc's index still says |
| Feature Presentation | Play the film (the whole of it, however the disc cuts it up) and how many scenes it has |
| Scenes | The film's chapters as pictures, each playing from its start |
| Episodes | A TV disc's episodes in viewing order |
| Other versions | Other cuts and camera angles than the one Play plays |
| Bonus material | The disc's other playlists worth watching, without its decoys |
| Disc menus | Shortcuts straight into the disc's own menus |
| Why this playlist | Which playlist is the film, why, how sure the engine is, and the other candidates |
| Diagnosis | What was wrong with this copy and what was mended, and for an administrator **Check this disc** |

**The player is each app's own:** playing the disc, its menus and buttons, and the remote are the app's native player screen, from the disc session's routes, which WittyDisc's `witty-disc-routes` serves. An administrator names playlists and chapters, and chooses another film than the engine's pick, from the page.

## The parts

| Path | What it is |
|---|---|
| `crates/witty-bluray` | The engine: the disc's files, its program, the virtual machine, menus, subtitles, which playlist is the film, the disc check, the Java host, the disc session (`witty_bluray::session`), and what is asked of libbluray (feature `libbluray`) |
| `crates/wittybluray-libbluray` | The module's `libbluray` process, with libbluray's source built in |
| `crates/wittybluray` | The module and the command-line tool, one program: its routes, a disc's page, the store, settings, the disc check and `cli.rs` |
| `scripts/java-runtime.sh` | Makes the small Java runtime the menus run on, with `jlink`, from the OpenJDK build `scripts/java-runtime.lock` pins. `witty test` and `witty pack` run it (`build.bdj`, `scripts/build-bdj.sh`) for the platform they build, into `bundled/<platform>/java` |
| `bdj/` | The Java side of the Java menus: `java/` is the source, `runtime.jar` is built from it and embedded in the engine, `testdata/` holds test JARs |
| `witty.json`, `api.json`, `settings.json`, `screens.json` | The manifest, the routes, the settings and the page's sections |
| `docs/` | `RUST-PORT.md` (the design: decisions, budgets and gaps), `PLAYLIST-HEURISTICS.md`, `description.md` |

## Building and testing

You need Rust 1.96 and the `witty` tool (`cargo install --locked --git https://github.com/wittywilla/WittyModule --branch sdk/witty-0.10 witty-cli`).

```bash
cargo build --release -p wittybluray
```

```bash
cargo fmt --check
```

```bash
cargo clippy --workspace --all-targets -- -D warnings
```

```bash
cargo test --workspace
```

```bash
witty check --strict
```

```bash
witty test
```

The memory budget (`cargo test -p witty-bluray --features synth --test memory_budget -- --nocapture`), the parsers' fuzz seeds and the ranking scenarios run with the tests. Tests that start Java use `WMS_TEST_JAVA`, else `JAVA_HOME`, else the runtime `scripts/java-runtime.sh` made in `bundled/`, and skip where there is none (the `bdj` command's test: `WITTYBLURAY_JAVA`); `WMS_REQUIRE_JAVA=1` makes a skip a failure. The real-disc test uses the tester's own disc (`WMS_TEST_BD`); without one it skips. `bdj/runtime.jar` is built by `bdj/java/build.sh`, which needs a JDK 11 or newer; you only need that to change the runtime.

To look at a disc by hand:

```bash
cargo run -p wittybluray -- info MY_DISC.iso
```

| Command | What it shows |
|---|---|
| `wittybluray info <disc>` | Titles, the disc's program, playlists, clips and streams, 3D and HDR flags |
| `wittybluray rank <disc> [json]` | Which playlist is the feature and why: every playlist scored, the confidence, editions, episodes, chapters, and what in the copy disagrees |
| `wittybluray playlist <disc> <n>` | Every item, stream and chapter of one playlist |
| `wittybluray menu <disc> <playlist>` | A playlist's menu: pages, buttons, every command |
| `wittybluray walk <disc> [button...]` | Simulates inserting the disc, then pressing menu buttons by id |
| `wittybluray render <disc> <dir>` | The first menu's pages as PNG files |
| `wittybluray bdj <disc> [seconds [picture.png [key...]]]` | Java titles and what their code needs; with Java, runs them, pressing the keys named |
| `wittybluray version` | The version (also `--version`, `-v`) |

With no command the program is the module, so a host can start it.

### libbluray as a second opinion

WittyBluray's own reading uses no libbluray code. For a second opinion the module ships a separate program, `wittybluray-libbluray`, with libbluray 1.5.0 built in, so there is nothing to install. Turn on "Ask libbluray for a second opinion", and an administrator's "Compare with libbluray" asks it. The program sees only a copy of the disc's navigation files. The command line asks the program you name:

```bash
wittybluray rank <disc> --libbluray target/release/wittybluray-libbluray
```

Playlists, lengths, chapters, angles and the title it would play are compared with WittyBluray's. Disagreements are listed and lower the ranking's confidence; WittyBluray's own answer is never replaced. It never decrypts: a disc is only handed over when its streams are clear and it has no `AACS` and no `BDSVM` folder, no key file is given, and the parts of libbluray that load a decryption library or start Java aren't in the program.

libbluray is VideoLAN's, under the LGPL 2.1 or later. Its source is in `crates/wittybluray-libbluray/vendor`, with fixes for damaged discs, so you can build the program with a version of your own.

### As a library

`witty_bluray::open` opens an image or folder (`open_fs` any `witty_disc_fs::DiscFs`), and `witty_bluray::Nav` is the navigator: `start`, `press_button`, `playlist_ended` and the rest return a `Step` saying what to do next. Check `Disc::encrypted` first. `Disc::main_playlist()` is the feature. `Disc::analyze`, `rank_playlists`, `episodes` and `explain` give the whole ranking, with the same shape as WittyDVD's. `Playlist::chapters` gives a playlist's chapters on its playing time and `Disc::consistency` where the copy's structures disagree. `witty_bluray::session::open` gives a disc session on WittyDisc's contract.

The decisions, budgets and gaps are in [docs/RUST-PORT.md](docs/RUST-PORT.md).

## Licence

GNU Affero General Public License v3.0 (or later): see [LICENSE](LICENSE) and [NOTICE](NOTICE). If you redistribute it or build on it, please keep the NOTICE attribution. It's an original implementation and contains no code from other players. `bdj/runtime.jar` is original code that re-implements the published interfaces disc applications link against, and contains no Java runtime. The packages also hold a Java runtime made from OpenJDK (GPL-2.0-only WITH Classpath-exception-2.0) and, on Linux, IBM Plex Sans (OFL-1.1): see NOTICE.

## Releasing

`witty bump` raises the version everywhere it is written; `witty needs-bump` fails when code changed since the last tag and the version didn't. A tag `v<version>` builds, signs and publishes the packages (`witty pack`, with the `WITTY_KEY` secret of the `release` environment). How releases and withdrawals work is in the SDK's [RELEASING.md](https://github.com/wittywilla/WittyModule/blob/sdk/witty-0.10/docs/RELEASING.md).

<!-- witty -->
## Releases

A `v<version>` tag that matches `witty.json` builds the packages, signs them and publishes a release
(`.github/workflows/release.yml`). The *withdraw* workflow on the *Actions* tab takes a version back.
<!-- /witty -->

## Legal

WittyBluray is an independent open-source project. It isn't associated with, sponsored by or
endorsed by the Blu-ray Disc Association, any film studio or any other player project. “Blu-ray” and
“Blu-ray Disc” are trademarks of the Blu-ray Disc Association; WittyBluray isn't a licensed or
certified Blu-ray product and uses no Blu-ray logo. AACS-encrypted discs are refused, BD+ isn't run,
nothing is decrypted, and no media comes with it: you're responsible for having the rights to what
you open. Any third-party names here only describe what it works with, and belong to their owners.
It's provided “as is”, with no warranty; see [LICENSE](LICENSE). Local law applies to how you use
it. This isn't legal advice.
