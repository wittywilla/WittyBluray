# Port map: the navigator

Go `nav.go` becomes `crates/witty-bluray/src/nav.rs`. The Disc wrappers of vm.md went into
`ig.rs` (`load_menu`), `pg.rs` (`subtitles`, `subtitles_in`) and `textst.rs` (`text_subtitles`); `Disc::sounds`
was already in `open.rs`.

## Test map

| Go test | Rust test |
| --- | --- |
| quirks_test.go TestButtonJumpsAndCalls | crates/witty-bluray/src/tests/quirks/nav.rs::button_jumps_and_calls |
| TestResumeKeepsChoices | tests/quirks/nav.rs::resume_keeps_choices |
| TestLoopDetection | tests/quirks/nav.rs::loop_detection |
| TestPlaylistModes | tests/quirks/nav.rs::playlist_modes |
| TestStreamSelectionAndChapters | tests/quirks/nav.rs::stream_selection_and_chapters |
| TestMenuTimeouts | already whole in tests/quirks/vm.rs::menu_timeouts |
| fuzz_test.go TestNavProgramsCantRecurse | tests/fuzz/nav.rs::nav_programs_cant_recurse |
| FuzzNav | tests/fuzz/nav.rs::fuzz_nav (input's last byte is Go's `script`; runs in a thread with the Go 20 s limit) |
| (new) Disc wrappers refuse unknown clips | tests/quirks/nav.rs::disc_wrappers_refuse_unknown_clips |
| LEFT(nav) robust_test.go TestMovieOnlyFolders | tests/robust.rs::movie_only_folders (`start` of the copy) |
| LEFT(nav) bluray_test.go TestRealDisc | tests/bluray.rs::real_disc (navigator run, only with `WMS_TEST_BD`) |
| LEFT(nav) fuzz_test.go FuzzDisc | tests/fuzz/disc.rs::fuzz_disc (`start` on the damaged disc) |

Every quirks test of Go's quirks_test.go is now ported (see core.md, vm.md, rank.md for the rest).

## Public API

- `Nav::new(Arc<Disc>, NavOptions)`: an Ultra HD disc (index version >= "0300") gets an Ultra HD player.
- `Nav::registers()` / `registers_mut()`: the player's `Registers`.
- `Clone`: copies the navigator (the disc is shared).
- `start()`, `playlist_ended()`, `skip_item(delta) -> Option<Step>`, `press_button(&[Command])`,
  `play_title(i64)`, `play_playlist(&Arc<Playlist>, item, time)`, `menu_call()`, `resume()`,
  `nav_timer_fired()`: each returns a `Step`.
- `loops_at_end(Option<&Step>) -> bool`, `menu_allowed()`, `forbids(uo)`, `timer() -> Option<NavTimer>`.
- `set_menu_state(page, button)`, `set_time(item, t)`, `set_chapter`, `set_audio`, `set_subtitle(s, shown)`, `set_angle`.
- `Step` (`kind: StepKind`, `reason`, `playlist: Option<Arc<Playlist>>`, `item`, `time`, `item_only`, `still_sec`,
  `menu`, `ig_pid`, `ig_clip`, `title`, `object`, `effects`, `bdj`), `StepKind::{Play, Stop, Unsupported, Stay}`
  (`as_str()` gives Go's strings), `NavOptions { registers }`. All re-exported at the crate root.
- `Disc::load_menu(clip, pid, limit)`, `subtitles(clip, pid, from, to)`, `subtitles_in(clip, pid, stc, from, to)`,
  `text_subtitles(clip, pid, char_code)`.
- Bounds as in Go: programs nest at most 16 deep (`MAX_PROGRAM_DEPTH`), 64 hops per `run`, 1,000,000 commands per run.

## Differences from Go

- The navigator holds `Arc<Disc>` (Go held `*Disc`), and `Step::playlist` is an `Arc<Playlist>`; "same playlist" is
  `Arc::ptr_eq`, as Go compared pointers.
- A step's `item` is `usize`; `object` and `title` are `i64` (`object` is -1 for "none"); other Go `int`s follow vm.rs (`i64`).
- `loops_at_end` takes `Option<&Step>` (Go's `nil` step). `start()` and the others always return a `Step` (never nil).
- `Registers()` returns a reference; set fields through `registers_mut()` (e.g. `rand`, `gpr`).
- `Step` and `NavOptions` have no JSON tags in Go, so they have no serde impls here either (`Effects`, `RegisterOptions` and
  `Playlist` do not implement serde in this port).

## Left for later

- Nothing from nav.go. The old `LEFT(nav)` marks are all filled in.
