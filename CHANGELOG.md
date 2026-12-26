# Changelog

What changed in WittyBluray, newest first. What changed before it had a repository of its own is in the
[WittyMediaServer changelog](https://github.com/wittywilla/WittyMediaServer/blob/master/CHANGELOG.md).

## Unreleased

- **A player can offer Skip while a Java disc's opening clips play.** It is told which of the disc's own keys may pass a
  clip, and only where the disc's rules allow one. The disc decides what the key does.
- **A disc's menu doesn't run on for nobody.** Its Java ends within 30 seconds of the last player that asked about it.
- **The Java for a disc's menus isn't told the computer's name on any Linux**, also where the system lets it have no name of its own.

- **On Linux the Java for a disc's menus is given only the few system files it loads**, each by its name.

- **Needs a server from the same build or newer.** The server holds a disc's Java to its processor time and threads as well as
  its memory; one that can't refuses this version.


- **The disc's menu opens from a film started on its own.** A Java menu counts on what the disc runs first, so it now
  starts from there instead of staying on the last picture.
- Where the program that reads a disc can't start Java itself (a player's boxed disc reader on macOS), another can
  start it, in the same box, and hand over its pipes without reading them.

- Fixed: scene pictures are no longer black. Each is taken a few seconds into its chapter, a frame of one colour is
  never kept, and pictures stored before are made again.

- **Fixed:** scene cards show their pictures again.
- **Fixed:** more of the menus that discs write in Java now open, take the remote, play the film and come back. A menu that lives across the disc's titles keeps running, as it does on a player.
- **A disc's own menus run only where they can be shut in completely.** The setting is now Automatic or Off.
- **The server itself now starts the Java for a disc's menus, in a closed room** with nothing in it but that disc's menu files. The module asks for the permission "rooms" for it in place of "programs". The server also holds that Java to its memory, processor time and threads. Menus in Java run on Linux x64 servers and Macs with Apple silicon; everywhere else (Windows, Linux on Arm, Intel Macs) these discs play without their menus for now.
- **Letters in Java menus look the same on Linux and macOS**: the font comes with the module.
- **The Java for a disc's menus is smaller and has less in it.** It has no parts for networks, other programs, sound or printing, it is the only Java used, and it isn't told who or where you are.
- **A disc's menu program can say only what the player knows.** Each message has a fixed form and size, and one that hasn't ends the menu; the disc then plays without it.
- **A disc keeps only its bookmarks and scores.** Everything else its menu stores goes when you close it, and each disc has a place of its own.
- **Fixed:** menus that ask about copy protection load again. The player answers that it has none.

- **Each title of a disc says what it is** to other parts of the program: its name, what kind it is, whether it is a bonus feature, and its sound and subtitle languages (`disc.playback.bluray` 1.3.0).
- **Fixed:** scenes of a disc whose movie is its first playlist have pictures.
- **Every bonus feature is on the page.** The list is no longer cut at 16, never holds decoys, menus, copies or a few seconds of video, and shows the disc's own names.

## 0.10.0

### What's new

