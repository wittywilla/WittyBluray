# libbluray 1.5.0

The source in `libbluray/` is VideoLAN's, under the LGPL 2.1 or later (`libbluray/COPYING`), from
<https://download.videolan.org/pub/videolan/libbluray/last/libbluray-1.5.0.tar.xz>
(SHA-512 `f35d89097ad0c263ffa2102aba0068e7fe9b85afe27b14cf3c34ed6eff5876d1528aa8a62c3941b767353be2e1de4ae765f1402bd44af4544d922ffb69cea354`).

Two files are changed, and each says so at its top. Both used a number from a damaged disc before checking it, and read
outside their memory:

- `src/libbluray/bdnav/navigation.c`: a mark could name a play item that isn't there.
- `src/libbluray/bdnav/clpi_parse.c`: an entry of a clip's EP map could name a fine entry that isn't there, a playlist a
  time sequence that isn't, and a time before a clip's first entry point gave an entry before the table.

Make the same changes in a newer version that still lacks them; `../tests/disc.rs` (`damaged_files_are_an_answer`) fails
without them.

Only what reads a disc folder's navigation files is here. Left out: everything that loads a decryption library, the
Java host, disc images (and libudfread with them), the loader of shared libraries, tools and examples.
`../src/without.c` answers for those parts that there is none. The helper is only given a copy of a disc's
navigation files, so it needs none of them.

To change the version, unpack the new source, copy the same files, and change `VERSION` in `../build.rs`, `bundled` in
`witty.json` and the chapter record in `../src/native.rs` if the public header changed it.
