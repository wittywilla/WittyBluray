# Port map: the command line (crates/wittybluray/src/cli.rs)

Go sources: `cli/{info,rank,menu,walk,bdj}.go` and `cmd/wittybluray/main.go`. Rust: `crates/wittybluray/src/cli.rs`, tests in
`crates/wittybluray/src/cli/tests.rs`, and the dispatch at the top of `main` in `main.rs`.

## Where it lives

The same `wittybluray` binary as the module, as WittyDVD does it: when the first argument is one of `info`, `rank`,
`playlist`, `menu`, `walk`, `render`, `bdj`, `version`, `--version`, `-v`, the program runs that command and exits;
otherwise it is the module a host started. Every command is `run_with(cmd, args, out, err) -> exit code`, so tests need no
subprocess. The engine's `libbluray` feature is passed through as the crate feature `libbluray` (`cargo build -p wittybluray
--features libbluray`) for local builds only: `rank` then asks an installed libbluray for a second opinion. Without it the
ranking is the engine's alone and the output says so (`second opinion: none: libbluray: not available: ...`).

## Go file to Rust

| Go | Rust (`cli.rs`) |
|---|---|
| `cmd/wittybluray/main.go` (command switch, usage, `version`) | `run_with`, `usage`, `is_command`, and `main` in `main.rs` |
| `cli/info.go` `Bluray` (arguments, usage lines, exit codes) | `Cli::bluray`, `Cli::disc_command` |
| `cli/info.go` `info`, `printPlaylist`, `objName`, `hms`, `countChapters` | `Cli::info`, `Cli::print_playlist`, `obj_name`, `hms`, `count_chapters` |
| `cli/rank.go` `rank`, `clock` | `Cli::rank` (`clock` is `hms`, the same function) |
| `cli/menu.go` `menu`, `nb` | `Cli::menu`, `nb` |
| `cli/walk.go` `describe`, `menuOf`, `walk`, `render` | `describe`, `Cli::menu_of`, `Cli::walk`, `Cli::render` |
| `cli/bdj.go` `bdjInfo`, `jdkNames`, `bdjKeyCodes` | `Cli::bdj_info`, `Cli::bdj_run`, `Cli::jdk_names`, `key_code` |

## Go tests

`cli/` and `cmd/` had no Go tests. The Rust command has its own, on synthetic discs
(`crates/wittybluray/src/cli/tests.rs`):

| Rust test | What it holds |
|---|---|
| `version_and_usage` | `version`, `--version`, `-v`, the usage on an unknown command (exit 2) and that it names every command |
| `arguments_are_checked` | the usage lines and exit codes for a missing disc, an unopenable one, and a missing playlist, folder or out-dir |
| `small_helpers_read_as_go_does` | `Sscanf("%d")`, `hms`, `%q` and the key names |
| `info_lists_the_disc` | `info` text, the cut-short playlist listing, `playlist <n>` in full, `no such playlist` |
| `rank_in_words_and_as_json` | `rank` text and `rank json` (two-space indent, `ranking`, `libbluray`, `libblurayNote`) |
| `a_menu_is_described_walked_and_drawn` | `menu`, `walk` with and without presses, a missing button (exit 1) and `render` (PNG files), on a disc whose menu stream is built byte by byte |
| `render_says_when_a_disc_has_no_menu` | `render` on a disc without a menu |
| `bdj_titles_are_read_without_running_anything` | `bdj` on a disc without and with BD-J titles (no seconds, so Java is never started) |
| `the_synthetic_menu_stream_is_a_stream` | the menu stream builder itself |

## Differences from Go

- Output text is the same line for line. `rank json` writes a disc with no inconsistencies as `null`, as Go did.
  Go's JSON encoder escapes `<`, `>` and `&` as `<` and so on; `serde_json` does not.
- Error messages that come from the engine (`witty_bluray::Error`) are the Rust engine's words, not Go's.
- A bare `wittybluray` (no arguments) used to print the usage and exit 2; it is now the module. An argument that is not a
  command is also left to the module, as in WittyDVD, so a host that starts it with arguments keeps working.
- `render` says so and exits 1 when a page has nothing to draw (a menu of size 0); Go ignored the PNG encoder's error.
- `bdj <disc> <seconds>` runs Java through the engine's `bdj::Host`; what Java and the applications print goes to the
  process's standard output directly, not through the command's writer. That path is not covered by a test, since it needs
  a Java and runs a disc's code.

## Gaps

- None for the command's features. A `bdj <disc> <seconds>` run with a real Java was not run during this port (it needs a
  Java and runs a disc's code); only its reading half (no seconds) is tested.
