<div align="center">

<img src="public/raycraft_assets/branding/raycraft_startbild.png" alt="RayCraft – open source resin slicer" width="100%" />

# RayCraft

**Slicer for resin 3D printers on Windows: prepare models, add supports and export print files for Elegoo, Anycubic and NanoDLP printers.**

<p>
  <a href="https://github.com/hellraicer/RayCraft/releases/latest"><img src="https://img.shields.io/github/v/release/hellraicer/RayCraft?include_prereleases&style=flat-square&label=release&color=7C3AED" alt="Latest release" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/licence-AGPL--3.0-0E7490?style=flat-square" alt="Licence: AGPL-3.0" /></a>
  <img src="https://img.shields.io/badge/platform-Windows%2010%2F11%20x64-334155?style=flat-square&logo=windows&logoColor=white" alt="Platform: Windows 10/11 x64" />
  <a href="https://github.com/hellraicer/RayCraft/releases"><img src="https://img.shields.io/github/downloads/hellraicer/RayCraft/total?style=flat-square&label=downloads&color=5B21B6" alt="Downloads" /></a>
</p>

<p>
  <a href="https://github.com/hellraicer/RayCraft/releases/latest"><img src="https://img.shields.io/badge/Download-Latest%20release-7C3AED?style=for-the-badge&logo=github&logoColor=white" alt="Download the latest release" /></a>
  <a href="https://hellraicer.github.io/RayCraft/"><img src="https://img.shields.io/badge/Website-hellraicer.github.io-0E7490?style=for-the-badge&logo=googlechrome&logoColor=white" alt="RayCraft website" /></a>
  <a href="README.de.md"><img src="https://img.shields.io/badge/Sprache-Deutsch-334155?style=for-the-badge" alt="Deutsche Fassung" /></a>
</p>

<p>
  <a href="#screenshots"><img src="https://img.shields.io/badge/Screenshots-5B21B6?style=for-the-badge" alt="Screenshots" /></a>
  <a href="#features"><img src="https://img.shields.io/badge/Features-5B21B6?style=for-the-badge" alt="Features" /></a>
  <a href="#printers-and-formats"><img src="https://img.shields.io/badge/Printers%20%26%20formats-5B21B6?style=for-the-badge" alt="Printers and formats" /></a>
  <a href="#installation"><img src="https://img.shields.io/badge/Installation-5B21B6?style=for-the-badge" alt="Installation" /></a>
  <a href="#updating"><img src="https://img.shields.io/badge/Update-5B21B6?style=for-the-badge" alt="Updating" /></a>
  <a href="#new-in-040-beta13"><img src="https://img.shields.io/badge/New%20in%20beta.13-7C3AED?style=for-the-badge" alt="New in beta.13" /></a>
  <a href="#api-mcp-and-plugins"><img src="https://img.shields.io/badge/API%20%C2%B7%20MCP%20%C2%B7%20Plugins-5B21B6?style=for-the-badge" alt="API, MCP and plugins" /></a>
</p>

<p>
  <a href="https://github.com/hellraicer/RayCraft/issues/new/choose"><img src="https://img.shields.io/badge/Report%20a%20bug-BE185D?style=for-the-badge&logo=github&logoColor=white" alt="Report a bug" /></a>
  <a href="#contributing"><img src="https://img.shields.io/badge/Contribute-0E7490?style=for-the-badge" alt="Contributing" /></a>
  <a href="#licence-and-origin"><img src="https://img.shields.io/badge/Licence-334155?style=for-the-badge" alt="Licence and origin" /></a>
</p>

<p>
  <a href="https://discord.gg/QvQESnprV"><img src="https://img.shields.io/badge/Discord-News-5865F2?style=for-the-badge&logo=discord&logoColor=white" alt="Discord: News" /></a>
  <a href="https://discord.gg/ZUp783sB3"><img src="https://img.shields.io/badge/Discord-General-5865F2?style=for-the-badge&logo=discord&logoColor=white" alt="Discord: General" /></a>
  <a href="https://discord.gg/KUAX4QYZC"><img src="https://img.shields.io/badge/Discord-Bug%20report-5865F2?style=for-the-badge&logo=discord&logoColor=white" alt="Discord: Bug report" /></a>
  <a href="https://discord.gg/JJ3pHgDyQ"><img src="https://img.shields.io/badge/Discord-Feedback-5865F2?style=for-the-badge&logo=discord&logoColor=white" alt="Discord: Feedback" /></a>
