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
- Changed by RayCraft (all changes: `git log -p -- plugins/lumen`):
  - 0.4.0-beta.13, encoder plug-in only (`slicing/rust/lumen_metadata.rs`, tests in `encoder_impl.rs`):
    retract. Before, a profile without retract distances got retract = first lift segment only (lift 1+4 mm
    -> retract 1+0 mm; burn-in layers inherited that 1 mm after a 3+4 mm lift). Now, per spec section 5
    "Motion model" (total travel = sum of the performed segments), the retract is the whole lift back,
    split like RayCraft's GOO encoder: last 1.5 mm at the slow retract speed, the rest fast (1+4 -> 3.5+1.5,
    burn-in 3+4 -> 5.5+1.5, now always written for the burn-in layers); single-stage lift keeps a
    single-stage retract; a fast segment at speed 0 moves the whole retract to the slow segment. Layer
    height is not subtracted (the spec says nothing about it; its examples retract exactly the lift).
    Retract distances a profile sets are treated like GOO (slow segment capped to the lift, dropped without
    slow speed, unset fast segment takes the rest); if they then do not add up to the lift, export is
    refused with a message instead of writing a short or long retract (GOO V1.2/V3.0 writes those as given).
    The CFW developer said (29.12.2026) the Ultra (tilting-vat) models ignore these values.
  Rule for changes: `rust/lumen` (format library), `spec/` and `test-vectors/` stay byte-identical, because
  firmware reads `.lumen`. Only the encoder plug-in (`slicing/rust/`) and `materialSettings/` may change.
  `cargo fmt` does not touch the format library, `spec/` or `test-vectors/`. A correction that would need a
  format change is reported to the Open Resin Alliance, not built here.
- Fetching upstream changes later: in the RayCraft clone run
  `git -C <clone of the original> diff 109d7d444c9714d8d41f3e3e0ddb47e21eaa1eda <new commit> | git apply --directory=plugins/lumen -3`,
  then raise the commit above.
