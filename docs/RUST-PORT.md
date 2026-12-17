## Budgets

Go measured the worst disc with benchmarks (`BenchmarkOpenAndRank2000Playlists` and friends). The
Rust port counts bytes instead, the way WittyDVD does: `crates/witty-bluray/tests/memory_budget.rs`
is a test binary of its own whose global allocator is wrapped by the `cap` crate (a dev-dependency),
so nothing else's allocations are counted. It builds the stress disc (`synth::big_disc(2000)`, the
2,000-playlist disc `large_disc_is_bounded` uses), then opens it and ranks it (`open_source` and
`Disc::analyze`) and asserts the peak and the total.

Run it with `cargo test -p witty-bluray --features synth --test memory_budget -- --nocapture`.

| What | Measured | Limit |
|---|---|---|
| Peak held at once, opening and ranking 2,000 playlists, above the disc's own files | 36.7 MiB | 56 MiB |
| Allocated in all while doing so | 68.5 MiB | 104 MiB |

Measured on 2026-12-17, macOS arm64; debug and release builds count the same bytes (the numbers
are deterministic). The limits leave about half as much again as the measurement as headroom for
other allocators and platforms. Time is held by `large_disc_is_bounded` (growth, not an absolute
figure); opening and ranking 2,000 playlists took about 48 ms in a release build.
