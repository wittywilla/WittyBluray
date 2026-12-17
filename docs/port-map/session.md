# Port map: the session

Go `wittyblurayplayer/` (session.go, guide.go, module.go) and the server's `bdsession/` and
`bluray/` become `crates/witty-bluray/src/session/`, one `witty_disc_session::Session` for Blu-ray
(WittyDisc contract at rev 05bfb5a: `Prefs.ignore_locks`, the `ok`/`select`/`root` keys).

## Public API

- `witty_bluray::session::opener() -> Opener`, `open(fs, drive, prefs) -> Result<Box<dyn Session>, BoxError>`,
  `open_session(..) -> Result<BluraySession, BoxError>` (the concrete type, for the guide).
- `BluraySession`: `Session` plus `guide() -> Guide`, `choose(id) -> Result<Presentation, RefusalError>`,
  `disc()`, `sub_path_media(playlist, stream) -> (Media, repeat)`, and the Java seam below.
- `scrambled(&dyn DiscFs) -> bool` (the server's own AACS look), `Guide`, `Choice`, `MAX_OTHERS`.
- Opening: `scrambled` first, then the engine; an encrypted disc gives `RefusalError{CODE_PROTECTED,
  MSG_BLURAY_PROTECTED}` and nothing is read further. `drive` + an engine open failure gives the unreadable refusal.
  Prefs: region/age/country/languages go to the registers; `angle` to `set_angle`; `ignore_locks` turns the locks off.
- `Start::Disc` (first play; a program that plays nothing plays the ranked main feature), `Menu` (top menu),
  `Title{ttn,chapter}`, `From{ttn,chapter,sec}` (title, begun `sec` in), `Item{ttn,item}` (Go `PlayItem`).
- Locks: the actions `chapter`, `key next/prev`, `audio`, `subtitle`, `angle` are refused while the title's
  `locks` name them (UO masks), unless `ignore_locks`: the answer is the current presentation, same serial, with a `reason`.
  `seek` and `pause` are the player's own and only reported in `TitleView.locks`.
- Added to the engine core: `Source::place` (default from `extents`), `Disc::clip_place` (the media's byte ranges come from
  `DiscFs::place`, zero extent -> offset -1), and `FsSource::extents` now reads an image given as a `DiscFs` through `place`
  (so ranking has the clip-order evidence for images opened by the module).
- Java seam (`session/bdj.rs`, for the Java port): `JavaHost` (`send(line)`, `kick()`), `BluraySession::attach_java(host, Arc<dyn Bdj>)`,
  `java_on_screen(bool)`, `java_event(&JavaEvent) -> bool` (handles `video` and `pointer`; false for the rest), and `Session::bdj()`
  returns what was attached. `do_action` sends `key`/`pointer`/`tick`/`ended` lines to the host while the applications are on screen;
  a tap reaches only applications that said they take a pointer, inside 1920x1080. With no Java, `present_bdj` plays the object's first
  playlist or the main feature and `Info.notes` says the menus are Java (or that Java is off, from `Prefs.bdj`).

## Test map

| Go test | Rust test |
| --- | --- |
| wittyblurayplayer/synth_test.go TestGuideAndFeatureOfEverySyntheticDisc | crates/witty-bluray/src/tests/player.rs::guide_and_feature_of_every_synthetic_disc |
| TestStartsTheFilmWhenTheProgramPlaysNothing | tests/player.rs::starts_the_film_when_the_program_plays_nothing |
| TestEditionsPlay | tests/player.rs::editions_play |
| TestEpisodesPlay | tests/player.rs::episodes_play |
| TestPartsOfAPlayAllPlaylist | tests/player.rs::parts_of_a_play_all_playlist |
| TestHostAnswersGuideAndChoose | tests/player.rs::opener_answers_guide_and_choose (no `Host.Handle`/JSON methods in-process; the guide's JSON shape is checked) |
| session_test.go TestLang3 | tests/player.rs::lang3 |
| session_test.go TestManifest | none: module manifest, not the engine's (WittyModule's) |
| bdsession/encrypted_test.go TestScrambled | tests/session.rs::scrambled_streams (an empty AACS folder is not a `DiscFs` file: the test puts one file in it) |
| TestRefusedDiscSessionClosesCleanly | tests/session.rs::refused_disc_session_closes_cleanly (refused at open: no session to ask) |
| TestNoEngineSaysSo | none: no helper process, the engine is linked |
| pointer_test.go TestTapsReachOnlyApplicationsThatTakeAPointer | tests/session.rs::taps_reach_only_applications_that_take_a_pointer |
| (new) locks and `ignore_locks` | tests/session.rs::locked_actions_are_refused_unless_ignored |
| (new) menu page, keys, PNG art, 3840x2160 draw limit | tests/session.rs::menu_view_keys_and_art |
| (new) info, `Start::Item/From`, locate, sounds, subtitles errors | tests/session.rs::info_and_item_start |
| (new) Java disc notes and fallback | tests/session.rs::a_java_disc_says_so_and_plays_from_its_playlists |

sweep_test.go and makeway_test.go belong to witty-disc-routes. The synthetic discs of the player tests are built in
the test process (Go ran the engine's export test and read `expected.json`); the folders stay in the temp folder.

## Go source -> Rust

| Go | Rust (src/session/) |
| --- | --- |
| player Open / Check / bdsession openEngine + Scrambled | mod.rs `open_session`, `open`, `opener`; encrypted.rs `scrambled` |
| Info, Start, PlayTitle, play, bdsession PlayItem, OpenMenu | mod.rs `info`, `start_disc`, `play_title`, `play`, `play_item`, `Session::start` |
| Do, lang3, syncTimer/tickTimer, touchMenuState | mod.rs `act`, `lang3`, `sync_timer`, `tick_timer`, `touch_menu_state` |
| present, presentBDJ, loadMenu, stop | mod.rs `present`, `present_bdj`, `load_menu`, `stop` |
| press, applyEffects, selectButton, moveSelection, keyPress | menu.rs |
| buildMenu, menuView, animationFPS, Art | menu.rs `build_menu`, `menu_view`, `animation_fps`, `menu_art` |
| buildTitle, locks, syncPosition | title.rs, mod.rs `locks` |
| layout, Locate/locateLaid, clipExtents/clipSegment, buildMedia, subPathSegments, audioFor, aspectOf, frameSize | layout.rs |
| Subtitles, textEvents, subPlayItem, hexColor, SubPic | subs.rs, `Session::sub_pic` |
| encodeImage | png.rs (the `png` crate, no default features) |
| guide.go whyLine, buildGuide, Choose, Guide, Choice | guide.rs (same JSON tags) |
| bdj.go bdjState, bdjOver, bdjAction (pointer/key/tick/ended), bdjEvent (video, pointer) | bdj.rs |
| bluray/transfer.go size checks | `menu::drawable` (menus up to 3840x2160 are drawn; the engine's own load limit of 4096 stays); `png::encode` refuses empty or over-4096 pictures |

## Where Go and Rust differ on purpose

- The player's timeline (each item starts at the entry point at or before IN) is used for `Media.segments`; the server's
  `preroll`/`stop`/`joins`/holes/`Outpoint`/`Lead` served FFmpeg inputs and have no field in `Media`, so they are not ported.
- `Presentation` values are returned by value; Go's nil returns become the current presentation, or a stop that says nothing
  has started.
- A timer is compared by value, so re-arming an identical timer while it runs does not restart its clock (Go compared pointers).
- `Prefs.low_power` and the server's `quality`/audio codec/`max height` have no use here.

## Nowhere to go (contract has no field)

- HDR tone map (`toneMap`, `isHDR`, `pictureHeight`), max height (`maxHeight`), yadif/bwdif choice and encoder presets:
  transcode settings, not `Media`. `Media.deinterlace` and `aspect` are set.
- `ButtonView.cmd` (debug), `SubEvent.outline` (outline colour of text subtitles), `TitleView.wide`, URLs of every kind.
- A sub-path audio stream (browsable slideshow music): `sub_path_media` lays it out as its own `Media`, but a `Presentation` holds one.
- Per-session idle sweep, session limits and logging (witty-disc-routes owns them).

## Left for later

- BD-J itself (next agent): starting a title's applications, `bdjPlay`, `bdjFallback`, psr/gpr/title/sound/pause/seek events,
  `PollBDJ`/`BDJFrame` behind `Bdj`, the `menu` action under `MenuCallMask`, the menu-exit counter.
- Subtitle pictures and a real IG menu through a full disc are covered by the engine's own tests and the transfer tests; no
  synthetic disc here has a PG stream, so `Session::subtitles` is tested only for its errors.

## WittyDisc 512a0e9: the contract's new fields

- `Media.hdr` and `Media.pictureHeight`: set in `build_media` from the first video stream (Go's `isHDR`; the height
  from the playlist's video format). Tone mapping and scaling are the host's, given these and the module's highest height.
  Test: `tests/session.rs::hdr_and_picture_height`.
- `Presentation.music`: a browsable slideshow's music kept in a sub-path, from `music_for` (`sub_path_media`, looping when
  the sub-path repeats), for titles and menus. No synthetic disc has such a sub-path yet.
- `SubEvent.outline`: a text subtitle's outline colour when its style has an outline.
- `ButtonView.cmd`: dropped on purpose (debug only). `TitleView.wide`: covered by `TitleView.aspect`.
