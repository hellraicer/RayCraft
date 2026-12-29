# Protocol

Status: **shipped** for frames, handshake and the ring. Capability messages are
designed (see the capability pages) and arrive with their host adapters.

Version: `PROTOCOL_VERSION` in `rust/dragonfruit-plugin-sdk/src/lib.rs`. The
package manifest declares it as `entry.proto`. The host accepts a range,
`MIN_PROTOCOL_VERSION`..=`PROTOCOL_VERSION` (today 2..=3), at import and before
every start, and sends the package's own `entry.proto` in `hello`; the SDK serves
the same range and refuses a `hello` outside it. Nothing is guessed.

## Protocol version

`PROTOCOL_VERSION` is `3`, `MIN_PROTOCOL_VERSION` is `2`. Protocol 1 (another ring
layout, no tank index) is gone; a package that declares `proto: 1` is refused at
import. A host and plugin that disagree are refused at the handshake, and the host
speaks the package's own version, so a protocol-2 plugin keeps working unchanged
against a newer RayCraft.

- **2** adds the tank index to encode layers: `encodeLayer.tank` on the wire, and
  `tankIndex` in the ring slot header (offset 32, ring version 2). A protocol-2
  session never carries `features`, jobs or read messages.
- **3** adds the read job (see "Read job" below). Everything from protocol 2 is
  unchanged. A package that declares `proto: 3` is refused by RayCraft beta.9 and
  older with a clear message.

`rust/dragonfruit-plugin-package/examples/pack.rs` writes protocol 2 unless given
`--proto 3`, so rebuilding an old plugin against the new SDK does not change what
its package claims.


## Two channels

| Channel | Carries | Shape |
| --- | --- | --- |
| stdio | control and metadata | length-prefixed frames, JSON payload |
| a file the host maps | bulk layer bytes | the shared ring, opaque slots |

Stdio is unbuffered traffic on stdin, not a socket: nothing to connect to,
nothing to authenticate, and the process dies with its parent.

## Frames

```text
frame := u32 length (LE, includes the kind byte) | u8 kind | payload[length - 1]
```

- `kind 0` is JSON. `kind 1` is bulk: layer bytes in the `pipe` transport, and the
  preview PNG in either transport.
- The length includes the kind byte, so a frame is never empty.
- The cap is 64 MiB per frame, kind byte included (`MAX_FRAME_BYTES` in
  `rust/dragonfruit-plugin-sdk/src/frame.rs`). In the default `shm` transport layer
  bytes travel through the ring instead, and the pipe carries control only. Read
  jobs (protocol 3) split meshes into chunks below this cap.
- A reader that sees a length it cannot trust errors before allocating.
- A clean end-of-stream between frames is **not** an error: the host is gone,
  exit quietly. A stream that ends mid-frame is a protocol error.

## Handshake

```json
→ {"type":"hello","proto":2,"transport":"shm","appVersion":"0.4.0"}
← {"type":"ready","pluginId":"alphabeta.alphaprint","version":"1.0.0",
   "capabilities":["slicerEncoder","networkOperations"],
   "formats":[{"ext":".apf"}]}
→ {"type":"shutdown"}
```

`hello` is the only thing the host sends before `ready`. After it:

- the id must equal the manifest's;
- every capability and format in `ready` must be declared by the manifest;
- the host records the negotiated `transport` and ignores a plugin that answers
  with one it did not offer.

Both `hello` and `ready` may carry `features`, a list of names for optional
protocol additions the sender understands. It is left out when empty, so the
protocol-2 wire shape is unchanged, and a name the receiver does not know is
ignored. An optional message is only sent to a side that named it. Protocol 3 has
two names, `sceneRead` and `meshRead`, offered by the **host** in `hello`:

```json
→ {"type":"hello","proto":3,"transport":"pipe","appVersion":"0.4.0-beta.10","features":["sceneRead"]}
```

The host offers a name only when the manifest declares the capability **and** the
user has enabled that capability for this plugin. The host offers `meshRead`
only alongside `sceneRead`. A plugin's `ready` in protocol 3
carries no `features`; the host decides from the manifest.

`shutdown` between operations ends the session; the process exits 0. The host
also ends the session by closing stdin.

## Capability messages

`network` and the encode session are implemented on both sides; file-type
messages are designed (see that page).