- **Fixed:** the library check also looks at Blu-rays the server or the module's own scan found.
- **DVD and Blu-ray players can be on together.** The shared feature other modules use is now `disc.playback.bluray`.
- **Fixed:** a Blu-ray the server named as a film or a show now plays in this player, and the sections on its page load again.
- **Rewritten in Rust, on module API 7.** The module is one program the server starts when a Blu-ray is wanted and stops when it is idle (`run: on-demand`). It is built for WittyMediaServer 0.10.0-alpha and later; servers 0.9.x keep the 0.6.x line. The engine, the disc session, the command-line tool and the Java host are all Rust, in two crates, `witty-bluray` and `wittybluray`. No Go is left. The Java for Java (BD-J) menus under `bdj/` stays Java.
- **No helper program.** The module links the engine and WittyDisc's disc session routes in its own process. The old command list is gone: its actions are the routes in `api.json` and the buttons in `screens.json`.
- **New: Check this disc.** An administrator can check a disc from its page, and the host's library check looks at up to 20 Blu-rays. It reports encryption, damage, structure, the ranking, clips and Java menus, and presses every menu button to list the dead ends. Asked to, it reads every sector to find what can't be read, empty stretches and broken stream packets. One check runs at a time and a few wait.
- **New: diagnose a Blu-ray that isn't in a library.** An administrator picks a folder or a disc image, and WittyBluray says what is on it, what is damaged, and whether it is copy-protected.
- **New settings:** low power (cheaper picture handling for a small computer), country, and a language each for audio, subtitles and menus (each person's own). Region is A, B or C.
- **Menus go on without a gap.** The menu that follows a disc's intro is prepared while the intro still plays.
- **"Disc settings" is in an administrator's menu only.** Others could open it and change nothing.
- **What is on the disc.** When an administrator says in "Disc settings" that a disc is a movie or a TV series, it is said on its item too, and a library can be grouped by it.
- **A change of someone's limits counts at once.** A disc they may no longer see is closed, and its stream ended. The module asks for `users.read` for it.
- **Fewer requests.** A disc read from one place on is read ahead by up to half a megabyte, one such piece for all its files, and a jump drops it.
- **A tighter sandbox for disc programs.** What a disc's Java may use is narrower, and the process it runs in is closed off by the system too, on Linux, macOS and Windows: it sees the disc's program files, its own storage and Java, has no network, and starts nothing.
- **Commentaries mixed in, and picture in picture.** A film's second sound and second picture play when the disc's program or the viewer turns them on, in the combinations, the place and at the time the disc says, and obey its locks. The choice is kept where the disc's programs read it. Picture in picture's own subtitles can be chosen while it is shown. A server that can't do it says so and plays the film.
- **A viewer can choose what happens to an HDR picture:** keep it, or make it one for an ordinary screen. Left alone, the server goes by the screen. Chapter pictures of HDR films are made for an ordinary screen.
- **A pop-up menu's sound, angle and subtitle buttons** take effect at once.
- **The log topics work.** Turned on, they say every step of the navigator, each menu read and button pressed, and what a disc's Java asks for, with no path, title or name in them.
- **HDR and picture height** are told to the player for each playlist, and a slideshow's music plays beside its pictures. A text subtitle's outline colour is kept.
- **The command line** is the same program as the module. A bare start is the module; `info`, `rank`, `playlist`, `menu`, `walk`, `render`, `bdj` and `version` run as before, with the same output. `render` now says so and exits 1 when a menu page has nothing to draw.
- **Memory:** opening and ranking a 2,000-playlist disc holds 36.7 MiB at most, and a test counts it. The module's limit is 96 MB.
- **A second opinion from libbluray, with nothing to install.** libbluray 1.5.0 comes with the module, in a program of its own that only ever sees the disc's navigation files. Turn on "Ask libbluray for a second opinion", and an administrator's "Compare with libbluray" asks it. Encrypted discs are never compared, and the program can't load a decryption library.
- **Java menus are on by themselves only where the computer can hold them.** Left alone, the setting is on where the system keeps a disc's programs in a box that has been tested, and off elsewhere: the disc then plays its film and says why. Turning them on or off yourself always counts.
- **Java menus in a process of their own.** A disc's Java runs in the module's second process, `bdj`, which the server starts when a disc's menu needs Java and stops two minutes after the last one. If a disc's code or Java goes wrong, only that process ends: the disc's page and the player go on, and the disc plays its main feature. Only `bdj` may start Java.

### What changed for users

- **Java comes with the module.** Discs with Java (BD-J) menus need nothing installed: each package has a small Java runtime of its own. It is the only Java the module starts: the setting that named another is gone, and one still saved is ignored.
- Java menus are still off until an administrator turns them on. On Linux they still run in namespaces of their own where the system allows them: no network, no shared IPC, only the server's own user.
- A disc's saved Java scores start again: the Java storage key changed, and there is no migration in alpha.
- JSON answers write `[]` where they wrote `null` for an empty list.
- The command line asks libbluray when told where the helper program is: `wittybluray rank <disc> --libbluray <helper>`. `WITTYBLURAY_LIBBLURAY` is gone, and nothing searches for a library.
- The session's timeline gives each playlist's segments. The old server's preroll, joins and holes for FFmpeg inputs have no place in the new contract and are gone.
- A warning that named two products now says "some retail discs".

### Gaps

- A 3D disc plays its 2D view. Picture in picture stays in the place it has when it starts, without its own subtitles.

The full list, with the reasons, is in [docs/RUST-PORT.md](docs/RUST-PORT.md).

## wittyblurayplayer 0.5.0

- The player module declares module API 6 and says it is stable, so WittyMediaPlayer on WittyModule 0.6.0 uses it. Built on wittybluray 0.6.0, WittyModule 0.6.0 and WittyDisc 0.4.0. Its `minServer` and `maxServer` are still the versions of WittyMediaPlayer it fits (0.1.0 to 0.1.x). Encrypted discs are refused as before.

## 0.6.0

### What's new

- **Made for WittyMediaServer 0.9.** Module API 6, built with WittyModule 0.6.0, for servers 0.9.0-alpha to 0.9.x. Servers 0.8.x keep the 0.5.x line.

## 0.5.3

- **Updated dependencies:** github.com/wittywilla/wittydisc from 0.2.1 to 0.3.3; github.com/wittywilla/wittymodule from 0.5.4 to 0.5.5; actions/setup-go from 7.0.0 to 7.1.0; github.com/ebitengine/purego from 0.11.2 to 0.11.3.

## 0.5.2

- **Safer disc menus on Linux:** the Java runtime for disc menus runs in namespaces of its own where the system allows them: without network, without other programs' shared memory, and ending with the server.

## Developer notes for 0.5.2

- The unused `(*Candidate).add` is gone (staticcheck U1000); every signal goes through `note`.

## wittyblurayplayer 0.4.0

- The player module declares module API 5, so WittyMediaPlayer on WittyModule 0.5.x uses it. Built on wittybluray 0.5.1, whose engine has no network code, and WittyDisc 0.3.2.

## 0.5.1

- The engine (package `wittybluray`) no longer links the module's service: its commands are described by the new package `commands`, which has no networking, so WittyMediaPlayer's helper contains no network code. A test keeps it so.
- Tests: TestDual closes the database it leaves open, so the tests pass on Windows (#6).

## 0.5.0

- Built on WittyModule 0.5.4 and module API 5.
- WittyLog: the module declares its own log options (`nav`, `menus`, `bdj`) in `module.json`; the server no longer lists them for it.
- **WittyBluray 0.5.0: module API 5.** A Blu-ray's page is WittyBluray's own: its routes at `/api/modules/wittybluray/discs/{id}` (the page), `/analysis` (why a playlist is the film, an administrator's "Rank again", and comparing with a libbluray on the server), `/choice` (an administrator's choice of film, and forgetting it), `/labels` (the names of its playlists and chapters) and `/libbluray` (whether one can be asked, for Settings), and the sources of its sections in every app, answered by its service. The commands those rows run are its own (`wittybluray.choose`, `wittybluray.clearChoice`, `wittybluray.rank`, `wittybluray.compare`). The names are kept in its own database (`labels.db`), starting empty; removing WittyBluray asks whether to keep them. The disc's ranking from this module's helper and an administrator's choice of film are the server's, asked for through its host API. The same program is the helper for one disc and the service: the service reads no disc. The player, with the disc's own menus, is WittyDisc's.
- **WittyBluray 0.4.0:** a Blu-ray's page in every app comes from this module's `sdui.json`: Feature Presentation, Scenes, Episodes, Other versions, Bonus material, Disc menus, Why this playlist, Diagnosis and the refusal of an encrypted disc, as sections between the title's header and its cast. The player stays the app's own.
- **WittyBluray 0.4.0:** built for module API 4: it carries `sdui.json` (its theme scope, for the theme editor), kept equal to `UI()` by a test. Its pages stay the server's own disc pages.
- **WittyBluray 0.4.0:** a part of a file an image doesn't record (WittyDisc 0.2.1 gives it no place on the image) is refused with a message rather than streamed from the wrong bytes. The quirks addendum is now part of the server's Blu-ray quirks reference, and is gone from here.
- **WittyBluray 0.4.0:** The playlist ranking engine, the static reading of a disc's programs, chapters, the cross-checks, BACKUP repair and the optional libbluray second opinion listed above, for WittyMediaServer up to 0.8.x. It needs WittyDisc 0.2.1, which reads small files UDF keeps inside their file entry, so the workaround for that is gone. purego (Apache-2.0) is credited in NOTICE. The synthetic discs can be written out for other projects' tests (`WITTYBLURAY_SYNTH_OUT`). Checked against images of pressed discs, which showed one mistake, now fixed: the playlist behind a menu, which loops one short clip under the menu's graphics, was called a decoy and the disc copy-protected or damaged. It is now classed `menu` (`ClassMenu`, `FlagMenu`).
- `wittyblurayplayer` 0.3.0: the player module answers two new calls, `guide` and `choose`: the ranked main playlist with why and how sure, its editions, a TV disc's episodes or the parts of its play-all playlist, the other playlists, warnings and inconsistencies. A playlist the viewer asks for plays as a title with the engine's chapters even when no index title names it, and a disc whose program plays nothing starts with the film. The libbluray second opinion is never asked for.

- The main feature is chosen by a playlist ranking engine (`Analyze`, `RankPlaylists`, `Explain`, `Episodes`, `DefaultWeights`), shaped like WittyDVD's title ranking. It reads only unencrypted navigation and metadata. See `docs/PLAYLIST-HEURISTICS.md`.
  - Among playlists of the same clips in different orders (playlist obfuscation), the film's order is found from how each clip joins the next: the clock carrying on, the clip's packet map, where the clips lie on an image, and last the clip numbers. Orders that follow on equally well are called ambiguous rather than guessed.
  - Decoys that repeat clips, shuffle a subset, pad with fake half-second clips, name missing or empty clips or run past a clip's end are told apart; they are grouped into clusters.
  - Each cut of a film with several (seamless branching) is listed in `Editions`; a TV disc's episodes come in viewing order, with where each starts in the play-all playlist (`PlayAllParts`).
  - Every answer has its reasons (`Candidate.Evidence`, `Ranking.Why`) and a confidence (`Confidence`, `ConfidenceLabel`).
  - A ranking no longer compares every playlist with every other: 2,000 playlists open and rank in about 50 ms on a desktop processor.
- `MovieObject.bdmv` is read statically by abstract interpretation (`ObjectTargets`, `StaticReach`, `FirstPlayReach`, `TitleReach`): registers are followed as sets of constants through arithmetic, comparisons, jumps and calls, with a budget of work, so a playlist chosen by a register is found. `Reach.Certain`, `Reach.Incomplete` and `NavTarget.Alternatives`, `Conditional`, `Dead` are new.
- BD-J discs: the JAR files' class constants are read for the playlists they name (`BDJStaticHints`, `ClassConstants`). Nothing is run.
- `Playlist.Chapters()` maps a playlist's entry marks onto its playing time across play items.
- `Disc.Consistency()` checks playlists, clip information and stream file sizes against each other; a copy cut short is flagged with how much of each clip can play.
- Parsers: every length is checked (including on 32-bit builds, where an offset could wrap); no room is made from a count a file gives; a damaged stream table, mark table, sub-path, extension block, program table or entry-point map is left out and named in `Playlist.Warnings` or `Clip.Warnings` instead of losing the file. The entry-point map's fine times were read one bit short. Playlists' extension data (3D stream table, extra sub-paths) is read. Play items with the same stream table share one parsed copy, and a disc has a budget of what it may hold in memory.
- BACKUP: a structure that parses but contradicts the disc (a playlist naming clips that are not there, an index naming movie objects that are not there) is taken from its `BACKUP` copy when that one does not. `Disc.FromBackup` and `Disc.Notes` say what was read from where.
- A copy with no `index.bdmv` and no `MovieObject.bdmv` (`Disc.MovieOnly`) is no longer reported as damaged. `OpenSource` opens a disc from any `Source`. Small files that UDF keeps inside their file entry are read. `Disc.Meta()` reads the disc library XML.
- libbluray: the optional cgo binding behind a build tag is replaced by a loader for a libbluray the user has installed, at run time and without cgo (macOS and Windows; Linux with `-tags libbluray`). It is only ever a second opinion (`Ranking.SecondOpinion`), never required, never given a disc that is encrypted or has an AACS or BD+ folder, and cannot read streams. `WITTYBLURAY_LIBBLURAY=off` turns it off.
- The helper answers `ranking`, `chapters`, `consistency` and `capabilities`; `wittybluray rank <disc>` prints the ranking with its reasons; the diagnoser shows the confidence, the editions and the cross-checks.
- Tests: a synthetic BDMV generator and UDF 2.50 image writer, every obfuscation pattern ranked blind, properties (adding decoys or renumbering never changes the feature), a fuzzer for each parser.
- No decryption, as before: encrypted discs are still refused.

- The copy for WittyMediaPlayer (`wittyblurayplayer`) goes to 0.2.0, on module API 3.
- The helper says which Java a server would use without running it (`javafind`), and a Java that was tried and failed is an answer rather than an error (`cantRun`), so a server can keep what it printed off the page. Which Java is only ever what the server's config file names.
- The helper is now the only way a server reaches WittyBluray, with no copy compiled in. A disc's Java programs run in the helper too, and it asks for permission to start programs and to write to a folder of its own.
- WittyBluray is now a project of its own, developed and released from this repository.
