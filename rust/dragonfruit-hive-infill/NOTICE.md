# dragonfruit-hive-infill: Herkunft, Lizenz, Änderungen

Lizenz dieses Crates: **AGPL-3.0-only** (Text in `LICENSE`, unverändert aus Encrust übernommen).
Das MIT-Crate `dragonfruit-mesh-repair` hängt nicht von diesem Crate ab; nur die AGPL-lizenzierte App
(`src-tauri`) benutzt es.

## Übernommener Code
- Quelle: Encrust, https://github.com/vvvlladimir/Encrust,
  Commit `d50c72f43e86a0a10bd573ddc94021037817dbc3` (v0.11.0).
- Urheber: „Encrust contributors“ (Encrust `Cargo.toml`, `authors`). Lizenz: AGPL-3.0-only (Encrust `Cargo.toml`, README).
- Dateien:
  - `crates/core-volume/src/infill.rs`: `InfillSettings` (Standard: Zelle 8 mm, Dichte 0,25), `wall_mm`, `opening_mm`,
    `hole_mm`, `wall_share`, die Umrechnung von Wandstärke in Dichte aus `StoredInfill`, `Rows`,
    `HOLE_SHARE`/`FIRST_ROW_SHARE`/`ROW_SPACING_SHARE`, `ROUND_TOLERANCE_MM`, `Bar`
  - `crates/core-volume/src/infill/hive.rs`: `HiveCells::new`, `centres`, `shapes`, `NORMALS`
  - `crates/core-geometry/src/primitives.rs`: `prism`/`extrude` (nur Fächer für konvexe Umrisse), `cylinder`/`revolve`
    (zwei Ringe), `segments_for`
  - Verfahren aus `crates/core-volume/src/infill/carve.rs` `carved_whole`: Wände = Hohlraum − Zellen − jede Lochgruppe

## Änderungen (gekennzeichnet nach AGPL-3.0 §5a)
- 2026-12-24, Hellraicer_Slicer-Agent R7-2:
  - Auf DragonFruit-Typen umgestellt (`IndexedMesh`, f32), eigener `Vec2`, nur das Muster Hive.
  - CSG über `manifold-csg` statt Encrust `core-csg`, ohne Halbierung in 16 Teile und ohne Abstandsfeld-Rückfall.
  - Nicht aus Encrust, sondern eigener Code (`carve.rs`): Freiräume vor Ablauflöchern (keine Zellwand
    davor), Auffüllen abgetrennter Taschen (Encrust meldet sie nur), Ergebnis = Außenkörper − behaltener Hohlraum.
  - `HiveCells::distance` (Feldweg) nicht übernommen.
- 2026-12-25, Hellraicer_Slicer-Agent R7-2:
  - `hive.rs`: `shapes_where` (Filter für Querlöcher); `carve.rs` lässt Querlöcher weg, die einem Freiraum näher als
    Radius + Radius + 0,5 mm kommen.
  - Eigener Code `pockets.rs` (nicht aus Encrust): `close_raster_pockets` (im 0,1-mm-Raster nicht mit außen verbundenen
    Hohlraum samt 1 Voxel füllen) und `keep_main_body` (lose Splitter und geschlossene Schalen entfernen).
  - Eigener Code `span.rs` (nicht aus Encrust): `measure_ceilings` misst je Schicht die freitragende Deckenspannweite
    und die Grundfläche der Decken über einem Grenzwert; `HiveOptions.region` beschränkt die Zellwände darauf.
- 2026-12-25, Hellraicer_Slicer-Agent R8-2:
  - Eigener Code `stage.rs` (nicht aus Encrust): `hive_stage`, der Hive-Schritt der App (Druckrichtung, Hive nur bei
    einer Deckenspannweite über der Zellgröße, Freiräume vor den Löchern, Stanzen, Aufräumen; gesperrt bei offener
    Fläche und im Modus Infill). RayCraft-Standard: Zelle 12 mm, Wand 0,8 mm. Encrusts Standard in `hive.rs` bleibt.
  - Die Versuche `blunt_wedges` und `fill_layer_slivers` aus R7-2 sind nicht übernommen.
  - Eigener Code `carve.rs` `arch_meets_ceiling` (v2): ein Querloch entfällt, wenn die Decke seinen Bogen schneidet oder
    weniger als 1 mm darüber liegt. Nach Encrusts Grundsatz „jedes Loch ist ein Bogen, kein Schlitz“, auf die Decke übertragen.
  - Eigener Code (Einbau R8-2): `stage.rs` `hive_after_hollow` (gemeinsamer Hive-Schritt für App und Programm) und das
    Programm `raycraft-hive` (`src/bin/raycraft_hive.rs`): Aushöhlen wie die App (staged_ops) plus Hive, ohne Fenster.
- 2026-12-26, Hellraicer_Slicer-Agent R8-6 (Runde 4):
  - `carve.rs` `apply_hive_cut` und `stage.rs` `punch_cutters`: die Ablauflöcher werden im selben Manifold-Lauf wie
    der Hive geschnitten (Zylinder wie mesh-repair `punch_cylinders`); `pockets.rs` `finish_open_body` schließt
    Taschen und behält den Hauptkörper dort. Grund: das float32-Netz erneut einzulesen ergab Haarspalten (Taschen).
