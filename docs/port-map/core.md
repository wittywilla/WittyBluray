# Port map: core

Go files ported to `crates/witty-bluray/src/`: bytes (already there), index, bdjo, meta, ts, mpls,
clpi, open, chapters, consistency. Test builders: `synth.rs` (feature `synth`).

## Public API (what other ports build on)

- `open::{open(path), open_fs(Box<dyn DiscFs>), open_source(Box<dyn Source>)} -> Result<Disc>`.
  `open` takes an image, a folder holding BDMV, or BDMV/BDAV itself. Everything is read through
  `witty_disc_fs`. An encrypted disc still opens: `Disc::encrypted` is set (as in Go) and the
  caller refuses it (`Error::Encrypted`).
- `Source` trait: `read_file(name,max)`, `extents(name)`, `list(dir)`, `files()`, `open(name) ->
  Arc<dyn Image>` (new: a positioned reader of a file's logical bytes), `label()`, `describe()`,
  `close()`. `FsSource::{from_image_fs, from_folder_fs, from_fs}` implement it over `DiscFs`.
- `Disc` (`Default`, `Send + Sync`): pub fields `source: Option<Box<dyn Source>>`, `label`,
  `index: Index`, `movie_objects`, `playlists: BTreeMap<i32, Arc<Playlist>>`, `clips:
  BTreeMap<String, Arc<Clip>>`, `encrypted`, `aacs_folder`, `bd_plus`, `damaged`, `recording`,
  `stereo3d`, `bdj`, `from_backup`, `notes`, `movie_only`. Once-per-disc placeholders for ports
  that are not here yet: `bdj_hints`, `sounds` (`OnceLock<Option<Arc<dyn Any + Send + Sync>>>`,
  swap in the real types) and `main: OnceLock<Option<i32>>` (the main playlist's number).
  `pub(crate)`: `layout` (root, index/mobj names, extensions), `stn`.
- `Disc` methods: `playlist(n)`, `clip(name)`, `close()`, `clip_extents(name)`, `clip_image(name)`
  (stream file as an `Arc<dyn Image>`), `sorted_playlists()`, `playlist_duration(&pl)`,
  `clip_file_sizes() -> &HashMap<String,i64>` (-1 = no file), `clip_offsets() -> Option<&HashMap>`
  (Go `offsets`/`sameFile`), `bdj_object(name)`, `read_program_file(rel,max)`, `meta()`,
  `consistency() -> &[Inconsistency]`, `export_program(dst,max)`, `clip_lead(clip,video,from,only)`,
  `read_pid(clip,pid,from,to,&mut FnMut(&[u8],u64)->bool)`.
- Types: `Index/IndexObject/Title/ObjectKind`, `Playlist/PlayItem/Stream/SubPath/SubPlayItem/Mark/
  AngleClip/Extension` (+ `UO_*` consts), `Clip/ClipStream/Program/STCSequence/ATCSequence/EPMap/
  EPEntry`, `Chapter`, `BDJObject/BDJApp/BDJCacheItem`, `DiscMeta`, `Inconsistency`, `FileExtent`,
  `ClipReader`. Parsers: `parse_index`, `parse_playlist`, `parse_clip`, `parse_bdj_object`,
  `parse_disc_meta`, `parse_movie_objects`.
- Conventions chosen: Go `int` is `i32` (indices into vectors are `usize`: `Mark::item`,
  `Stream::sub_path`, `IndexObject::movie_object`, ...); Go `In` is `in_`, `Type` is `type_`;
  `Stream::kind` is `&'static str`; a play item's streams are `Streams = Arc<[Stream]>` so items with
  the same stream table share it (Go shared the slice); `Playlist::chapters()` returns
  `Option<Vec<Chapter>>`; `Clip::entry_at/entry_after/spn_at` return `Option<EPEntry>`,
  `stc_range` an `Option<(u32,u32)>`.
- Small helpers other ports need are `pub(crate)` in `consistency.rs`: `fmt_dur`, `size_text`,
  `clip_start` (these are Go's `fmtDur`, `sizeText`, `clipStart`, which live in heuristics.go; the
  heuristics port should reuse them, not copy them). `clpi::MAX_*`, `mpls::MAX_*`, `open::
  ALIGNED_UNIT`, `unit_encrypted` are `pub(crate)` too.

## Test map

| Go test | Rust test |
|---|---|
| robust_test.go TestChaptersAcrossPlayItems | crates/witty-bluray/src/tests/robust.rs::chapters_across_play_items |
| robust_test.go TestBackupFallbackAndRepair | tests/robust.rs::backup_fallback_and_repair (partial, see below) |
| robust_test.go TestMismatchedIndexAndMovieObjects | tests/robust.rs::mismatched_index_and_movie_objects (partial) |
| robust_test.go TestMovieOnlyFolders | tests/robust.rs::movie_only_folders (partial) |
| robust_test.go TestTruncatedAndCorruptStructures | tests/robust.rs::truncated_and_corrupt_structures |
| robust_test.go TestDamagedPartsAreLeftOut | tests/robust.rs::damaged_parts_are_left_out |
| robust_test.go TestStreamTablesAreShared | tests/robust.rs::stream_tables_are_shared |
| robust_test.go TestEntryPointMapTimes | tests/robust.rs::entry_point_map_times |
| robust_test.go TestHostileEntryPointMap | tests/robust.rs::hostile_entry_point_map |
| robust_test.go TestMovieObjectCountsAreNotTrusted | tests/robust.rs::movie_object_counts_are_not_trusted (no allocation counter: checks it fails fast) |
| robust_test.go TestDiscMeta | tests/robust.rs::disc_meta |
| udf_test.go TestUDFImage | tests/udf.rs::udf_image (partial) |
| udf_test.go TestUDFImageOfUltraHDSize | tests/udf.rs::udf_image_of_ultra_hd_size (partial; writes a sparse 90 GB file; `WITTYBLURAY_SKIP_BIG=1` skips it) |
| lead_test.go TestScanLead | tests/lead.rs::scan_lead_cases |
| lead_test.go TestScanLeadOfSomeStreams | tests/lead.rs::scan_lead_of_some_streams |
| lead_test.go TestEntryAfter | tests/lead.rs::entry_after |
| integration_test.go TestIntegrationFile | tests/integration.rs::integration_file (the engine's own part, see below) |
| nonetwork_test.go TestEngineHasNoNetworkCode | tests/nonetwork.rs::engine_has_no_network_code |
| quirks_test.go TestIndexWithBDJ | tests/quirks.rs::index_with_bdj |
| quirks_test.go TestBackupAndLayouts | tests/quirks.rs::backup_and_layouts (partial) |
| quirks_test.go TestEncryptionDetection | tests/quirks.rs::encryption_detection |
| quirks_test.go TestMultipleTimeBases | tests/quirks.rs::multiple_time_bases |
| quirks_test.go TestBDJObject | tests/quirks.rs::bdj_object |
| fuzz_test.go FuzzParsers | tests/fuzz.rs::fuzz_parsers (index, mobj, mpls, clpi, bdjo only) |
| fuzz_test.go FuzzIndex / FuzzMovieObjects / FuzzPlaylist / FuzzClip / FuzzEPMap / FuzzBDJO / FuzzDiscMeta | tests/fuzz.rs::fuzz_index / fuzz_movie_objects / fuzz_playlist / fuzz_clip / fuzz_ep_map / fuzz_bdjo / fuzz_disc_meta |
| fuzz_test.go FuzzDisc | tests/fuzz.rs::fuzz_disc (partial) |
| (new) the transport-stream scan | tests/fuzz.rs::fuzz_ts |

Builders ported (synth.rs): all of synth_test.go, fixture_test.go (`Fx*`, all eight scenario
discs), export_synth_test.go (`SynthDisc`, `EXPORTED`, `ENV_SYNTH_OUT`), export_test.go
(`synth_folder`, `synth_image`), the builders of quirks_test.go (`build_index`, `build_mobj`,
`build_mpls`, `build_clip`, `stream`, `hdmv`, `play`, `jump_title`, `move_`, `simple_disc`,
`write_disc`), udf_test.go's UDF writer (`write_udf_image`, `SynDisc::udf_files`), robust_test.go's
`small_disc`, property_test.go's `big_disc`, and the `SynDisc` builders of scenarios_test.go
(`film`, `permuted`, `decoys`, `feature`, `extras`, `Evidence`, `same_clips`). Added: `fuzz_run`,
`fuzz_seeds`, `fuzz_seed_disc`, `TempDir` (set `WITTYBLURAY_TMP` to keep test folders on STUFF),
`MemSource::with_file`. `syn_jar` writes a ZIP of stored (uncompressed) entries; Go's `archive/zip`
deflated them, so a reader of JARs must handle stored entries (and should handle deflate too).
The random numbers are an xorshift generator, not Go's: scenarios have the same structure, not
the same clip names.

## Left for later

- The `Analyze` / ranking assertions inside TestBackupFallbackAndRepair (main 800, first play,
  MissingClip flag), TestMismatchedIndexAndMovieObjects (first play), TestMovieOnlyFolders (main
  playlist, `Nav::Start`), TestUDFImage (main, first play), TestUDFImageOfUltraHDSize (40 decoys, UHD,
  HDR10, continuity), TestBackupAndLayouts (BDAV `MainPlaylist`), FuzzPlaylist (ranking beside a copy)
  and FuzzDisc (rank + `Nav`): they need heuristics.go and nav.go. Each is marked `LEFT` in its test.
- TestAudioOnlyDisc (needs `MainPlaylist`).
- bluray_test.go TestDecode, TestRun (vm.go), TestRealDisc (`WMS_TEST_BD`, needs `MainPlaylist` and
  `Nav`).
- robust_test.go TestAbstractReadingOfPrograms (mobj_static.go), TestClassConstantsAndBDJHints
  (bdjstatic.go); fuzz_test.go FuzzClassConstants, FuzzNav, TestNavProgramsCantRecurse (bdjstatic,
  nav); fuzz arms for the other agents' parsers (menus, palettes, sounds, RLE).
- `TestExportSyntheticDiscs` (needs `scenarios()` and `Analyze`); the `SynthDisc` type, the
  `EXPORTED` table and `synth_folder`/`synth_image` are there.
- `Disc::main_playlist`, `Analyze` (heuristics), `Disc` fields `bdj_hints` and `sounds` hold
  placeholders until their ports land.
- TestIntegrationFile: WittyModule's `ParseIntegration`/`Validate` and `UI().Commands` are not
  in this crate; the test checks that module.json and integration.json parse, name the same
  module, and that every sdui op routes to a declared route.
- The synthetic in-memory disc (`MemSource`) is a `Source` of its own, not a `DiscFs`: its stream
  files must report where they lie in a made-up image, which a `DiscFs` cannot say. Folders and
  images of synthetic discs are real and go through `witty_disc_fs`.
- No `unsafe`, no new dependency beyond `witty-disc-fs` (the lead's request). The XML of the disc
  library is read by a small tokenizer in meta.rs, since no XML crate is allowed.
- Not ported (not on the list): JSON for playlists/clips (Go has no tags on them); `Disc` JSON.
