# Headless MCP server and local HTTP API

RayCraft can check, repair, hollow, punch, arrange and slice models without a
window and without a running app. Two front ends share one core
(`scripts/headless/tools.ts`), so both offer the same tools with the same results:

- **MCP over stdio** (`scripts/headless/mcpServer.ts`) for AI clients that speak
  the Model Context Protocol (protocol versions 2025-06-18, 2025-03-26, 2024-11-05).
- **HTTP API** (`scripts/headless/httpServer.ts`), **off by default**.

Neither front end can send a job to a printer or remote-control a running app.

## Installed with the Windows installer

The installer puts everything needed into `<install>\headless\`; no repo, no
installed Node.js and no `npm install` are needed:

| File | What |
|---|---|
| `raycraft-headless.mjs` | MCP server, HTTP API and the TypeScript CLI in one bundled file |
| `node\node.exe` | unmodified Node.js runtime (`node\LICENSE.txt`, `node\SOURCE.txt`) |
| `bin\` | `dragonfruit-cli.exe`, `dragonfruit-mesh-repair.exe`, `raycraft-hive.exe` |
| `printers\` | the printer presets |
| `RayCraft-API.cmd` | starts the HTTP API by hand |

- MCP: command `<install>\headless\node\node.exe`, arguments
  `<install>\headless\raycraft-headless.mjs` and `mcp`. *Settings → MCP and API*
  in the app shows this entry for Claude Desktop, ready to copy; the app never
  writes a client's configuration.
- HTTP API: `RayCraft-API.cmd` (sets `RAYCRAFT_HEADLESS_API=1`). Nothing starts
  with Windows or with the app.
- Data in RayCraft's data folder, `%APPDATA%\io.github.hellraicer.raycraft\headless\`
  (portable mode: `<portable root>\data\headless\`): `arbeit\` is the allowed
  folder when `RAYCRAFT_HEADLESS_ROOTS` is not set, `tmp\` the job folders,
  `api-token` the token file. `RAYCRAFT_HEADLESS_DATA` moves the whole folder;
  the variables below still override single parts.
- An update or the uninstaller first checks whether one of the four programs
  (`node\node.exe`, the three in `bin\`) is running (MCP server opened by an AI
  client); RayCraft's update card says so before the installer starts. Update:
  Yes ends exactly these programs, No (also silent mode) keeps them running on
  the old version until their client restarts them, Cancel changes nothing.
  Uninstall: Yes (also silent) ends them, No changes nothing. Rules in
  `src-tauri/nsis/headless-hooks.nsh`: running programs are renamed to
  `<name>.rc-old<N>` before the copy (put back if the installation fails, deleted
  later); only files listed in the `MANIFEST.txt` of the installed version are
  deleted (files a new version drops: after the copy, only while they still have
  the listed size and only when the new manifest was read completely), then empty folders;
  other files stay; links (junctions) are not followed. The data folder stays
  unless "delete app data" is chosen when uninstalling.
- Built by `scripts/headless/build-headless-bundle.mjs` (esbuild, cargo
  `--locked --offline`) as part of `beforeBundleCommand`. Only the official
  Node.js build is shipped: version and SHA-256 of `node.exe` are fixed in the
  script (from `nodejs.org/dist/<version>/SHASUMS256.txt`), as is the hash of the
  complete Node `LICENSE` (`scripts/headless/node-LICENSE.txt`); any difference
  stops the build.

## Requirements (running from the repo)

- `npm install` done in the repo (no extra packages are needed).
- Release builds of `rust/dragonfruit-mesh-repair` (with `--features manifold`)
  and `rust/dragonfruit-cli`. Other locations can be set with
  `RAYCRAFT_MESH_REPAIR_EXE` and `DRAGONFRUIT_CLI_PATH`.
- For hive only: a release build of `raycraft-hive` from
  `rust/dragonfruit-hive-infill` (AGPL-3.0), or `RAYCRAFT_HIVE_EXE`. Without it a
  call with `hive: true` is refused; everything else works.
- `RAYCRAFT_HEADLESS_ROOTS`: one or more folders (separated by `;`) that the tools
  may read from and write to. Paths outside them, paths with `..`, UNC/device
  paths, alternate data streams and links leading outside are rejected.
- `RAYCRAFT_HEADLESS_TMP` (optional): where each job keeps its private folder,
  the CLIs' temporary files included. It must not lie inside an allowed folder;
  default is a `raycraft-headless` folder in the system temp folder.

## How files are handled

No program ever opens a path the caller sent. Each job gets a private folder
under `RAYCRAFT_HEADLESS_TMP`:

- **Inputs** are copied there. The file is opened first, then its path is
  resolved and checked again, and both must name the same file (volume and
  file id). A folder swapped for a junction between check and open is refused.
- **Results** are written there and published only when the tool succeeds: a
  new file is created exclusively beside the target, checked, and renamed over
  it. An existing link, junction or hard link under the target name is
  replaced, never written through; a link as target is refused outright.
  A cancelled or failed job publishes nothing.
- **Scenes** are staged with the meshes the tool needs: placing or centring one
  model stages that model's mesh, arranging every visible model's, slicing every
  visible model's that is there. Hidden models are never asked for; a missing
  file of a model on another plate is no error, only a missing file on the plate
  being sliced is (with a German message naming the model). Each reference must
  be a plain file name in the scene's own folder (no folder part, `..`, drive or
  share) and passes the same checks as any input; the CLI then runs with
  `--mesh-dir-only` and reads nothing else.
- **Scene edits** take turns, also across processes (an MCP server and the HTTP
  API on the same scene): a lock file `.<scene>.raycraft-lock` beside the scene,
  created exclusively and renewed every 2 s. A lock whose process is gone, or
  that was not renewed for 30 s, counts as orphaned and is taken over. A tool
  waits at most 10 minutes for a scene; the edit replaces the file atomically.

## Limits

| What | Limit |
|---|---|
| heavy jobs waiting | 16 (then `busy`: MCP tool error, HTTP 429) |
| short calls at once | 8 |
| HTTP body | 1 MiB (413) |
| MCP message line | 8 MiB, counted in bytes as received (refused, the server reads on) |
| GOO read by `ebene_pruefen` | 2 GiB, at most 32768 px per side and 200 M pixels |

A cancel (`auftrag_abbrechen`, or `notifications/cancelled` from an MCP client)
ends the job's programs with their whole process tree. Job control
(`auftrag_status`, `auftraege_auflisten`, `auftrag_abbrechen`) runs outside these
limits, so waiting status queries never block a cancel.

## MCP server

```
node --import tsx scripts/headless/mcpServer.ts
```

Run it from the repo root. The client starts the process and talks JSON-RPC
over stdin/stdout. Long tools (check, repair, hollow, punch, arrange, slice,
layer check) run as jobs: each call waits up to `warten_s` seconds (default 25,
max 540). If the job takes longer, the call returns an `auftrag_id`; ask for it
with `auftrag_status`. If the client sends a progress token, progress arrives
as `notifications/progress` with a strictly increasing step count. Requests
before `initialize` are refused (except `ping`). `initialize` needs
`protocolVersion` (text); `capabilities` and `clientInfo` (with `name` and
`version`), when sent, must be objects; a second `initialize` is refused.
Notifications are never answered, and JSON-RPC batches are accepted for protocol
2025-03-26 and 2024-11-05 only (2025-06-18 has none).

## HTTP API

```
RAYCRAFT_HEADLESS_API=1 node --import tsx scripts/headless/httpServer.ts
```

- Listens on `127.0.0.1` only (port `RAYCRAFT_API_PORT`, default 47615).
- Every request needs `Authorization: Bearer <token>`. The token comes from
  `RAYCRAFT_API_TOKEN` (at least 32 characters) or from a token file
  (`RAYCRAFT_API_TOKEN_FILE`, default `~/.raycraft/headless-api-token`, created
  on first start). At every start the file is written anew: a new file with an
  access list for the current user alone (on Windows, inherited and any other
  explicit entries gone; elsewhere mode 600) replaces the old one, and the rights
  are checked afterwards; anything else stops the start. The token file must
  not lie inside an allowed folder, also not through a junction or link that
  leads into one. The server never prints the token.
- Foreign `Host` headers are rejected (421), foreign `Origin` headers too (403).
- A malformed request target is a 400; the server keeps running.

Routes:

| Method | Path | Purpose |
|---|---|---|
| GET | `/v1/werkzeuge` | list the tools with their argument schema |
| POST | `/v1/werkzeuge/<name>` | call a tool, JSON body = arguments |
| GET | `/v1/auftraege/<id>` | status of a long job |

## Tools

| Tool | What it does |
|---|---|
| `formate_auflisten`, `drucker_auflisten`, `drucker_lesen` | output formats, printer presets |
| `modell_pruefen`, `modell_reparieren` | mesh analysis, automatic repair |
| `modell_aushoehlen` | hollowing with the app's panel values (or raw options JSON) |
| `modell_stanzen` | drain holes |
| `szene_erstellen`, `szene_modell_hinzufuegen`, `szene_anzeigen`, `szene_modell_aendern`, `szene_anordnen` | `.voxl` scenes |
| `fusskalibrierung_erzeugen` | the six foot calibration cubes |
| `slicen` | GOO/CTB/… via `scene slice`, including foot zones, taper, PNG compression |
| `ebene_pruefen` | layer statistics and PNG previews from a GOO file |
| `auftrag_status`, `auftraege_auflisten`, `auftrag_abbrechen` | job control |

Arguments are checked strictly: unknown fields are rejected with a list of the
allowed fields.

### Hive

`modell_aushoehlen` with `hive: true` adds the app's "Hive under wide ceilings"
(off by default; 12 mm cells, 0.8 mm walls in world millimetres, converted to the
model like the app does). It runs `raycraft-hive`, RayCraft's own AGPL program,
with the app's options, so the result is the app's. The answer carries `hive`
with the program's report plus `status`, `angewendet`, `gesperrt`, a German
`meldung` and the panel's notice (`hinweis`: more resin, tiny enclosed spots of
up to 5 pixels may remain, not yet print-tested).

- Only in mode `cavity`. With an open face (`shell_open_face`) or `infill` the
  model is hollowed without hive and `gesperrt` is true (status
  `blocked_open_face` / `blocked_mode`), as in the app.
- An unevenly scaled model (`skalierung`) is refused with the app's message.
- Holes in a hive model: `hive_loecher` (same fields as `modell_stanzen.loecher`),
  computed from the solid model together with the hive, which keeps the lattice
  clear in front of each hole, like the app's re-punch. `modell_stanzen` knows no
  hive.
- `optionen_json` with a `hive` member needs `hive: true` as well; `hive` on any
  other tool is refused.
- Failures of `raycraft-hive` come back in German with its code
  (`invalid_options`, `input_unreadable`, `output_failed`, …).

The MIT program `dragonfruit-mesh-repair` stays free of hive: its `hollow`
refuses a `hive` field and points to the app and `raycraft-hive`.

## Command-line equivalents

The tools call the same commands you can run directly:

- `dragonfruit-mesh-repair hollow <mesh> --options <json|file> [--path staged|session]`
  and `dragonfruit-mesh-repair punch <mesh> --options <json|file>`, which use the same
  Rust functions as the app (`rust/dragonfruit-mesh-repair/src/staged_ops.rs`).
- `scene slice` with `--foot-by`, `--foot-taper`, `--bottom-tolerance-mm`,
  `--png-compression`, `--aa-supports`, `--job-out` and
  `calibration foot-cubes` in the [TypeScript CLI](cli.md).

## What is not covered

Remaining risks of the file handling, for someone who can change the allowed
folder while a job runs (a local user or program with the same rights):

- A **hard link** inside the allowed folder to a file elsewhere on the same
  volume is read like any file there: a hard link is the file itself, not a
  link the checks could follow.
- If the target folder is swapped for a junction at the exact moment a result
  is written, a new file with a random `.raycraft-tmp` name may be left in the
  junction's target; the check refuses the rename, so no existing file is
  overwritten there.
- Between the last check of the target folder and the rename (and the clean-up
  `unlink` of a failed attempt) a few microseconds remain in which a swapped
  junction is followed: the rename then fails or moves a file of the attacker's
  own into place inside the junction's target, and the clean-up could remove a
  file there that carries the random temporary name. Closing this gap needs
  renames relative to an open folder handle, which Node does not offer; it was
  not rebuilt. In 3 s of continuous swapping (156 swaps, 155 writes) nothing
  outside was changed.

## Other limits

- The app's import steps (centering, automatic repair on import) are not
  repeated; the tools work on the file as given.
- Automatic supports and automatic orientation are not available headless yet.
- Layer checks read GOO files only.