### Encode

```json
→ {"type":"encodeBegin","id":7,"format":".apf","layers":1200,
   "job":{"widthPx":4096,"layerHeightMm":0.05}}
→ {"type":"encodeLayer","id":7,"index":0,"slot":3,"kind":"png","bytes":182344}
← {"type":"slotFree","slot":3}
← {"type":"progress","id":7,"done":1,"total":1200}
→ {"type":"encodeEnd","id":7,"output":"job.apf"}
← {"type":"encodeDone","id":7,"path":"job.apf","bytes":48123904}
→ {"type":"encodeCancel","id":8}
← {"type":"encodeCancelled","id":8}
```

The session ends when the host sends `encodeEnd`, which carries the output path;
a plugin that streams runs only learns the destination then. The slot-free message is what lets the host reuse a slot; a
plugin that never frees one starves the session at four layers.

### Import

```json
→ {"type":"import","id":5,"input":"…/import-5/job.apf","output":"…/import-5/scene.dfimport"}
← {"type":"importDone","id":5,"path":"…/import-5/scene.dfimport"}
```

No detect round trip: the manifest's extension already picked the plugin. The
host writes the file into a per-import directory, checks the container header and
deletes the directory afterwards, so a plugin writes only inside it. Container
layout: `docs/dev/plugins-sdk/file-types.md`.

### Network

```json
→ {"type":"network","id":11,"request":{"operation":"printer/status"}}
← {"type":"networkResult","id":11,"status":200,"body":{"state":"printing"}}
```

The host sends one request at a time per plugin and correlates the answer by
`id`; an answer for an id that already timed out is discarded and the next one is
read. A `networkResult` with a `5xx` status means the integration talked to the
printer and failed. A protocol-level failure is an `error` frame, which ends the
session and makes the host restart the process.

### Read job (protocol 3)

A plugin with the capability `sceneRead` may read the loaded
scene and the printer and resin profile. It never changes anything in RayCraft.
The user starts a job with "Analyze with plugin" (the *AI Analysis* step right of Printing, shown only while such a plugin is installed); RayCraft starts
one process per job and it ends with the job. Requests are only valid inside a job;
in encode, import, preview and network sessions they are protocol errors.

```json
→ {"type":"job","id":7,"jobId":"…","kind":"analyze","params":{"scope":{"kind":"all"},"includeHidden":false}}
← {"type":"sceneRead","id":1,"contract":"raycraft.sceneRead","contractVersion":1}
→ {"type":"sceneReadResult","id":1, …}        or  {"type":"readError","id":1,"code":"not-permitted", …}
← {"type":"progress","id":7,"done":1,"total":3}
← {"type":"jobDone","id":7,"sceneRevision":42,"summary":{"status":"partial", …}}
→ {"type":"jobCancel","id":7}                    ← {"type":"jobCancelled","id":7}  (within 2 s)
```

- One open request at a time. `jobDone` comes exactly once, also after a technical
  failure (`status: "failed"`). `meshRead` answers with a header plus bulk chunk
  frames; in `hostApi` 1 (beta.10) RayCraft answers it with `not-permitted`.
- Limits: request 64 KiB, answer header 1 MiB, chunk 67 108 863 bytes, mesh 2 GiB,
  `jobDone` 64 KiB; `sceneRead` 15 s, `meshRead` 300 s, whole job 30 min. A plugin
  that does not answer a cancel in time, crashes, hangs or stops reading its stdin
  is ended and the job reports a failure; RayCraft stays usable.
- Read error codes (nine, unchanged in `jobDone.code`): `unknown-model`,
  `stale-revision`, `mesh-too-large`, `not-permitted`,
  `unsupported-contract-version`, `no-scene`, `geometry-pending`,
  `invalid-request`, `internal`. Plugins may add `unsupported-scope`, `no-models`,
  `analysis-failed`.
- `title`, `message` and warning texts of `jobDone` are the plugin's words: RayCraft
  shows them as plain text, marked as coming from the plugin.

**Permission.** Reading is **off by default** per plugin and switched on in
Settings → Plugins. It is stored in `plugins-sideloaded/settings.json` with the
publisher fingerprint. A key change invalidates both grants. Adding mesh access
preserves the scene setting and starts with mesh reading disabled. RayCraft checks it before every request; with the switch off the user
interface is never asked. This regulates what RayCraft hands out. It is not a
sandbox: the plugin is still a normal program with the user's rights.

