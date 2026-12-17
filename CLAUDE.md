# Notes for Claude

@RELEASE-CHANNELS.md
@MODULARITY.md

# This repository

Rust on module API 7: `crates/witty-bluray` (the engine) and `crates/wittybluray` (the module and the command-line tool). The Java under `bdj/` stays Java. Read `docs/RUST-PORT.md` for the decisions and the gaps, and `docs/port-map/` for each part.

- Build: `cargo build --release -p wittybluray`. Test: `cargo test --workspace`, then `witty check --strict` and `witty test`.
- Keep repositories and build folders on STUFF, never on the Mac's own disk.
- Never name copyrighted media titles, studios or brands in code, docs, issues, pull requests or commits.
