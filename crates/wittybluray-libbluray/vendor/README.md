# libbluray 1.5.0

The source in `libbluray/` is VideoLAN's, under the LGPL 2.1 or later (`libbluray/COPYING`), from
<https://download.videolan.org/pub/videolan/libbluray/last/libbluray-1.5.0.tar.xz>
(SHA-512 `f35d89097ad0c263ffa2102aba0068e7fe9b85afe27b14cf3c34ed6eff5876d1528aa8a62c3941b767353be2e1de4ae765f1402bd44af4544d922ffb69cea354`).

One file is changed, and says so at its top: `src/libbluray/bdnav/navigation.c`. A damaged playlist's mark could name a
play item that isn't there, and `_fill_mark()` read outside its memory. Make the same change in a newer version that
still lacks it; `../tests/disc.rs` (`damaged_files_are_an_answer`) fails without it.

Only what reads a disc folder's navigation files is here. Left out: everything that loads a decryption library, the
Java host, disc images (and libudfread with them), the loader of shared libraries, tools and examples.
`../src/without.c` answers for those parts that there is none. The helper is only given a copy of a disc's
navigation files, so it needs none of them.

To change the version, unpack the new source, copy the same files, and change `VERSION` in `../build.rs`, `bundled` in
`witty.json` and the chapter record in `../src/native.rs` if the public header changed it.