**Model meshes (hostApi 2).** Request only after a successful scene read in the
same job, with a new request ID and the returned scene revision, for example

```json
{"type":"meshRead","contract":"raycraft.meshRead","contractVersion":1,"id":2,"modelId":"m-0001-box","sceneRevision":42,"space":"model","maxChunkBytes":1048576}
```

Only model space is supported. Re-read the scene on `stale-revision`. Match
`geometryRevision` to the scene and apply its transform including the center
offset.

**Coordinate space and `transform`.** The positions are in **model space**
(`space: "model"`, millimetres, the model's own coordinates before placement).
World = the scene model's `transform.modelToWorld` (column-major, includes
`centerOffsetMm`) applied to each position; for a mirrored transform swap the
2nd and 3rd index of each triangle. The header field `transform` is
**optional** in the contract and **RayCraft does not send it at present**:
take the transform from the `sceneReadResult` model with the same `modelId`.
A host that adds it later sends the scene's value. The SDK builds the header
with `read::mesh_read_header`, the function RayCraft sends with, and the test
host plays exactly that (`--mesh-transform` adds the optional field). The loaded mesh can be reduced, excludes separate supports and omits
unbaked hollowing. Check `geometryReduced`, `unbakedModifiers` and `supports`.
The header describes little-endian f32 XYZ positions welded by exact bit
patterns followed by u32 triangle indices. Verify each declared chunk SHA-256
and the entire bulk SHA-256 before use. Cancellation can interrupt the transfer.

The optional chunk maximum accepts 64 through 67,108,863 bytes. Default 1 MiB.
If the resulting JSON header would exceed 1 MiB the host replies only with
`invalid-request` and `retryable: false`. Use a larger maximum in a new request
in the same job. The host never increases a requested maximum silently.

**`hostApi`.** The manifest field `hostApi` names the host interface a package
needs: `1` = scene (`sceneRead`), `2` = also meshes (`meshRead`, not in beta.10).
For `proto: 3` packages RayCraft refuses a `hostApi` above what it serves, at
import and before every start. A protocol-2 manifest keeps any `hostApi` without
effect.

