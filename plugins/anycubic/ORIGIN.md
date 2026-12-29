# Herkunft / Origin – plugins/anycubic

- Original: <https://github.com/Open-Resin-Alliance/df-plugin-anycubic>, commit
  `cb7b9c92e66d5904ba1afbdd955c74c8697dca20` ("fix(afz): build against zip 9"), taken from branch `fix/cve`
  (the commit is also contained in `main`). Licence: MIT, Copyright (c) 2026 Open Resin Alliance
  (`LICENSE`, unchanged).
- The copyright stays with the original authors (Open Resin Alliance and contributors, see the git history
  of the original). This folder is **our maintained copy** ("unser gepflegter Stand"), not our own work.
  RayCraft makes no statement that the Open Resin Alliance supports RayCraft. Printer names describe
  compatibility only.
- In DragonFruit this folder was a Git submodule. RayCraft keeps it as a normal folder (since 0.4.0-beta.13)
  so that a fresh clone needs only public sources. The commit "plugins/lumen und plugins/anycubic als normale
  Ordner uebernehmen" contains the original files byte for byte.
- Changed by RayCraft: nothing so far. Later changes are listed by `git log -p -- plugins/anycubic`.
- Fetching upstream changes later: in the RayCraft clone run
  `git -C <clone of the original> diff cb7b9c92e66d5904ba1afbdd955c74c8697dca20 <new commit> | git apply --directory=plugins/anycubic -3`,
  then raise the commit above.