</p>

**English** · [Deutsch](README.de.md)

</div>

> **Beta:** version `0.4.0-beta.14`. The changes (GOO/CTB export, dimensional and elephant-foot compensation,
> Hive infill) are covered by tests and file comparisons but have **not yet been tried in real prints**.
> Please start with a test part.

RayCraft is a modified version of another open-source slicer and is **not** the original; it is neither published nor
supported by the original's authors (details: [Licence and origin](#licence-and-origin)). Please report RayCraft
questions and bugs only here: <https://github.com/hellraicer/RayCraft/issues>.

## Why RayCraft
- Export fixes and additional formats for common resin printers (CTB, GOO, Anycubic AFF/AZF, NanoDLP, LUMEN).
- Dimensional and elephant-foot compensation, Hive infill (off by default).
- Runs as its own app next to an existing installation of the original; updates only after you confirm.
- Honest status: what has and has not been tried on a device is listed under [Printers and formats](#printers-and-formats).

## Screenshots

<p align="center">
  <a href="docs/images/readme/main_en.png"><img src="docs/images/readme/main_en.png" width="100%" alt="RayCraft main window" /></a>
</p>

<table>
  <tr>
    <td align="center" width="50%"><a href="docs/images/readme/supports_en.png"><img src="docs/images/readme/supports_en.png" width="440" alt="Support editing in RayCraft" /></a><br /><sub>Supports</sub></td>
    <td align="center" width="50%"><a href="docs/images/readme/preview_en.png"><img src="docs/images/readme/preview_en.png" width="440" alt="Layer preview in RayCraft" /></a><br /><sub>Layer preview</sub></td>
  </tr>
  <tr>
    <td align="center" width="50%"><a href="docs/images/readme/printers_en.png"><img src="docs/images/readme/printers_en.png" width="440" alt="Printer library in RayCraft" /></a><br /><sub>Printer library</sub></td>
    <td align="center" width="50%"><a href="docs/images/readme/material_en.png"><img src="docs/images/readme/material_en.png" width="440" alt="Material profile in RayCraft" /></a><br /><sub>Material profile</sub></td>
  </tr>
</table>

## Features

| Area | What RayCraft does |
|---|---|
| Import | Meshes `.stl`, `.obj`, `.3mf`; scenes `.voxl` |
| Export | CTB, GOO (V1.2, V3.0, V5.1), Anycubic AFF/AZF, NanoDLP, LUMEN (experimental) – see [table](#printers-and-formats) |
| Accuracy | Dimensional compensation, elephant-foot/erosion compensation |
| Infill | Hive infill (from Encrust, off by default) |
| Edge smoothing | "Balanced" without Z blur on fine displays (pixel edge ≤ 20 µm) |
| Network | Upload to SDCP printers with MD5 check and confirmation via the printer's file list before printing starts |
| Interface | Interface size 80–200 % (*Settings → General*); German and English texts (the main view is still partly English) |
| Own app | App identifier `io.github.hellraicer.raycraft`: own data/settings folder and own entry in "Apps & features" |
| Updates | Own signed updates from `github.com/hellraicer/RayCraft`, installed only after you confirm a dialog |
| Scenes | `.voxl` in the same format as the original – see [VOXL compatibility](#voxl-compatibility) |
| AI Analysis | Own tab next to *Printing* (from beta.14): menu, options and results of an installed analysis plug-in; display only |
| Plugins | Own data folder per plugin; optional read access to the scene and model meshes, off by default |
| Automation | MCP server and local HTTP API without a window – see [API, MCP and plugins](#api-mcp-and-plugins) |
| Bug reports | Log with bug report (*Settings → Logging*), saved only as a local file, nothing is sent |

## Printers and formats
Taken from the printer profiles in the repository (`plugins/elegoo/printers/`, `plugins/anycubic/printers/`,
`plugins/athena/printers/`). **Status** means: *tested on the device* = tried on a real printer; *untested* = only
tests and file comparisons; *experimental* = format still in trial.

| Manufacturer | Printer | Formats (profiles) | Network | Status |
|---|---|---|---|---|
| ELEGOO | Saturn 4 Ultra 16K | CTB, GOO V3.0, LUMEN | SDCP | Network upload **tested on the device** (GOO V3.0 is accepted); a finished print with this version is still pending. LUMEN: experimental |
| ELEGOO | Saturn 4 Ultra | CTB, GOO V3.0, LUMEN | SDCP | untested; LUMEN experimental |
| ELEGOO | Saturn 3 Ultra | CTB, GOO V3.0, LUMEN | SDCP | untested; LUMEN experimental |
| ELEGOO | Mars 5 Ultra | CTB, GOO V3.0, LUMEN | SDCP | untested; LUMEN experimental |
| ELEGOO | Mars 4 Ultra | CTB | SDCP | untested |
| ELEGOO | Saturn 4, Mars 5 | GOO V1.2, GOO V3.0, LUMEN | – | untested; LUMEN experimental |
| ELEGOO | Mars 4, Mars 4 DLP, Mars 4 Max | GOO V1.2 | – | untested |
| ELEGOO | Saturn 3, Saturn 2, Saturn 2 14K, Mars 3, Mars 3 Pro | CTB (v5, encrypted) | – | untested |
| ELEGOO | Mars 2, Mars 2 Pro | CTB v2 | – | untested |
| ELEGOO | Jupiter, Jupiter SE | CTB v5 | – | untested |
| ELEGOO | Jupiter 2 | GOO V5.1 | – | untested |
| Anycubic | Photon Mono M7, M7 Pro, M7 Max, Mono 4 Ultra, P1, P1 Max | AZF | – | untested |
| Anycubic | Photon Mono, Mono SE, Mono SQ, Mono 2, Mono 4, Mono 4K, Mono M5, M5s, M5s Pro, Mono X, X2, X 6K / M3 Plus, X 6Ks, M3, M3 Max, M3 Premium, D2, Ultra, X, S, Zero | AFF | – | untested |
| Concepts3D | Athena 8K, Athena 12K, Athena II 12K, Athena II 16K (8-bit, 3-bit) | NanoDLP | NanoDLP | untested |
| Open Resin Alliance | Athena II 16K | LUMEN | Odyssey | untested; LUMEN experimental |

Printer and manufacturer names are used only to describe compatibility.

<details>
<summary><b>VOXL compatibility</b></summary>

### VOXL compatibility
RayCraft reads and writes `.voxl` scenes in the **same format** as the original (MIME
`application/vnd.dragonfruit.voxl+json` unchanged). Scenes open in both directions; settings that only
RayCraft has (e.g. elephant-foot compensation, Hive) are unknown to the original and are expected to be
ignored there (not tested). The installer takes over the `.voxl` association and hands it back to the
previous program on uninstall.

</details>

## Installation
1. Download `RayCraft_<version>_x64-setup.exe` from the [latest release](https://github.com/hellraicer/RayCraft/releases/latest).
2. The installer is **not code-signed** (no certificate), so Windows SmartScreen shows "Windows protected your
   PC". Compare the SHA-256 checksum from the release notes (`Get-FileHash .\RayCraft_<version>_x64-setup.exe`).
3. Then choose "More info → Run anyway".

The installer is German on German Windows, otherwise English. If RayCraft is already installed, it recommends
installing over it (settings and data are kept).

## Updating
Updates come from within RayCraft, only after you confirm. From `0.4.0-beta.3` on, such an update only shows its
progress and restarts RayCraft afterwards; an update from an older version still shows all installer pages (just
click "Next"). Alternatively install the new setup over the old version.

<details>
<summary>Update test so far</summary>

The update from beta.3 to beta.4 from within the app was tried once and went through (27 Dec 2026); which pages
appeared and whether RayCraft restarted by itself was not recorded.

</details>

## New in 0.4.0-beta.14
- New *AI Analysis* tab next to *Printing*: the plug-in's own menu on the left, options and results on the right
  (tiles, findings, tables, curves). RayCraft only shows the results; nothing in the scene is changed.
- Print settings can optionally be attached to the plug-in; you see beforehand what is sent. Plug-ins without a menu work as before.
- More German translations. For developers: plug-in contract v2, SDK and test host.
- The tab needs an installed plug-in; the matching RayCraft AI plug-in with the new menu is released separately.
  3D preview and applying results to the scene will follow later.
- **Known:** the print time shown in the app is calculated from default values and can differ from the time on the printer.

## New in 0.4.0-beta.13
- LUMEN and Anycubic are now normal folders in the repository (origin and licence stay, see `plugins/lumen/ORIGIN.md`,
  `plugins/anycubic/ORIGIN.md` and `NOTICE.md`; note for existing clones in `docs/dev/contributing.md`).
- CTB: the print time stored in the file is now calculated correctly (the time shown in the app is a separate
  estimate); volume, weight and cost are written as 0 instead of wrong values; motion is unchanged.
- LUMEN: retract now equals the lift (it was too short before); the format is unchanged.
- Anycubic (AFF): print time corrected.
- NanoDLP: tests only, no behaviour change.
- **Not tested on a device: Anycubic, NanoDLP, LUMEN.** Known: on tilting-vat printers the CTB print time is still
  too short (tilt time is missing).

<details>
<summary><b>Earlier versions (beta.7 – beta.12)</b></summary>

- **`0.4.0-beta.12`:** plugins can, with their own permission, also read the scene's model meshes (per-plugin switch
  "May read model meshes" under *Settings → Plugins*, **off by default**, only together with "May read the scene";
  plugin interface `hostApi` 2). Plugins run with your user rights; the switch is **not a sandbox**. Slicing and print
  files are unchanged.
- **`0.4.0-beta.11`:** Jupiter 2 (GOO V5.1) now retracts almost the whole lift (like CHITUBOX); new profiles
  "Saturn 4 · GOO V3.0" and "Mars 5 · GOO V3.0" next to the unchanged V1.2 profiles; more accurate print time in the GOO
  file for two-stage motion (still about 6–13 % below CHITUBOX); on plugin import and removal the scene is saved before
  the reload and offered for restore afterwards (otherwise RayCraft asks first); notice when very large STL files are
  loaded reduced; more German texts (e.g. the profiles window), the main view is still English. Jupiter 2 and both V3.0
  profiles are **not tested on any device**; for the Mars 5 set "Retract Distance 2" to 2.0 mm by hand.
- **`0.4.0-beta.10`:** an installed plugin can read the scene on request (models, placement, printer and resin values; no
  meshes yet). This is **off by default** and is switched on per plugin under *Settings → Plugins*. In *Prepare* mode a
  "Plugin Analysis" card then offered progress and cancel (from beta.14 in its own *AI Analysis* step, right of *Printing*). Plugins do **not run in a sandbox**: only install plugins you
  trust. Slicing and file formats are unchanged.
- **`0.4.0-beta.9`:** plugins get their own data folder that survives plugin updates (removing a plugin asks whether to
  keep or delete the data); prompt when importing an older plugin version; plugins RayCraft cannot start stay in the
  list with the reason; stricter plugin-id checks; fix: some dialogs showed codes instead of text (already in beta.8),
  the plugin dialogs are translated into German. Slicing and file formats are unchanged; GOO V3.0 and the new print
  start are still not tried in a finished print on a device.
- **`0.4.0-beta.8`:** additional Elegoo profiles (**GOO V3.0** for Saturn 3 Ultra, Saturn 4 Ultra and Mars 5 Ultra;
  **LUMEN** "· LUMEN (experimentell)", no network upload, for Saturn 4 Ultra 16K, Saturn 4 Ultra, Saturn 4, Saturn 3
  Ultra, Mars 5 and Mars 5 Ultra); Mars 5 (GOO) build height 150 instead of 165 mm; the GOO V1.2 retract now travels the
  whole lift (Saturn 4, Mars 5, Mars 4, Mars 4 DLP, Mars 4 Max) with a new field "Retract Distance 2"; edge smoothing
  "Balanced" without Z blur on fine displays (pixel edge ≤ 20 µm); fix when switching the output format back; resin
  import keeps bottom tolerance, taper, foot compensation and colour; faster print start (SDCP), command sent exactly
  once. The new print start has only been tested against a simulated printer.
- **`0.4.0-beta.7`:** interface size 80–200 % (*Settings → General*), network upload to SDCP printers with MD5 check and
  confirmation via the printer's file list before printing starts; GOO files name RayCraft as the creating program.

All changes: `git log 968a73d9..HEAD`; details: release notes.

</details>

## Known limitations
- No print with this version has been finished on a device yet; start with a test part.
- The SDCP network upload has been tested on the Saturn 4 Ultra 16K only; other SDCP printers are untested. The new
  print start (since beta.8) was only tested in simulation, not on a printer.
- Jupiter 2, the V3.0 profiles, LUMEN, Anycubic (AFF/AZF) and NanoDLP are untested on the device.
- On tilting-vat printers the CTB print time stored in the file is still too short (tilt time is missing).
- An older file of the same name on the printer counts as upload confirmation.
- The automatic removal of private data (paths, addresses, names) in the log and in the bug report is not complete –
  look at the file before you share it.
- Plugins do **not run in a sandbox** and have your user rights: only install plugins you trust.

<details>
<summary>Installer notes</summary>

- During a manual installation "Next" occasionally does not react to the first click (click again).
- Up to `0.4.0-beta.3`, uninstalling left an empty registry key of the file association (`VoxlFile`) behind; from
  `0.4.0-beta.4` the installer removes it as well (checked on a real Windows system).

</details>

## API, MCP and plugins

### MCP server and local HTTP API (no window)
The Windows installer includes an **MCP server** (stdio, e.g. for Claude Desktop) and a **local HTTP API**
(folder `headless\` of the installation, with its own Node.js runtime, nothing else to install). They check, repair,
hollow and slice models to GOO/CTB. **Nothing starts by itself** and nothing can send to a printer; the API is off by
default and listens on `127.0.0.1` only, with a token.
**Settings → MCP and API** shows the ready entry for Claude Desktop (with the right install path) to copy; RayCraft
does not write it. Models and results go to `%APPDATA%\io.github.hellraicer.raycraft\headless\arbeit`. If the server
runs during an update or the uninstall, the installer asks before ending it. Details:
[docs/reference/headless-mcp-api.md](docs/reference/headless-mcp-api.md).

### Plugins
Plugins are managed under *Settings → Plugins*. Each plugin has its own data folder that survives plugin updates.
Reading the scene and reading model meshes are separate per-plugin switches, both **off by default**. Plugins are
**not sandboxed**. For plugin authors: [docs/dev/plugins-sdk/authoring.md](docs/dev/plugins-sdk/authoring.md),
[docs/dev/plugins-sdk/protocol.md](docs/dev/plugins-sdk/protocol.md).

## Building from source

<details>
<summary><b>Build on Windows 10/11 (x64)</b></summary>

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

</details>

<details>
<summary><b>Tests</b></summary>

```
npx tsc --noEmit
npm test
npm run test:dom
cargo test --manifest-path src-tauri/Cargo.toml
```

</details>

## Contributing
See [CONTRIBUTING.md](CONTRIBUTING.md). Bugs and ideas: [issues](https://github.com/hellraicer/RayCraft/issues/new/choose) – GitHub issues remain the way to report bugs so they can be tracked.
RayCraft Discord: [News](https://discord.gg/QvQESnprV), [General](https://discord.gg/ZUp783sB3), [Bug report](https://discord.gg/KUAX4QYZC), [Feedback](https://discord.gg/JJ3pHgDyQ).
The original project's rules remain in `AGENTS.md`, `docs/` and `CODE_OF_CONDUCT.md`; addresses in them (Discord,
translation, donations, website) belong to the original project, not to RayCraft.

## Licence and origin
RayCraft is a modified version of [DragonFruit](https://github.com/Open-Resin-Alliance/DragonFruit)
(Open Resin Alliance), based on **DragonFruit 0.3.3** (commit `968a73d9`). RayCraft is **not** the original and is
neither published nor supported by the Open Resin Alliance. All changes: `git log 968a73d9..HEAD`.

RayCraft's own code: **AGPL-3.0-or-later**; the Hive part (Encrust) is **AGPL-3.0-only**. The combined program is
therefore under the **GNU Affero General Public License, version 3** – [LICENSE](LICENSE). Origin, third-party code,
modifications: [NOTICE.md](NOTICE.md). Third-party licences:
[public/licenses/THIRD_PARTY_LICENSES.txt](public/licenses/THIRD_PARTY_LICENSES.txt), in the app under
*Settings → About*. Copyright notices of the DragonFruit authors are kept unchanged.
Printer and manufacturer names are used only to describe compatibility.