Contract text, data fields and test host: `rust/dragonfruit-plugin-sdk/LESEVERTRAG_TESTHOST.md`
(`read_plugin` is the reference plugin, `test_host` plays RayCraft's side).

### Actions (contract v2, feature `actions2`)

A read plugin may describe a **menu of actions** with typed options in its
manifest; RayCraft draws the menu and the option forms, starts one action per
job and shows typed **result blocks**. The plugin suggests, RayCraft draws and
acts with its own functions; a plugin never sends HTML, code, paths or links,
and every text is plain text in English and German (`{"en": "…", "de": "…"}`).

**Negotiation, backwards compatible both ways.** The package keeps `proto: 3`,
its capabilities and its `hostApi`; the menu is the optional manifest field
`actions` (`contractVersion: 2`), which older hosts ignore. A host that serves
the contract adds `actions2` to `hello.features` when the field checks out
(`parse_menu` in `rust/dragonfruit-plugin-sdk/src/actions.rs`). Only then does
it send `kind: "action"` or `kind: "choices"`, and only then may the plugin send
`resultBlock`. Without `actions2` everything stays as in "Read job" above, so a
v2 plugin must keep answering `analyze`. An unusable field never refuses a
package: the menu is hidden (`actions-manifest-invalid`) and the v1 job stays.

```json
→ {"type":"hello","proto":3,"transport":"pipe","appVersion":"…","features":["sceneRead","actions2"]}
→ {"type":"job","id":7,"jobId":"…","kind":"action","params":{"action":"geometry.check",
   "options":{"detail":"normal"},"scope":{"kind":"all"},"includeHidden":false,
   "sceneRevisionAtStart":42,"hostSessionId":"…","locale":"de","attachments":[]}}
← {"type":"resultBlock","id":7,"block":{"type":"metrics","id":"m1","items":[…]}}
← {"type":"jobDone","id":7,"sceneRevision":42,"summary":{…}}
```

- **Menu.** Groups and actions with id, order, icon from a fixed list, title
  and subtitle, `category` (`analysis`, `proposal`, `history`, `input`),
  `requires` (`sceneRead`, `meshRead`, `pluginData`), `scopes`, `timeoutS`
  (10–1800), `needs` (host features such as `actions2.preview`; an action whose
  needs the host lacks is not shown), optional `confirm` and `accepts`.
  Unknown icons become `dot`; unknown groups, categories or needs hide the
  action; an unknown option type locks it.
- **Options.** `toggle`, `choice`, `number` (unit, min, max, step), `integer`,
  `text` (`maxLength` ≤ 500), `profile` (`host.printer`/`host.resin` = the
  active profile only; `plugin.list` = a list from a 15 s `choices` job, kept
  by the UI until the next `input`/`history` run or a refresh). `visibleIf`
  names an earlier option; invisible options are not sent. Both sides check
  with `check_options`; the host refuses a start with `invalid-options`, the
  plugin answers `failed` with `invalid-options` when its own check fails.
- **Scope `none`.** For actions that read only the plugin's data folder. The
  user's scene permission is not needed; the host then offers no reads and
  answers every `sceneRead`/`meshRead` with `not-permitted`. `jobDone` may name
  `sceneRevision: null` with any status (`check_job_done_with`).
- **Language.** Blocks are bilingual; `jobDone` texts stay single-language and
  follow `params.locale` (`de` or `en`).
- **Blocks** (step 3): `metrics`, `findings`, `table`, `series`, `text`, and
  `choices` in a choices job. `markers`, `supports`, `holes`, `orientation` and
  `proposal` are specified for later steps and hidden until then, like any
  unknown type. `check_block` checks a block; a broken one is dropped and
  counted, the job goes on.
- **Limits.** Manifest field 256 KiB, 16 groups, 64 actions, 32 options, 32
  choices; one `resultBlock` message 1 MiB, 64 blocks and 8 MiB per job (a
  breach fails the job with `result-too-large` or `too-many-blocks`); see
  `limits` in `actions.rs`.
- **Attachments.** Only `printSettings` (printer and resin as in `sceneRead`),
  only for actions that list it in `accepts`, only after the user's click.
- **To the UI.** `plugin_actions_menu`, `plugin_action_start` and
  `plugin_choices_start` (`src-tauri/src/plugin_read_session.rs`); each shown
  block is one `dragonfruit://plugin-job-block` event before the job result,
  which then carries `blocks: {shown, hidden, invalid}`. Types for the renderer:
  `src/features/plugins/pluginActions.ts`.
- **Shared test data.** `docs/dev/plugins-sdk/fixtures/actions2/` (written by
  `make_fixtures.py`; `index.json` lists each case and its expected answer,
  limits ±1). The SDK, the renderer and a plugin test against the same files.
  `test_host --actions <file>` offers `actions2`, runs `--action <id>` or, with
  `--suite`, every action; `read_plugin` answers the example menu
  `rust/dragonfruit-plugin-sdk/examples/read_plugin_actions.json`. The suite
  fills a required `plugin.list` option without default with the first entry
  of its choices job, skips the action (with the reason) when that list is
  empty, and runs actions with `confirm` only with `--suite-confirm`. Each run
  gets its own emptied `DF_PLUGIN_DATA` (`<work>/testhost-plugin-data`); a
  `--work` inside a RayCraft data folder is refused.

## Errors

```json
{"type":"error","code":"unsupported-protocol","message":"…"}
```

Sent by the plugin, then the process exits non-zero. Codes the SDK emits today:

| Code | When |
| --- | --- |
| `malformed-handshake` | first frame was not a JSON `hello` |
| `unsupported-protocol` | `hello.proto` is not a version this plugin speaks |
| `unexpected-frame` | a second `hello`, or a bulk frame before the handshake completed |
| `malformed-message` | JSON that is not a control message |

Codes the host will emit at the same boundary (designed): `undeclared-capability`
when `ready` claims more than the manifest, and `unknown-message` for a message
the host cannot route.

An unknown message is an error, never a skip: silently ignoring one is how a
plugin and a host end up disagreeing about what a session is doing.

### Preview

Single-image formats answer `preview` with `previewPng` + one bulk PNG frame;
multi-tank containers answer `previewTanks` with `previewTankPngs` carrying
`tanks: [{ tank, bytes }]` followed by one bulk PNG frame per entry (an empty
`tanks` array indicates a blank layer). Older plugins that return
`malformed-message` for `previewTanks` fall back to `preview` as tank `0`.

## The pipe transport

`transport: "pipe"` creates no ring and maps no memory. Each `encodeLayer`
announcement is followed by exactly one bulk frame with the layer bytes; the plugin
reads it before answering, and the host's write blocks when the plugin stops
reading — the pipe is the backpressure, where `shm` uses its slot pool. There is no
slot-free message in pipe mode because there are no slots; `progress` is sent as
usual.

Pick pipe when a package should not map shared memory at all; pick `shm` (the
default) for throughput. Preview PNGs cross as a bulk frame in both transports.

## The ring

When `transport` is `shm`, the host creates a mapping file, passes its path in
the spawn environment, and both sides open the same layout. Constants live in
`rust/dragonfruit-plugin-sdk/src/ring.rs`.

```text
header (4096 bytes)
  0  u32 magic          0x44465247 ("DFRG")
  4  u32 version        1
  8  u32 slotCount
  12 u32 slotBytes
  16 u32 layerCapacity
  20 u32 reserved
  24 u64 seq            bumped by the publisher on every publish
slot headers (64 bytes each)
  0  u32 state          0 free | 1 filled | 2 consuming
  4  u32 kind           1 png | 2 rle | 3 raw mask
  8  u32 layerIndex
  12 u32 bytes
  16 u32 width
  20 u32 height
  24 u64 seq            the header's seq at publish time
payloads (slotBytes each, page aligned)
```

`RingLayout::new(4, 64 * 1024 * 1024)` is the default: four slots of 64 MiB,
which is one 12K raw mask plus headroom. `RingLayout::bytes_needed()` is a
`const fn`, so a plugin can size a buffer at compile time in tests.

### Ownership, and nothing else

| Transition | Who | Call |
| --- | --- | --- |
| `free` → `filled` | publisher | `publish_slot`, after the header and payload are written |
| `filled` → `consuming` | consumer, optional | `claim_slot` |
| `filled`/`consuming` → `free` | consumer | `release_slot` |

- The state store in `publish_slot` is a release store, and **that store is the
  publish**: everything written before it is visible to the consumer.
- The consumer loads `state` (acquire). `filled` or `consuming` means the view is
  readable; `free` means nothing is there yet.
- `claim_slot` is a compare-and-swap, so two consumers racing for one slot cannot
  both win. A consumer that reads in place can skip it and go straight to
  `slot_view`, which is what the encoder example does.
- There is no lock, no queue index, no shared allocator: a slot is owned by
  exactly one side at a time, and `slot_view` refuses a payload longer than the
  slot instead of trusting the header.

Only `state` and `seq` are touched atomically. The mapping must start 8-byte
aligned because the accessors cast it to atomics; a page-aligned `mmap` is what
the host uses, and every SDK entry point rejects a mapping that is not aligned
with `RingError::Misaligned` rather than invoking undefined behaviour.

## What the transport costs

Measured on a 3000-layer job with ~100 KiB of runs per layer:

| Path | Per layer |
| --- | --- |
| host marshals the engine's runs to wire bytes (`write_runs`) | ~6 µs |
| ring slot publish (one copy into the mapping) | ~2 µs |
| pipe (one bulk frame per layer, written and read) | ~18 µs |
| plugin walks the runs (`Runs`) | ~29 µs |

The transport is the smallest line. Pick it for the licence boundary, not for
throughput: both ship, `shm` is the default, and a raw mask layer would
be the only payload where the difference is material.

## Versioning rules

- Adding a message type is a **minor** change: an older peer answers
  `unknown-message`, which is a clean failure.
- Changing a field's meaning, removing a field, or changing who owns a buffer is
  a **major** change and a new `PROTOCOL_VERSION`.
- Fields a reader does not recognise are ignored, not rejected.
- The host refuses a package built against a protocol it does not know at import
  time, so the failure is visible before anything runs.

## Debugging

The host logs the spawn command line, the negotiated transport and every
non-2xx result. On the plugin side, write diagnostics to stderr — the host
captures it into the app log — and never to stdout, which is the control
channel.
