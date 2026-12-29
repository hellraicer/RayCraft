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
- Changed by Hellraicer (RayCraft), December 2026 (beta.13): `slicing/rust/ctb_encoder.rs` – header print time
  now from the per-layer values of the layer table (exposure incl. transition layers, waits, lift/retract
  stage 1 and 2 as distance / speed in mm/min; speed 0 adds nothing), and the header slots that UVtools
  names VolumeMl/WeightG/CostDollars (plain) and MaterialMilliliters/Grams/Cost (encrypted) are written as 0
  instead of retract distances/speed; plus tests. Layer table unchanged. Field layout and the per-layer time
  rule were looked up in UVtools (<https://github.com/sn4k3/UVtools>, AGPL-3.0, commit `7793720b`:
  `ChituboxFile.cs`, `CTBEncryptedFile.cs`, `Layers/Layer.cs`, `Operations/OperationCalculator.cs`);
  no UVtools code was copied.
- `slicing/rust/ctb_crypto.rs` is identical to the public original (since its commit `06ecc16`, 2026-03-19);
  RayCraft did not add or change any key material.
