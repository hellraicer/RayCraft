# Lesevertrag v1 und Test-Host – Anleitung für Plugin-Entwickler

Stand 28.12.2026, RayCraft 0.4.0-beta.10 (Schritt 1). Vertrag: `uebergabe/20_lesevertrag_v1.md`
(+ `AI_PLUGIN_INTEGRATION.md` §3, wo 20 nichts sagt). Rust-Typen: `src/read.rs`, `src/link.rs`.

## Vertragsstand
- **proto 3** = Aufträge + Lesen. Das SDK spricht 2 und 3 (`MIN_PROTOCOL_VERSION`..`PROTOCOL_VERSION`);
  RayCraft schickt im `hello` das `proto` aus dem Manifest. proto-2-Sitzungen bleiben byte-gleich (nie `features`).
- Ablauf: `hello{proto:3, features:["sceneRead"]}` → `ready` → `job{id, jobId, kind:"analyze", params}` →
  Plugin `sceneRead`/`meshRead` (nur im Auftrag, nur **eine** offene Anfrage) → `sceneReadResult` /
  `meshReadResult` + `chunkCount` Bulk-Frames / `readError` → `progress{id,done,total}` → **genau ein** `jobDone`.
  Abbruch: `jobCancel{id}` → `jobCancelled{id}` innerhalb 2 s.
- **beta.10 liefert nur `sceneRead`** (`hostApi` 1). `meshRead` (`hostApi` 2) kommt mit beta.12; der Test-Host
  kann es schon (`--mesh-read`). Ohne Netze: `jobDone` `partial` + Warnung `geometry-unavailable`.
- Netzkopf wie RayCraft (SDK `read::mesh_read_header`): **ohne `transform`** (optional, RayCraft sendet es nicht).
  Positionen im Modellraum (mm); Lage = `transform.modelToWorld` des Szenenmodells. Die Testdaten in
  `examples/read_data` sind genau das, was der Host sendet; Tests in SDK, `src-tauri` (`plugin_mesh_read`) und
  `sceneReadSnapshot.test.ts` vergleichen Host-Ausgabe und Testdaten (Netzkopf, Szene).
- Anlage `printSettings` (`actions::print_settings_attachment`): `printer` und `resin` der Szene, sonst nichts.
  RayCraft hängt sie nur an, wenn der Nutzer sie im Formular ankreuzt; die Suite startet solche Aktionen
  einmal ohne und einmal mit Anlage.
- Grenzen: Anfrage ≤ 64 KiB, Antwortkopf ≤ 1 MiB, Chunk ≤ 67 108 863 B, Netz ≤ 2 GiB, `jobDone` ≤ 64 KiB,
  `title` ≤ 120, `message` ≤ 2000 Zeichen, ≤ 50 Warnungen. Fristen: sceneRead 15 s, meshRead 300 s, Auftrag 30 min.
- Frames: `u32 LE Länge (inkl. Art-Byte) | u8 Art (0 JSON, 1 Bulk) | Nutzdaten`, höchstens 64 MiB inkl. Art-Byte.
- Unbekannte Felder ignorieren. Fehlercodes: 9 Lesecodes (`read::codes`) unverändert in `jobDone.code`,
  eigene: `unsupported-scope`, `no-models`, `analysis-failed`.

## Aktionsvertrag v2 (`actions2`, Schritt 3 des AI-Reiters)
Vertrag: `uebergabe/25_vertrag_v2_ai_reiter.md` (v2.0), englisch in `docs/dev/plugins-sdk/protocol.md` („Actions“).
- Manifest-Feld `actions` (Menü, Optionen); `proto`, Fähigkeiten, `hostApi` bleiben. Host bietet `actions2` an,
  nur dann kommen `kind:"action"`/`"choices"` und darf das Plugin `resultBlock` senden. Ohne `actions2`: v1 unverändert.
- SDK: `src/actions.rs` (`parse_menu`, `check_options`, `check_block`, `BlockBudget`, `limits`, `codes`),
  `HostLink::send_block`, `JobRequest::action/options/locale/attachments/sceneless`, `JobScope::NoScene`.
- Test-Host: `--actions <datei> [--action <id> --options <json> --locale de] [--choices <aktion>:<option>]`,
  mit `--suite` alle Aktionen. Referenz: `read_plugin` + `examples/read_plugin_actions.json`.
  In der Suite: Pflichtoption mit Quelle `plugin.list` ohne Vorgabe → erst ein `choices`-Auftrag, der erste
  Eintrag wird eingesetzt; leere Liste → Aktion „übersprungen“ mit Grund (kein Fehler). Aktionen mit `confirm`
  laufen nur mit `--suite-confirm`, sonst „übersprungen“. `read_plugin --empty-lists` liefert leere Listen.
- Plugin-Daten: jeder Lauf bekommt ein eigenes, vorher geleertes `DF_PLUGIN_DATA` = `<work>/testhost-plugin-data`
  (in der Suite je Störfall und je Aktion ein Unterordner). Der Test-Host leert nur Ordner mit seiner Markierung
  `.raycraft-testhost`, lehnt fremde nicht leere `--work`-Ordner ab und jeden Ordner innerhalb eines
  RayCraft-Datenordners (`plugins-sideloaded` daneben) – echte Plugin-Daten werden nie benutzt.
