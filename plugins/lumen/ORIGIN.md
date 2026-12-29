# Herkunft / Origin – plugins/lumen

- Original: <https://github.com/Open-Resin-Alliance/LumenFormat> (branch `main`), commit
  `109d7d444c9714d8d41f3e3e0ddb47e21eaa1eda` (tag `v1.0` plus 3 commits; "Merge pull request #3 from
  Open-Resin-Alliance/fix/slicer-version-from-job"). Licence: MIT, Copyright (c) 2026 Open Resin Alliance
  (`LICENSE`, unchanged). The Rust crate `rust/lumen` (`lumen-format`) is MIT OR Apache-2.0
  (`rust/lumen/LICENSE-MIT`, `rust/lumen/LICENSE-APACHE`, unchanged); RayCraft uses it under MIT.
  `rust/corpus-gen/src/deflate.rs` is an altered zlib port under the zlib licence (Gailly/Adler); its
  notice stays in the file and must never be removed.
- The copyright stays with the original authors (Open Resin Alliance and contributors, see the git history
  of the original). This folder is **our maintained copy** ("unser gepflegter Stand"), not our own work.
  RayCraft makes no statement that the Open Resin Alliance supports RayCraft.
- In DragonFruit this folder was a Git submodule. RayCraft keeps it as a normal folder (since 0.4.0-beta.13)
  so that a fresh clone needs only public sources. The commit "plugins/lumen und plugins/anycubic als normale
  Ordner uebernehmen" contains the original files byte for byte (including `.gitattributes`, `.github/`).
  `.github/workflows/ci.yml` no longer runs here; the file is kept as it is.
- Changed by RayCraft: nothing so far. Later changes are listed by `git log -p -- plugins/lumen`.
  Rule for changes: `rust/lumen` (format library), `spec/` and `test-vectors/` stay byte-identical, because
  firmware reads `.lumen`. Only the encoder plug-in (`slicing/rust/`) and `materialSettings/` may change.
  `cargo fmt` does not touch the format library, `spec/` or `test-vectors/`. A correction that would need a
  format change is reported to the Open Resin Alliance, not built here.
- Fetching upstream changes later: in the RayCraft clone run
  `git -C <clone of the original> diff 109d7d444c9714d8d41f3e3e0ddb47e21eaa1eda <new commit> | git apply --directory=plugins/lumen -3`,
  then raise the commit above.
