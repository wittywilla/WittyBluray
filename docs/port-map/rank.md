# Port map: ranking, static program reading, BD-J class constants

Go files ported to `crates/witty-bluray/src/`: `heuristics.go` -> `heuristics.rs`, `episodes.go` ->
`episodes.rs`, `mobj_static.go` -> `mobj_static.rs`, `bdjstatic.go` -> `bdjstatic.rs`.

## Public API

- `Disc::analyze(&RankOptions) -> Ranking`: the whole ranking (Go `Analyze`).
- `Disc::rank_playlists() -> Vec<Candidate>`, `Disc::episodes() -> Vec<Episode>`,
  `Disc::explain() -> String`, `Ranking::explain()`, `Ranking::candidate(n)`.
- `Disc::main_playlist() -> Option<&Arc<Playlist>>`: the pick of `analyze` with default options,
  worked out once per disc and kept in `Disc::main`.
- `Ranking`, `Candidate`, `Evidence`, `Episode`, `Part`, `Edition`, `Cluster`, `ProgramReading`,
  `SecondOpinion`, `SecondOpinionTitle`, `SecondOpinionReport`, `Disagreement`: serde with the Go
  tag names and the same omit-when-empty rules.
- `Flag` (a `u32` newtype, 27 constants `Flag::MAIN`..`Flag::MENU`, `has`, `any`, `names`, `|`,
  serialised as a list of names) and the `CLASS_*` strings.
- `Weights`, `DEFAULT_WEIGHTS`, `RankOptions { clip_sizes, weights, clip_offsets, second_opinion,
  no_bdj }` (`Default`).
- `Disc::static_reach(&IndexObject, follow_titles)`, `first_play_reach()`, `title_reach(n)`,
  `object_targets(&MovieObject, index) -> Vec<NavTarget>`, `Reach`, `NavTarget`.
  `pub(crate)`: `static_reach_within`, `ReachStart`, `MAX_REACH_OBJECTS`, `MAX_ABS_VALUES`,
  `MAX_ABS_WORK`, `MAX_ABS_TARGETS`.
- `Disc::bdj_static_hints() -> Option<&BDJHints>` (once per disc, `Disc::bdj_hints`),
  `BDJHints::hint(n)`, `BDJHint`, `class_constants(&[u8]) -> (Vec<String>, Vec<i32>)`.
- `Disc::sounds() -> Option<&Sounds>` fills the `sounds` placeholder (reads
  `AUXDATA/sound.bdmv`). The other wrappers listed in vm.md (`load_menu`, `subtitles`,
  `text_subtitles`) are not added yet.

## Differences from Go

