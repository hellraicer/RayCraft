# Herkunft / Origin – plugins/sdcp-v3

- Original: <https://github.com/Open-Resin-Alliance/df-plugin-sdcp-v3>, commit `671a9219`
  ("Merge pull request #1 from Open-Resin-Alliance/feat/lint-clean"). Licence: MIT, Copyright (c) 2026
  Open Resin Alliance (`LICENSE`, unchanged).
- In DragonFruit this folder was a Git submodule. RayCraft keeps it as a normal folder (since 0.4.0-beta.7)
  so that a fresh clone needs only public sources and contains the RayCraft changes.
- Changed by Hellraicer (RayCraft), December 2026: SDCP network upload (`network/index.ts`,
  `network/sdcpHandlers.ts`, `rust/network.rs`; new test `network/sdcpUpload.test.ts`): real file
  extension, MD5 of the whole file as form field, `Check=1`, evaluation of `success`, confirmation via
  the printer's file list before printing starts. Exact changes: diff against the original commit above
  and `git log -p -- plugins/sdcp-v3`.
- Printer names describe compatibility only.
