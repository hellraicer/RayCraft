# Herkunft / Origin – plugins/elegoo

- Original: <https://github.com/Open-Resin-Alliance/df-plugin-elegoo>, commit `be59b159`
  ("Merge pull request #17 … sin/tilting-retract-fix"; in DragonFruit 0.3.3 the pointer was on branch
  `sin/m2p`). Licence: MIT, Copyright (c) 2026 Open Resin Alliance (`LICENSE`, unchanged).
- In DragonFruit 0.3.3 this folder was a Git submodule. RayCraft keeps it as a normal folder so that a fresh
  clone needs only public sources. The first commit contains the original files unchanged; the RayCraft
  changes follow in the next commit.
- Changed by Hellraicer (RayCraft), December 2026: GOO encoder and metadata (`slicing/rust/goo_encoder.rs`,
  `goo_metadata.rs`, `goo_types.rs`, `encoder_impl.rs`), `slicing/gooFormatDefinition.ts` and Saturn
  printer profiles (`printers/saturn-series.json`). Exact changes: `git log -p -- plugins/elegoo`.
- Printer names and pictures are the manufacturer's and describe compatibility only.
