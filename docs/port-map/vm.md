# Port map: VM, menus, subtitles, sounds, transfer

Go files `vm.go graphics.go transfer.go ig.go pg.go textst.go sound.go` become
`crates/witty-bluray/src/{vm,graphics,transfer,ig,pg,textst,sound}.rs`.

## Test map

| Go test | Rust test |
| --- | --- |
| quirks_test.go TestArithmeticEdges | crates/witty-bluray/src/tests/quirks.rs::arithmetic_edges |
| TestRegisterDefaults | tests/quirks.rs::register_defaults |
| TestSystemCommands | tests/quirks.rs::system_commands |
| TestSounds | tests/quirks.rs::sounds |
| TestTextSubtitles | tests/quirks.rs::text_subtitles |
| TestPGWindowsAndForced | tests/quirks.rs::pg_windows_and_forced |
| TestMenuTimeouts | tests/quirks.rs::menu_timeouts |
| transfer_test.go TestMenuTravels | tests/transfer.rs::menu_travels (JSON instead of gob) |
| TestBadMenusAreRefused | tests/transfer.rs::bad_menus_are_refused |
| TestSoundsTravel | tests/transfer.rs::sounds_travel |
| limits_test.go TestCraftedMenuSizeIsRefused | tests/limits.rs::crafted_menu_size_is_refused (feeds the ICS segment straight to `load_menu`, no disc) |
| TestCraftedPictureSizesAreRefused | tests/limits.rs::crafted_picture_sizes_are_refused |
| fuzz_test.go FuzzParsers (cases 1, 4, 5 minus BD-J, 6) | tests/fuzz.rs::fuzz_parsers |
| (new) VM under random programs | tests/fuzz.rs::fuzz_vm_run |
| (new) menu / subtitle / text stream decoders | tests/fuzz.rs::fuzz_graphics |
| (new) transfer decode of arbitrary bytes | tests/fuzz.rs::fuzz_transfer |

Test files use the shared Go-stem names (`quirks.rs`, `fuzz.rs`, `transfer.rs`, `limits.rs`): other
ports adding tests to the same Go file will collide in `tests/mod.rs` and the file itself; merge
by concatenation. Helpers copied privately from Go quirks_test.go: `be16`, `be32`, `cat` (in
`tests/quirks.rs`); nothing from synth_test.go / fixture_test.go was needed.

## Left for later

- `TestButtonJumpsAndCalls` (quirks_test.go): needs `Disc` and `Nav` (`simpleDisc`, `NewNav`).
- `TestNavProgramsCantRecurse`, `FuzzNav` (fuzz_test.go): need `Disc` and `Nav`. `fuzz_vm_run` covers
  the machine itself.
- `FuzzParsers` cases 0, 2, 3 (index, playlist, clip) and the BD-J part of case 5: belong to the
  disc port; add them to `fuzz_parsers` (the `_ =>` arm).
- Not ported on purpose: gob. `Menu`/`Sounds`/`Effect` implement serde `Serialize`/`Deserialize` in
  `transfer.rs` with the same decode-time checks; any serde format works (tests use JSON). The wire
  format is therefore not Go-gob compatible (no Go helper to talk to once Go is gone).

## Differences from Go worth knowing

- Go `int` fields are `i64` (so a forked sender's huge or negative values reach the checks).
- `Result` (vm) is `RunResult`; its `Err` is `Option<String>`. `Registers.Rand` is
  `Option<Arc<dyn Fn() -> f64 + Send + Sync>>`. `Group` has a fourth value `Reserved` (command
  group 3, which Go ignored).
- Go `image.NRGBA` / `color.RGBA` / `image.Rectangle` are `graphics::{Nrgba, Rgba, Rect}`.
- RND without a `rand` hook uses a small clock-seeded xorshift (no `rand` crate).
- `Sounds::wav` and `draw` return `None` / skip instead of panicking on a clip that lies outside
  its data.
- `parse_dialog` still reads the dialog's own palette (as Go did) but, as in Go, nothing uses it.

## Public API

- `vm`: `Registers` (`new(&RegisterOptions)`, `run`, `get`, `set`, Clone), `RegisterOptions`, PSR_*/PROFILE_*
  consts, `decode`/`Instr` (`name`, Display), `Group`, `RunOptions`, `RunResult`/`ResultKind`,
  `Effects`, `NavTimer`, `ButtonPage`.
- `graphics`: `Palette`, `Rgba`, `Object`, `Window`, `CompObject`, `Rect`, `Nrgba`.
- `ig`: `Menu` (`page`, `rect`, `draw`, `draw_frame`, `draw_effect`, `render`, `objects`, `palettes`),
  `Page` (`button`, `visible`), `Bog`, `Button`, `StateImages`, `Effect`, `EffectSequence`,
  `ButtonState`, `NO_BUTTON`, `load_menu(read)`.
- `pg`: `subtitles(read, from, to)`, `Subtitle`, `SubtitleWindow`.
- `textst`: `text_subtitles(read, char_code)`, `TextCue`, `TextStyle`.
- `sound`: `parse_sounds`, `Sounds` (`wav`), `SoundClip`, `NO_SOUND`.
- `transfer`: serde impls, `MAX_PICTURE_SIDE`, `MAX_COORDINATE`.

`read` is a closure `FnOnce(&mut dyn FnMut(&[u8] /*PES payload*/, u64 /*pts 90 kHz*/) -> bool) -> Result<()>`:
Go's `Disc.ReadPID(clip, pid, from, to, fn)` with everything but `fn` bound.

## Disc wrappers to add

| Go method | Do this |
| --- | --- |
| `(d *Disc) LoadMenu(clip string, pid uint16, limit uint32) (*Menu, error)` | `let c = d.clip(clip).ok_or(Error::other(format!("clip {clip}: no clip information")))?; ig::load_menu(\|f\| d.read_pid(clip, pid, 0, limit, f))` |
| `(d *Disc) Subtitles(clip, pid, from, to)` / `SubtitlesIn(clip, pid, stc, from, to)` | Keep the Go preamble in the wrapper: error if no clip; `lead = from.saturating_sub(45000*5)` when `from > 45000*5` else 0; `start = c.entry_at(c.video_pid(), stc, lead).map_or(0, \|e\| e.spn)`; if `c.stc_range(stc)` gives `(f, t)`: `start = start.max(f)`, `stop = t` (else 0); then `pg::subtitles(\|f\| d.read_pid(clip, pid, start, stop, f), from, to)`. `Subtitles` = `SubtitlesIn(.., -1, ..)` |
| `(d *Disc) TextSubtitles(clip, pid, charCode int) ([]TextCue, error)` | error if no clip; `textst::text_subtitles(\|f\| d.read_pid(clip, pid, 0, 0, f), char_code)` |
| `(d *Disc) Sounds() *Sounds` | once-cell: `d.source.read_file(root + "/AUXDATA/sound.bdmv", MAX_STRUCTURE_BYTES).ok().and_then(\|b\| sound::parse_sounds(&b).ok())` |

`MaxStructureBytes`, `Clip`, `EntryAt`, `VideoPID`, `STCRange` and `ReadPID` belong to the disc port.