- Zip: Go used `archive/zip`. Here `bdjstatic.rs` reads the ZIP directory itself (end-of-central-
  directory scan, central directory, local header, every length checked against the file) and
  inflates deflated entries with `miniz_oxide` (`default-features = false`, `with-alloc`), through
  `decompress_to_vec_with_limit`, keeping the partial output when the stream breaks. Stored and
  deflated entries are read. ZIP64 is read too (Go's `archive/zip` does): when the plain end
  record is saturated, the ZIP64 locator (20 bytes before it) and record give the counts, directory
  size and offset (the record is also found right before the locator when data lies in front of
  the archive), and an entry's ZIP64 extra field gives its sizes and header offset, all bounded
  like the rest. Tests: tests/zip64.rs (`zip64_archive_is_read`, `zip64_archive_with_data_in_front`,
  `zip64_damage_is_skipped_not_followed`), built with `synth::zip64_store`/`syn_jar64`. The limits are Go's: 32 jars, 16 MiB a jar, 48 MiB in all,
  4 MiB a class, 96 MiB inflated, 20000 classes, 256 object files.
- The abstract interpreter keeps Go's SWAP behaviour: `abs_arith` for that option yields `dst`,
  then `set(src, a)`, so both registers end up holding `a`. Kept on purpose (faithful port).
- Go `nil` and empty slices: the JSON of an empty disc's `candidates` and of an empty `Reach`'s
  `playlists` is `[]` here, `null` in Go. Fields with omit-when-empty tags are the same.
- A Rust `Disc` always has an `Index` (Go checks for a nil one); the only difference is the
  `Program.Kind` of a hand-built disc with no index.
- Clip names are interned into sorted ids while ranking, so keys sort like Go's name-then-time
  order; a small local Fx hasher replaces SipHash in the hot maps. Ranking and opening 2,000
  playlists takes about 48 ms in a release build (8,000: 222 ms), as in Go.
- `u32` wrap in `end + 45000` is kept with `wrapping_add`. Float formats (`%.0f`, `%+.1f`,
  `%.1f`) are `{:.0}`, `{:+.1}`, `{:.1}`; both round half to even.
- The obfuscation warning says "some retail discs" where Go named two studios (no names in code).
- The random numbers of the synthetic generator are not Go's, so a scenario has Go's structure
  and not its clip names. Where a seed made two permuted decoys identical (so one is a
  duplicate, not a decoy), the seed was changed: `udf_image_of_ultra_hd_size` uses 34, not 32.

## Go test -> Rust test

| Go | Rust |
|---|---|
| heuristics_test.go TestRankScenarios (8 cases) | tests/heuristics.rs `rank_scenarios_*` |
| TestRankingAPI, TestRankNoDisc | tests/heuristics.rs `ranking_api`, `rank_no_disc` |
| TestObjectTargets, TestStaticReach | tests/heuristics.rs `object_targets`, `static_reach` |
| FuzzRankPlaylists, FuzzMovieObject | tests/fuzz/rank.rs `fuzz_rank_playlists`, `fuzz_movie_object` |
| scenarios_test.go TestSyntheticScenarios (19) | tests/scenarios.rs `synthetic_scenarios_*`; `scenarios()` is `pub(crate)` |
| property_test.go TestAddingDecoys..., TestRenumbering..., TestLargeDiscIsBounded | tests/property.rs `adding_decoys_never_changes_the_feature`, `renumbering_playlists_never_changes_the_feature`, `large_disc_is_bounded` |
| retail_test.go (both) | tests/retail.rs `menu_loop_is_not_a_decoy`, `long_repeating_playlist_with_graphics_is_still_a_decoy` |
| bluray_test.go TestDecode, TestRun, TestRealDisc | tests/bluray.rs `decode`, `run`, `real_disc` (only with `WMS_TEST_BD`) |
| robust_test.go TestAbstractReadingOfPrograms, TestClassConstantsAndBDJHints | tests/robust.rs `abstract_reading_of_programs`, `class_constants_and_bdj_hints` |
| fuzz_test.go FuzzClassConstants | tests/fuzz/rank.rs `fuzz_class_constants` |
| export_synth_test.go TestExportSyntheticDiscs | tests/export_synth.rs `export_synthetic_discs` (needs `WITTYBLURAY_SYNTH_OUT`) |
| quirks_test.go TestMainPlaylistDecoys, TestAudioOnlyDisc | tests/quirks/disc.rs `main_playlist_decoys`, `audio_only_disc` |
| core LEFT: robust `backup_fallback_and_repair`, `mismatched_index_and_movie_objects`, `movie_only_folders` | filled in tests/robust.rs |
| core LEFT: udf `udf_image`, `udf_image_of_ultra_hd_size` | filled in tests/udf.rs |
| core LEFT: quirks `backup_and_layouts` (BDAV main), fuzz `fuzz_playlist`, `fuzz_disc`, `fuzz_movie_objects` (reach) | filled in tests/quirks/disc.rs, tests/fuzz/disc.rs |

| crosscheck_test.go TestCrossCheckWithInstalledLibbluray | tests/crosscheck.rs `cross_check_with_installed_libbluray` (feature `libbluray`; prints a skip message when the library is absent) |
| crosscheck_test.go TestHelperRankingCalls | tests/crosscheck.rs `helper_ranking_calls` (the helper is gone: the same ranking calls in process) |
| (new) ZIP64 JAR reading | tests/zip64.rs `zip64_archive_is_read`, `zip64_archive_with_data_in_front`, `zip64_damage_is_skipped_not_followed` |

The benchmarks (`BenchmarkOpenAndRank2000Playlists`, `BenchmarkRank2000Playlists`,
`BenchmarkOpenImage2000Playlists`) are replaced by `crates/witty-bluray/tests/memory_budget.rs`
(`stress_disc_memory_is_bounded`, run with `--features synth`): an integration test binary whose
allocator is wrapped by `cap`, asserting a peak and a total for opening and ranking the
2,000-playlist disc. The numbers and limits are in `docs/RUST-PORT.md`, "Budgets".
`large_disc_is_bounded` checks the growth of the time (4x the playlists must cost under 10x) and a
bound on the 2,000-playlist time.

## Left for later

- `LEFT(nav)`: all filled in (see nav.md).
- (done, see libbluray.md) `TestCrossCheckWithInstalledLibbluray` and `TestHelperRankingCalls`.
- `large_disc_is_bounded` does not measure kept heap (Go read `runtime.MemStats`); the memory budget test does.
- (done, see nav.md) the vm.md wrappers `Disc::load_menu`, `subtitles`, `text_subtitles`.
