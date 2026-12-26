# Herkunft / Origin – plugins/ctb

- Original: <https://github.com/Open-Resin-Alliance/df-plugin-ctb>, commit `44861de1` (branch `main`,
  "Merge pull request #12 … feat/source-date-epoch"). Licence: MIT, Copyright (c) 2026 Open Resin Alliance
  (`LICENSE`, unchanged).
- In DragonFruit 0.3.3 this folder was a Git submodule. RayCraft keeps it as a normal folder so that a fresh
  clone needs only public sources (commit "plugins/ctb und plugins/elegoo als normale Ordner übernehmen").
  That commit contains the original files unchanged; the RayCraft changes follow in the next commit.
- Changed by Hellraicer (RayCraft), December 2026: `slicing/rust/ctb_encoder.rs`, `slicing/rust/encoder_impl.rs`
  (CTB encoder: exposure of transition layers fixed, step = (bottom − normal) / (T + 1), plus tests).
  Show the exact changes: `git log -p -- plugins/ctb`.
- `slicing/rust/ctb_crypto.rs` is identical to the public original (since its commit `06ecc16`, 2026-03-19);
  RayCraft did not add or change any key material.
