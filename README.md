# RayCraft – slicer for resin 3D printers

**English** · [Deutsch](README.de.md)

RayCraft is a modified version of [DragonFruit](https://github.com/Open-Resin-Alliance/DragonFruit)
(Open Resin Alliance), based on **DragonFruit 0.3.3** (commit `968a73d9`). RayCraft is **not** the original
and is neither published nor supported by the Open Resin Alliance. Please report RayCraft questions and bugs
only here: <https://github.com/hellraicer/RayCraft/issues>.

> **Beta:** version `0.4.0-beta.13`. The changes (GOO/CTB export, dimensional and elephant-foot compensation,
> Hive infill) are covered by tests and file comparisons but have **not yet been tried in real prints**.
> Please start with a test part.

## What RayCraft offers
- Own name and app identifier `io.github.hellraicer.raycraft`: own data/settings folder and own entry in
  "Apps & features"; an existing installation of the original is left alone.
- Own signed updates from `github.com/hellraicer/RayCraft`, installed only after you confirm a dialog.
- GOO/CTB export fixes, dimensional compensation, elephant-foot/erosion compensation, Hive infill (from
  Encrust, off by default).
- New in `0.4.0-beta.7`: interface size 80–200 % (*Settings → General*), network upload to SDCP printers with
  MD5 check and confirmation via the printer's file list before printing starts; GOO files name RayCraft as
  the creating program.
- New in `0.4.0-beta.8`: additional Elegoo profiles (**GOO V3.0** for Saturn 3 Ultra, Saturn 4 Ultra and Mars 5 Ultra;
  **LUMEN** "· LUMEN (experimentell)", no network upload, for Saturn 4 Ultra 16K, Saturn 4 Ultra, Saturn 4, Saturn 3 Ultra,
  Mars 5 and Mars 5 Ultra); Mars 5 (GOO) build height 150 instead of 165 mm; the GOO V1.2 retract now travels the whole
  lift (Saturn 4, Mars 5, Mars 4, Mars 4 DLP, Mars 4 Max) with a new field "Retract Distance 2"; edge smoothing "Balanced"
  without Z blur on fine displays (pixel edge ≤ 20 µm); fix when switching the output format back; resin import keeps
  bottom tolerance, taper, foot compensation and colour; faster print start (SDCP), command sent exactly once.
  **Honest status:** the Saturn 4 Ultra 16K accepts GOO V3.0 over the network, a **finished print** with this version is
  still pending. The new print start has only been tested against a simulated printer. The other printers and LUMEN are
  **not verified** on the device. Details: release notes.
- New in `0.4.0-beta.9`: plugins get their own data folder that survives plugin updates (removing a plugin asks whether to
  keep or delete the data); prompt when importing an older plugin version; plugins RayCraft cannot start stay in the list
  with the reason; stricter plugin-id checks; fix: some dialogs showed codes instead of text (already in beta.8), the plugin
  dialogs are translated into German. Slicing and file formats are unchanged; GOO V3.0 and the new print start are still not
  tried in a finished print on a device.
- New in `0.4.0-beta.10`: an installed plugin can read the scene on request (models, placement, printer and resin values; no
  meshes yet). This is **off by default** and is switched on per plugin under *Settings → Plugins*. In *Prepare* mode a
  "Plugin Analysis" card then offers progress and cancel. Plugins do **not run in a sandbox**: only install plugins you trust.
  Slicing and file formats are unchanged.
- New in `0.4.0-beta.13`: LUMEN and Anycubic are now normal folders in the repository (origin and licence stay, see `plugins/lumen/ORIGIN.md`, `plugins/anycubic/ORIGIN.md` and `NOTICE.md`; note for existing clones in `docs/dev/contributing.md`). CTB: the print time stored in the file is now calculated correctly (the time shown in the app is a separate estimate); volume, weight and cost are written as 0 instead of wrong values; motion is unchanged. LUMEN: retract now equals the lift (it was too short before); the format is unchanged. Anycubic (AFF): print time corrected. NanoDLP: tests only, no behaviour change. **Not tested on a device: Anycubic, NanoDLP, LUMEN.** Known: on tilting-vat printers the CTB print time is still too short (tilt time is missing).
- New in `0.4.0-beta.12`: plugins can, with their own permission, also read the scene's model meshes (per-plugin switch "May read model meshes" under *Settings → Plugins*, **off by default**, only together with "May read the scene"; plugin interface `hostApi` 2). Plugins run with your user rights; the switch is **not a sandbox**. Slicing and print files are unchanged.
- New in `0.4.0-beta.11`: Jupiter 2 (GOO V5.1) now retracts almost the whole lift (like CHITUBOX); new profiles
  "Saturn 4 · GOO V3.0" and "Mars 5 · GOO V3.0" next to the unchanged V1.2 profiles; more accurate print time in the GOO file
  for two-stage motion (still about 6–13 % below CHITUBOX); on plugin import and removal the scene is saved before the reload and
  offered for restore afterwards (otherwise RayCraft asks first); notice when very large STL files are loaded reduced; more German
  texts (e.g. the profiles window), the main view is still English. Jupiter 2 and both V3.0 profiles are **not tested on any
  device**; for the Mars 5 set "Retract Distance 2" to 2.0 mm by hand.
- Log with bug report (*Settings → Logging*): the report is only saved as a local file, nothing is sent; paths,
  addresses and names are masked automatically, but the masking is not complete – look at the file before you share it.
- All changes: `git log 968a73d9..HEAD`; origin and licences: [NOTICE.md](NOTICE.md).

## VOXL compatibility
RayCraft reads and writes `.voxl` scenes in the **same format** as the original (MIME
`application/vnd.dragonfruit.voxl+json` unchanged). Scenes open in both directions; settings that only
RayCraft has (e.g. elephant-foot compensation, Hive) are unknown to the original and are expected to be
ignored there (not tested). The installer takes over the `.voxl` association and hands it back to the
previous program on uninstall.

## Installing (Windows)
Download `RayCraft_<version>_x64-setup.exe` from the [releases](https://github.com/hellraicer/RayCraft/releases)
(RayCraft versions are currently pre-releases; please take the newest entry in the list).
The installer is **not code-signed** (no certificate), so Windows SmartScreen shows "Windows protected your
PC". Compare the SHA-256 checksum from the release notes (`Get-FileHash .\RayCraft_<version>_x64-setup.exe`),
then choose "More info → Run anyway".

The installer is German on German Windows, otherwise English. If RayCraft is already installed, it recommends
installing over it (settings and data are kept). Updates come from within RayCraft, only after you confirm.
From `0.4.0-beta.3` on, such an update only shows its progress and restarts RayCraft afterwards; an update from
an older version still shows all installer pages (just click "Next"). The update from beta.3 to beta.4 from within
the app was tried once and went through (27 Dec 2026); which pages appeared and whether RayCraft restarted by
itself was not recorded.

Known issues: during a manual installation "Next" occasionally does not react to the first click (click again).
Up to `0.4.0-beta.3`, uninstalling left an empty registry key of the file association (`VoxlFile`) behind; from
`0.4.0-beta.4` the installer removes it as well (checked on a real Windows system). The SDCP network upload has been tested on the Saturn 4 Ultra 16K, other SDCP printers are untested; the new print start (since beta.8) was only tested in simulation, not on a printer; the new profiles and LUMEN are unverified on the device;
an older file of the same name on the printer counts as
confirmation. The automatic removal of private data in the log and in the bug report is not complete.

## MCP and API (no window)
The Windows installer includes an **MCP server** (stdio, e.g. for Claude Desktop) and a **local HTTP API**
(folder `headless\` of the installation, with its own Node.js runtime, nothing else to install). They check, repair,
hollow and slice models to GOO/CTB. **Nothing starts by itself** and nothing can send to a printer; the API is off by
default and listens on `127.0.0.1` only, with a token.
**Settings → MCP and API** shows the ready entry for Claude Desktop (with the right install path) to copy; RayCraft
does not write it. Models and results go to `%APPDATA%\io.github.hellraicer.raycraft\headless\arbeit`. If the server
runs during an update or the uninstall, the installer asks before ending it. Details:
[docs/reference/headless-mcp-api.md](docs/reference/headless-mcp-api.md).
## Building (Windows 10/11, x64)
Prerequisites (once):
1. [Git](https://git-scm.com/), [Node.js 24](https://nodejs.org/) (version in `.nvmrc`).
2. [rustup](https://rustup.rs/); rustup fetches Rust 1.97.1 by itself (`rust-toolchain.toml`).
3. Visual Studio Build Tools 2022 or newer with "Desktop development with C++" (MSVC, Windows SDK, CMake).
4. WebView2 (part of Windows 11).

Build (Command Prompt or **Windows PowerShell 5.1**; for PowerShell 7 see the note below):
```
git clone --recurse-submodules https://github.com/hellraicer/RayCraft.git
cd RayCraft
git config core.longpaths true
npm ci
npm run generate:plugin-registry
npm run tauri:bundle:windows -- --config build-config/local-unsigned.conf.json
```
Output: `src-tauri/target/x86_64-pc-windows-msvc/release/RayCraft.exe` and the installer in
`…/release/bundle/nsis/`. `build-config/local-unsigned.conf.json` turns off the update signature (that needs
the publisher's private key). The build downloads the NSIS tool and the InetC plug-in (checksum-pinned).

Notes:
- In PowerShell 7 first run `$env:PSModulePath = "$env:windir\system32\WindowsPowerShell\v1.0\Modules"`,
  otherwise the Windows PowerShell scripts of the build miss `Get-FileHash`.
- Low on memory: `set CARGO_BUILD_JOBS=4`.
- Headless tools (optional): `cargo build --release --manifest-path rust/dragonfruit-cli/Cargo.toml`, likewise
  `rust/dragonfruit-mesh-repair` (`--features manifold`) and `rust/dragonfruit-hive-infill`.

User interface in a browser only: `npm ci`, then `npm run dev` and open <http://localhost:3005>.

## Tests
```
npx tsc --noEmit
npm test
npm run test:dom
cargo test --manifest-path src-tauri/Cargo.toml
```

## Contributing
See [CONTRIBUTING.md](CONTRIBUTING.md). The original project's rules remain in `AGENTS.md`, `docs/` and
`CODE_OF_CONDUCT.md`; addresses in them (Discord, translation, donations, website) belong to the
original project, not to RayCraft.

## Licence
RayCraft's own code: **AGPL-3.0-or-later**; the Hive part (Encrust) is **AGPL-3.0-only**. The combined program is
therefore under the **GNU Affero General Public License, version 3** – [LICENSE](LICENSE). Origin, third-party code, modifications:
[NOTICE.md](NOTICE.md). Third-party licences: [public/licenses/THIRD_PARTY_LICENSES.txt](public/licenses/THIRD_PARTY_LICENSES.txt),
in the app under *Settings → About*. Copyright notices of the DragonFruit authors are kept unchanged.
Printer and manufacturer names are used only to describe compatibility.
