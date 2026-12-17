# Port map: the module binary (crates/wittybluray)

Go sources: `api/{api,sources,store,serve}.go`, `sdui.go`/`sdui.json`, `integration_test.go`, and the old server's
`api_discrank.go`, `library/discrank.go`. Rust: `crates/wittybluray/src/`.

## Go test to Rust test (src/tests.rs)

| Go | Rust |
|---|---|
| api_test TestPageWithItsNames | `page_with_its_names`, `an_encrypted_disc_is_refused_and_an_unreadable_one_says_so` |
| TestAnalysisAndChoice | `analysis_and_choice`, `a_second_opinion_is_the_gap_in_words` |
| TestLabelsClean | `labels_clean` |
| TestSources | `sources_rows`, `sources_answer_for_blurays_the_person_may_see`, `the_copy_says_what_was_mended_and_what_a_second_opinion_said`, `an_encrypted_disc_gets_a_plain_refusal`, `the_compare_row_is_there_when_a_libbluray_can_be_asked` |
| TestDual (what goes with the module) | `data_goes_with_the_module_only_when_not_kept` |
| TestCommands | `witty test` ("every route answers as the routes document says") plus the operationIds in `screens.json` (`chooseFilm`, `clearChoice`, `rankDisc` twice) |
| sdui_test (screens match code and manifest) | `witty check --strict` |
| integration_test (module part) | `a_real_disc_is_a_page_and_a_ranking`, `an_encrypted_real_disc_is_ranked_but_has_no_page`, `what_the_engine_says_is_ranked_once_and_kept` |
| new | prefs: `settings_are_read_in_range`, `regions_are_registers`; streamer: `chapter_names_and_the_host_requests`; BD-J: `bdj_status_is_for_administrators`, `the_opener_opens_a_real_disc_with_and_without_java` |

## Routes

`witty_disc_routes::routes(...)` serves sessions and `/discs/{item}/thumb/{ttn}/{n}`. The module's own: `GET /discs/{id}`,
`GET|POST /discs/{id}/analysis`, `PUT|DELETE /discs/{id}/choice`, `PUT /discs/{id}/labels`, `GET /bdj/status`
(routes.rs). Sections (sections.rs) have the Go rows and subtitles; sources are registered in sources.rs.

## Decisions

- The ranking is kept in the store as `rank/<item>` with the engine version and a digest of the disc's files; it is
  believed only when both match. Failures are remembered 15 minutes.
- A choice is validated against playlists with items and video of 30 s or more (or the engine's pick). The page lists
  at most 4096 playlists.
- Disc files are read with the module's own ranged reader (path, else name) rather than `host_disc`, which uses the
  file's name.
- The still of a chapter is named by playlist token and millisecond (the Streamer trait gives no ttn/n).
- Settings: region A/B/C maps to 1/2/4; `lowPower` was added as in the DVD module. The Java path reaches the opener
  through a static set by the prefs function, since the session's Prefs has no such field.

## Gaps

- TODO(bdj-process): in API 7 Java runs in a second process `bdj` over a host-relayed socket. Until then
  `opener_with_java(LocalJava)` runs it in the main process when `bdjEnabled`.
- No second opinion: libbluray can't be loaded in a module. Asking says so in words; the compare row is shown only if
  the state allows, which it never does.
- The host's `TranscodeRequest` at the pinned SDK has no hdr or picture height, so they are not sent.
- No `check`, guide or play routes: the Go Blu-ray API had none of them.
- `host_disc` in witty-disc-routes may fail for folder items (uses `name` as the path); reported to the lead.