- Gemeinsame Testdaten: `docs/dev/plugins-sdk/fixtures/actions2/index.json` (in der Kopie: `fixtures/actions2/`).

## Mit SDK
```rust
impl PluginCapabilities for MeinPlugin {
    fn job(&self, job: &JobRequest, link: &mut HostLink<'_>) -> JobOutcome { /* link.scene_read(), link.progress(), link.is_cancelled() */ }
}
fn main() -> std::io::Result<()> { dragonfruit_plugin_sdk::serve_stdio(&MeinPlugin, &MeinPlugin, None) }
```
`serve_stdio` liest auf eigenem Thread: `is_cancelled()` sieht den Abbruch jederzeit. Das SDK prüft Chunks
(SHA-256), Indizes und korrigiert ein `jobDone` außerhalb der Grenzen (Hinweis auf stderr).
Vorlage: `examples/read_plugin.rs`. Eigener Code mit vollständigem `match` auf `HostMessage`, `PluginMessage`
oder `Capability` muss einmal angepasst werden (neue Varianten); fertige Pakete nicht.

## Ohne SDK (eigene Brücke)
Der Test-Host startet **jede** EXE und spricht nur rohe Frames. Er prüft die Leitung, nicht Rust-Typen.

## Bauen und Testen
```text
cd rust/dragonfruit-plugin-sdk
cargo test --offline --locked                     # SDK allein, ohne Repo baubar (nur serde/serde_json)
cargo build --offline --locked --examples
target/debug/examples/test_host --plugin <deine.exe>                 # Normalfall wie beta.10
target/debug/examples/test_host --plugin <deine.exe> --suite         # alle Störfälle
target/debug/examples/test_host --plugin <deine.exe> --mesh-read --suite   # wie beta.12, plus Zusatzlauf `none +transform`
target/debug/examples/test_host --plugin <deine.exe> --mesh-read --mesh-transform   # Netzkopf MIT optionalem `transform`
target/debug/examples/test_host --plugin <deine.exe> --actions <menü.json> --action <id> --print-settings   # Anlage printSettings
target/debug/examples/test_host --plugin target/debug/examples/read_plugin.exe --expect examples/read_data/expected_values.json
```
Weitere Schalter: `--fault <fall>`, `--scope all|plates:p-1,p-2|models:m-0001-box|<sonst>`, `--include-hidden`,
`--proto 2|3|4`, `--expect-outcome <ergebnis>`, `--job-timeout-s N` (Standard 1800), `--handshake-timeout-s N`
(10), `--ui-delay-ms N` (15000), `--data <ordner>`, `--work <ordner>`, `-- <Argumente fürs Plugin>`.
Exit-Code: 0 bestanden, 1 nicht bestanden, 2 Aufruf-/Startfehler.

| Fall | Test-Host tut | Erwartet |
|---|---|---|
| `none` | spielt Szene (und Netze) vor | `jobDone` nach Vertrag |
| `permission-off` / `no-scene` / `ui-timeout` / `contract-v2` | `readError` not-permitted / no-scene / internal (nach Frist) / unsupported-contract-version | `failed`, Code unverändert, `sceneRevision` null |
| `scene-changed` | nach erstem Lesen rev 43; meshRead → `stale-revision` | Szene neu lesen; ohne Netze meldet der Host „veraltet“ |
| `cancel` / `cancel-after-read` | `jobCancel` bei offener Anfrage / nach erstem progress | `jobCancelled` ≤ 2 s |
| `proto4` / `proto2` | hello mit proto 4 / proto 2 | `error unsupported-protocol` / nur `ready`, keine Anfragen |
Immer geprüft: zweite offene Anfrage, Anfrage außerhalb des Auftrags, doppeltes `jobDone`, `jobDone`-Felder,
`ready` (sceneRead genannt, meshRead nur mit `--mesh-read`), Absturz, Hänger, kein Lesen von stdin, Restprozess.
Ergebnisse: `done`, `cancelled`, `refused-protocol`, `ready-ok`, `crash`, `timeout`, `violation`.

**Werte (`--expect`):** Test-Host-Konvention, kein Vertrag: Das Plugin legt
`DF_PLUGIN_DATA/results/<resultId>.json` mit `{"models": {"<modelId>": {…}}}` ab; gleichnamige Felder werden mit
`expected_values.json` verglichen (Toleranz 1e-4).

## Beispieldaten `examples/read_data/` (korrigiert nach Vertrag 20)
4 Modelle auf 2 Platten (p-2 um 150 mm versetzt): geschlossener Quader (gedreht, skaliert), offener Würfel
(2 Chunks bei 128 B, `unbakedModifiers`), gespiegelter Quader (`vertexCount` null), ausgeblendeter Tetraeder
(`geometryReduced`, eigenes Harz). Neu erzeugen: `python -I make_read_data.py`.

## Paket
`cargo run --example pack -- ... --proto 3 --scene-read` (Standard `--proto 2`; `--scene-read`/`--mesh-read`
ohne `--proto 3` wird abgelehnt; `hostApi` automatisch 1 bzw. 2). Prüfen: `cargo run --example inspect -- <paket> --host-api 1`.
Das Paket-Crate baut offline nur mit der `Cargo.lock` aus `src-tauri` (Kopie).
