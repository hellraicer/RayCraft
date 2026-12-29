<div align="center">

<img src="public/raycraft_assets/branding/raycraft_startbild.png" alt="RayCraft – Open-Source-Resin-Slicer" width="100%" />

# RayCraft

**Slicer für Resin-3D-Drucker unter Windows: Modelle vorbereiten, Stützen setzen und Druckdateien für Elegoo-, Anycubic- und NanoDLP-Drucker erzeugen.**

<p>
  <a href="https://github.com/hellraicer/RayCraft/releases/latest"><img src="https://img.shields.io/github/v/release/hellraicer/RayCraft?include_prereleases&style=flat-square&label=Release&color=7C3AED" alt="Neuestes Release" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/Lizenz-AGPL--3.0-0E7490?style=flat-square" alt="Lizenz: AGPL-3.0" /></a>
  <img src="https://img.shields.io/badge/Plattform-Windows%2010%2F11%20x64-334155?style=flat-square&logo=windows&logoColor=white" alt="Plattform: Windows 10/11 x64" />
  <a href="https://github.com/hellraicer/RayCraft/releases"><img src="https://img.shields.io/github/downloads/hellraicer/RayCraft/total?style=flat-square&label=Downloads&color=5B21B6" alt="Downloads" /></a>
</p>

<p>
  <a href="https://github.com/hellraicer/RayCraft/releases/latest"><img src="https://img.shields.io/badge/Download-Neuestes%20Release-7C3AED?style=for-the-badge&logo=github&logoColor=white" alt="Neuestes Release herunterladen" /></a>
  <a href="https://hellraicer.github.io/RayCraft/"><img src="https://img.shields.io/badge/Webseite-hellraicer.github.io-0E7490?style=for-the-badge&logo=googlechrome&logoColor=white" alt="RayCraft-Webseite" /></a>
  <a href="README.md"><img src="https://img.shields.io/badge/Language-English-334155?style=for-the-badge" alt="English version" /></a>
</p>

<p>
  <a href="#bilder"><img src="https://img.shields.io/badge/Bilder-5B21B6?style=for-the-badge" alt="Bilder" /></a>
  <a href="#funktionen"><img src="https://img.shields.io/badge/Funktionen-5B21B6?style=for-the-badge" alt="Funktionen" /></a>
  <a href="#drucker-und-formate"><img src="https://img.shields.io/badge/Drucker%20%26%20Formate-5B21B6?style=for-the-badge" alt="Drucker und Formate" /></a>
  <a href="#installation"><img src="https://img.shields.io/badge/Installation-5B21B6?style=for-the-badge" alt="Installation" /></a>
  <a href="#update"><img src="https://img.shields.io/badge/Update-5B21B6?style=for-the-badge" alt="Update" /></a>
  <a href="#neu-in-040-beta13"><img src="https://img.shields.io/badge/Neu%20in%20beta.13-7C3AED?style=for-the-badge" alt="Neu in beta.13" /></a>
  <a href="#api-mcp-und-plugins"><img src="https://img.shields.io/badge/API%20%C2%B7%20MCP%20%C2%B7%20Plugins-5B21B6?style=for-the-badge" alt="API, MCP und Plugins" /></a>
</p>

<p>
  <a href="https://github.com/hellraicer/RayCraft/issues/new/choose"><img src="https://img.shields.io/badge/Fehler%20melden-BE185D?style=for-the-badge&logo=github&logoColor=white" alt="Fehler melden" /></a>
  <a href="#mitmachen"><img src="https://img.shields.io/badge/Mitmachen-0E7490?style=for-the-badge" alt="Mitmachen" /></a>
  <a href="#lizenz-und-herkunft"><img src="https://img.shields.io/badge/Lizenz-334155?style=for-the-badge" alt="Lizenz und Herkunft" /></a>
</p>

<p>
  <a href="https://discord.gg/QvQESnprV"><img src="https://img.shields.io/badge/Discord-News-5865F2?style=for-the-badge&logo=discord&logoColor=white" alt="Discord: News" /></a>
  <a href="https://discord.gg/ZUp783sB3"><img src="https://img.shields.io/badge/Discord-General-5865F2?style=for-the-badge&logo=discord&logoColor=white" alt="Discord: General" /></a>
  <a href="https://discord.gg/KUAX4QYZC"><img src="https://img.shields.io/badge/Discord-Bug%20report-5865F2?style=for-the-badge&logo=discord&logoColor=white" alt="Discord: Bug report" /></a>
  <a href="https://discord.gg/JJ3pHgDyQ"><img src="https://img.shields.io/badge/Discord-Feedback-5865F2?style=for-the-badge&logo=discord&logoColor=white" alt="Discord: Feedback" /></a>
</p>

[English](README.md) · **Deutsch**

</div>

> **Beta:** Version `0.4.0-beta.14`. Die Änderungen (GOO/CTB-Export, Maß- und Fußausgleich, Hive-Infill)
> sind mit Tests und Dateivergleichen geprüft, aber **noch nicht im echten Druck erprobt**. Bitte zuerst mit
> einem Testteil drucken.

RayCraft ist eine geänderte Fassung eines anderen Open-Source-Slicers und **nicht** das Original; es wird von dessen
Autoren weder herausgegeben noch unterstützt (Einzelheiten: [Lizenz und Herkunft](#lizenz-und-herkunft)). Fragen und
Fehler zu RayCraft bitte nur hier melden: <https://github.com/hellraicer/RayCraft/issues>.

## Warum RayCraft
- Export-Korrekturen und zusätzliche Formate für verbreitete Resin-Drucker (CTB, GOO, Anycubic AFF/AZF, NanoDLP, LUMEN).
- Maß- und Fußausgleich, Hive-Infill (standardmäßig aus).
- Läuft als eigene App neben einer vorhandenen Installation des Originals; Updates nur nach Zustimmung.
- Ehrlicher Stand: was am Gerät erprobt ist und was nicht, steht unter [Drucker und Formate](#drucker-und-formate).

## Bilder

<p align="center">
  <a href="docs/images/readme/main_de.png"><img src="docs/images/readme/main_de.png" width="100%" alt="RayCraft-Hauptfenster" /></a>
</p>

<table>
  <tr>
    <td align="center" width="50%"><a href="docs/images/readme/supports_de.png"><img src="docs/images/readme/supports_de.png" width="440" alt="Stützenbearbeitung in RayCraft" /></a><br /><sub>Stützen</sub></td>
    <td align="center" width="50%"><a href="docs/images/readme/preview_de.png"><img src="docs/images/readme/preview_de.png" width="440" alt="Schichtvorschau in RayCraft" /></a><br /><sub>Schichtvorschau</sub></td>
  </tr>
  <tr>
    <td align="center" width="50%"><a href="docs/images/readme/printers_de.png"><img src="docs/images/readme/printers_de.png" width="440" alt="Druckerbibliothek in RayCraft" /></a><br /><sub>Druckerbibliothek</sub></td>
    <td align="center" width="50%"><a href="docs/images/readme/material_de.png"><img src="docs/images/readme/material_de.png" width="440" alt="Materialprofil in RayCraft" /></a><br /><sub>Materialprofil</sub></td>
  </tr>
</table>

## Funktionen

| Bereich | Was RayCraft macht |
|---|---|
| Import | Meshes `.stl`, `.obj`, `.3mf`; Szenen `.voxl` |
| Export | CTB, GOO (V1.2, V3.0, V5.1), Anycubic AFF/AZF, NanoDLP, LUMEN (experimentell) – siehe [Tabelle](#drucker-und-formate) |
| Genauigkeit | Maßausgleich, Elefantenfuß-/Erosionsausgleich |
| Füllung | Hive-Infill (aus Encrust, standardmäßig aus) |
| Kantenglättung | „Balanced“ ohne Z-Unschärfe bei feinen Displays (Pixelkante ≤ 20 µm) |
| Netzwerk | Upload an SDCP-Drucker mit MD5-Prüfung und Bestätigung über die Dateiliste des Druckers vor dem Druckstart |
| Oberfläche | Oberflächengröße 80–200 % (*Einstellungen → Allgemein*); deutsche und englische Texte (die Hauptansicht ist noch teils englisch) |
| Eigene App | App-Kennung `io.github.hellraicer.raycraft`: eigener Daten-/Einstellungsordner und eigener Eintrag unter „Apps & Features“ |
| Updates | Eigene signierte Updates von `github.com/hellraicer/RayCraft`, installiert erst nach Bestätigung eines Dialogs |
| Szenen | `.voxl` im selben Format wie das Original – siehe VOXL-Kompatibilität unten |
| AI Analyse | Eigener Reiter neben *Drucken* (ab beta.14): Menü, Optionen und Ergebnisse eines installierten Analyse-Plug-ins; nur Anzeige |
| Plugins | Eigener Datenordner je Plugin; wahlweise Lesezugriff auf Szene und Modell-Meshes, standardmäßig aus |
| Automatisierung | MCP-Server und lokale HTTP-API ohne Fenster – siehe [API, MCP und Plugins](#api-mcp-und-plugins) |
| Fehlerberichte | Protokoll mit Fehlerbericht (*Einstellungen → Protokoll*), nur als lokale Datei gespeichert, nichts wird gesendet |

## Drucker und Formate
Ermittelt aus den Druckerprofilen im Repository (`plugins/elegoo/printers/`, `plugins/anycubic/printers/`,
`plugins/athena/printers/`). **Stand** bedeutet: *am Gerät getestet* = an einem echten Drucker ausprobiert;
*ungetestet* = nur Tests und Dateivergleiche; *experimentell* = Format noch in Erprobung.

| Hersteller | Drucker | Formate (Profile) | Netzwerk | Stand |
|---|---|---|---|---|
| ELEGOO | Saturn 4 Ultra 16K | CTB, GOO V3.0, LUMEN | SDCP | Netzwerk-Upload **am Gerät getestet** (GOO V3.0 wird angenommen); ein fertiger Druck mit dieser Version steht noch aus. LUMEN: experimentell |
| ELEGOO | Saturn 4 Ultra | CTB, GOO V3.0, LUMEN | SDCP | ungetestet; LUMEN experimentell |
| ELEGOO | Saturn 3 Ultra | CTB, GOO V3.0, LUMEN | SDCP | ungetestet; LUMEN experimentell |
| ELEGOO | Mars 5 Ultra | CTB, GOO V3.0, LUMEN | SDCP | ungetestet; LUMEN experimentell |
| ELEGOO | Mars 4 Ultra | CTB | SDCP | ungetestet |
| ELEGOO | Saturn 4, Mars 5 | GOO V1.2, GOO V3.0, LUMEN | – | ungetestet; LUMEN experimentell |
| ELEGOO | Mars 4, Mars 4 DLP, Mars 4 Max | GOO V1.2 | – | ungetestet |
| ELEGOO | Saturn 3, Saturn 2, Saturn 2 14K, Mars 3, Mars 3 Pro | CTB (v5, verschlüsselt) | – | ungetestet |
| ELEGOO | Mars 2, Mars 2 Pro | CTB v2 | – | ungetestet |
| ELEGOO | Jupiter, Jupiter SE | CTB v5 | – | ungetestet |
| ELEGOO | Jupiter 2 | GOO V5.1 | – | ungetestet |
| Anycubic | Photon Mono M7, M7 Pro, M7 Max, Mono 4 Ultra, P1, P1 Max | AZF | – | ungetestet |
| Anycubic | Photon Mono, Mono SE, Mono SQ, Mono 2, Mono 4, Mono 4K, Mono M5, M5s, M5s Pro, Mono X, X2, X 6K / M3 Plus, X 6Ks, M3, M3 Max, M3 Premium, D2, Ultra, X, S, Zero | AFF | – | ungetestet |
| Concepts3D | Athena 8K, Athena 12K, Athena II 12K, Athena II 16K (8-bit, 3-bit) | NanoDLP | NanoDLP | ungetestet |
| Open Resin Alliance | Athena II 16K | LUMEN | Odyssey | ungetestet; LUMEN experimentell |

Drucker- und Herstellernamen dienen nur der Beschreibung der Kompatibilität.

<details>
<summary><b>VOXL-Kompatibilität</b></summary>

### VOXL-Kompatibilität
RayCraft liest und schreibt `.voxl`-Szenen im **selben Format** wie das Original (MIME
`application/vnd.dragonfruit.voxl+json` unverändert). Szenen öffnen sich in beide Richtungen; Einstellungen, die nur
RayCraft kennt (z. B. Fußausgleich, Hive), kennt das Original nicht und ignoriert sie voraussichtlich (nicht getestet).
Der Installer übernimmt die `.voxl`-Zuordnung und gibt sie bei der Deinstallation an das vorherige Programm zurück.

</details>

## Installation
1. Installer `RayCraft_<version>_x64-setup.exe` aus dem [neuesten Release](https://github.com/hellraicer/RayCraft/releases/latest) herunterladen.
2. Der Installer ist **nicht signiert** (kein Code-Signing-Zertifikat). Windows SmartScreen zeigt deshalb
   „Der Computer wurde durch Windows geschützt“. Prüfe die SHA-256-Prüfsumme aus dem Release-Text
   (`Get-FileHash .\RayCraft_<version>_x64-setup.exe`).
3. Dann „Weitere Informationen → Trotzdem ausführen“ wählen.

Der Installer ist auf deutschem Windows deutsch, sonst englisch. Ist RayCraft schon installiert, empfiehlt er das
Darüberinstallieren (Einstellungen und Daten bleiben).

## Update
Updates kommen aus RayCraft heraus, nur nach Zustimmung. Ab `0.4.0-beta.3` zeigt ein solches Update nur den
Fortschritt und startet RayCraft danach neu; ein Update von einer älteren Version zeigt noch alle Installer-Seiten
(einfach mit „Weiter“ durchgehen). Alternativ das neue Setup über die alte Version installieren.

<details>
<summary>Bisheriger Update-Test</summary>

Das Update von beta.3 auf beta.4 aus der App heraus wurde einmal ausprobiert und lief durch (27.12.2026); welche
Seiten erschienen und ob RayCraft selbst neu startete, wurde nicht festgehalten.

</details>

## Neu in 0.4.0-beta.14
- Neuer Reiter *AI Analyse* neben *Drucken*: links das Menü des Plug-ins, rechts Optionen und Ergebnisse
  (Kacheln, Befunde, Tabellen, Kurven). RayCraft zeigt die Ergebnisse nur an; an der Szene ändert sich nichts.
- Druckeinstellungen lassen sich freiwillig ans Plug-in anhängen; vorher sehen Sie, was gesendet wird. Plug-ins ohne Menü funktionieren wie bisher.
- Mehr deutsche Übersetzungen. Für Entwickler: Plug-in-Vertrag v2, SDK und Test-Host.
- Der Reiter braucht ein installiertes Plug-in; das passende RayCraft AI Plug-in mit dem neuen Menü erscheint getrennt.
  3D-Vorschau und Übernehmen der Ergebnisse in die Szene kommen später.
- **Bekannt:** Die in der App angezeigte Druckzeit wird aus Standardwerten gerechnet und kann von der Zeit auf dem Drucker abweichen.

## Neu in 0.4.0-beta.13
- LUMEN und Anycubic sind jetzt normale Ordner im Repository (Herkunft und Lizenz bleiben, siehe `plugins/lumen/ORIGIN.md`,
  `plugins/anycubic/ORIGIN.md` und `NOTICE.md`; Hinweis für bestehende Klone in `docs/dev/contributing.md`).
- CTB: die in der Datei gespeicherte Druckzeit wird jetzt richtig berechnet (die Zeit in der App ist eine eigene
  Schätzung); Volumen, Gewicht und Kosten werden als 0 statt mit falschen Werten geschrieben; die Bewegung ist unverändert.
- LUMEN: der Rückzug entspricht jetzt dem Hub (vorher zu kurz); das Format ist unverändert.
- Anycubic (AFF): Druckzeit korrigiert.
- NanoDLP: nur Tests, keine Verhaltensänderung.
- **Nicht am Gerät getestet: Anycubic, NanoDLP, LUMEN.** Bekannt: bei Druckern mit kippender Wanne ist die CTB-Druckzeit
  weiter zu kurz (die Kippzeit fehlt).

<details>
<summary><b>Frühere Versionen (beta.7 – beta.12)</b></summary>

- **`0.4.0-beta.12`:** Plugins können mit eigener Erlaubnis auch die Modell-Meshes der Szene lesen (Schalter je Plugin
  „Darf Modell-Meshes lesen“ unter *Einstellungen → Plugins*, **standardmäßig aus**, nur zusammen mit „Darf die Szene
  lesen“; Plugin-Schnittstelle `hostApi` 2). Plugins laufen mit deinen Benutzerrechten; der Schalter ist **keine
  Sandbox**. Slicing und Druckdateien sind unverändert.
- **`0.4.0-beta.11`:** Jupiter 2 (GOO V5.1) zieht jetzt fast den ganzen Hub zurück (wie CHITUBOX); neue Profile
  „Saturn 4 · GOO V3.0“ und „Mars 5 · GOO V3.0“ neben den unveränderten V1.2-Profilen; genauere Druckzeit in der
  GOO-Datei bei zweistufiger Bewegung (noch etwa 6–13 % unter CHITUBOX); beim Import und Entfernen von Plugins wird die
  Szene vor dem Neuladen gesichert und danach zur Wiederherstellung angeboten (sonst fragt RayCraft vorher); Hinweis,
  wenn sehr große STL-Dateien verkleinert geladen werden; mehr deutsche Texte (z. B. das Profilfenster), die
  Hauptansicht ist noch englisch. Jupiter 2 und beide V3.0-Profile sind **an keinem Gerät getestet**; beim Mars 5
  „Retract Distance 2“ von Hand auf 2,0 mm stellen.
- **`0.4.0-beta.10`:** ein installiertes Plugin kann auf Anfrage die Szene lesen (Modelle, Platzierung, Drucker- und
  Resinwerte; noch keine Meshes). Das ist **standardmäßig aus** und wird je Plugin unter *Einstellungen → Plugins*
  eingeschaltet. Plugin-Analyse Fortschritt und Abbrechen.„Plugin-Analyse“ Fortschritt und Abbrechen. Plugins
  laufen **nicht in einer Sandbox**: nur vertrauenswürdige Plugins installieren. Slicing und Dateiformate sind unverändert.
- **`0.4.0-beta.9`:** Plugins bekommen einen eigenen Datenordner, der Plugin-Updates übersteht (beim Entfernen fragt
  RayCraft, ob die Daten bleiben oder gelöscht werden); Nachfrage beim Import einer älteren Plugin-Version; Plugins,
  die RayCraft nicht starten kann, bleiben mit Grund in der Liste; strengere Prüfung der Plugin-Kennung; Korrektur:
  einige Dialoge zeigten Codes statt Text (schon in beta.8), die Plugin-Dialoge sind ins Deutsche übersetzt. Slicing und
  Dateiformate sind unverändert; GOO V3.0 und der neue Druckstart sind weiterhin nicht in einem fertigen Druck am Gerät
  erprobt.
- **`0.4.0-beta.8`:** zusätzliche Elegoo-Profile (**GOO V3.0** für Saturn 3 Ultra, Saturn 4 Ultra und Mars 5 Ultra;
  **LUMEN** „· LUMEN (experimentell)“, ohne Netzwerk-Upload, für Saturn 4 Ultra 16K, Saturn 4 Ultra, Saturn 4, Saturn 3
  Ultra, Mars 5 und Mars 5 Ultra); Mars 5 (GOO) Bauhöhe 150 statt 165 mm; der GOO-V1.2-Rückzug fährt jetzt den ganzen
  Hub (Saturn 4, Mars 5, Mars 4, Mars 4 DLP, Mars 4 Max) mit neuem Feld „Retract Distance 2“; Kantenglättung „Balanced“
  ohne Z-Unschärfe bei feinen Displays (Pixelkante ≤ 20 µm); Korrektur beim Zurückschalten des Ausgabeformats;
  Resin-Import behält Bodentoleranz, Verjüngung, Fußausgleich und Farbe; schnellerer Druckstart (SDCP), Befehl genau
  einmal gesendet. Der neue Druckstart ist nur gegen einen simulierten Drucker getestet.
- **`0.4.0-beta.7`:** Oberflächengröße 80–200 % (*Einstellungen → Allgemein*), Netzwerk-Upload an SDCP-Drucker mit
  MD5-Prüfung und Bestätigung über die Dateiliste des Druckers vor dem Druckstart; GOO-Dateien nennen RayCraft als
  erzeugendes Programm.

Alle Änderungen: `git log 968a73d9..HEAD`; Einzelheiten: Release-Texte.

</details>

## Bekannte Einschränkungen
- Mit dieser Version ist noch kein Druck am Gerät fertig gedruckt; bitte mit einem Testteil beginnen.
- Der SDCP-Netzwerk-Upload ist nur am Saturn 4 Ultra 16K getestet; andere SDCP-Drucker sind ungetestet. Der neue
  Druckstart (seit beta.8) ist nur simuliert getestet, nicht am Drucker.
- Jupiter 2, die V3.0-Profile, LUMEN, Anycubic (AFF/AZF) und NanoDLP sind am Gerät ungetestet.
- Bei Druckern mit kippender Wanne ist die in der CTB-Datei gespeicherte Druckzeit weiter zu kurz (die Kippzeit fehlt).
- Eine gleichnamige ältere Datei auf dem Drucker gilt als Upload-Bestätigung.
- Das automatische Entfernen privater Daten (Pfade, Adressen, Namen) im Protokoll und im Fehlerbericht ist nicht
  vollständig – die Datei vor dem Weitergeben ansehen.
- Plugins laufen **nicht in einer Sandbox** und haben deine Benutzerrechte: nur vertrauenswürdige Plugins installieren.

<details>
<summary>Hinweise zum Installer</summary>

- Bei der Installation von Hand reagiert „Weiter“ vereinzelt nicht auf den ersten Klick (dann noch einmal klicken).
- Bis `0.4.0-beta.3` blieb nach der Deinstallation ein leerer Registry-Schlüssel der Dateizuordnung (`VoxlFile`)
  zurück; ab `0.4.0-beta.4` räumt der Installer ihn mit auf (auf einem echten Windows-System geprüft).

</details>

## API, MCP und Plugins

### MCP-Server und lokale HTTP-API (ohne Fenster)
Der Windows-Installer bringt einen **MCP-Server** (stdio, z. B. für Claude Desktop) und eine **lokale HTTP-API** mit
(Ordner `headless\` der Installation, eigene Node-Laufzeit, keine weitere Installation nötig). Damit lassen sich
Modelle prüfen, reparieren, aushöhlen und als GOO/CTB slicen. **Nichts startet von allein**, nichts kann an einen
Drucker senden; die API ist standardmäßig aus und hört nur auf `127.0.0.1` mit Token.
Den fertigen Eintrag für Claude Desktop (mit dem richtigen Installationspfad) zeigt **Einstellungen → MCP und API**
zum Kopieren; RayCraft trägt ihn nicht selbst ein. Modelle und Ergebnisse liegen in
`%APPDATA%\io.github.hellraicer.raycraft\headless\arbeit`. Läuft der Server bei einem Update oder der Deinstallation,
fragt der Installer, ob er beendet werden soll. Details: [docs/reference/headless-mcp-api.md](docs/reference/headless-mcp-api.md).

### Plugins
Plugins werden unter *Einstellungen → Plugins* verwaltet. Jedes Plugin hat einen eigenen Datenordner, der
Plugin-Updates übersteht. Szene lesen und Modell-Meshes lesen sind getrennte Schalter je Plugin, beide
**standardmäßig aus**. Plugins laufen **nicht in einer Sandbox**. Für Plugin-Autoren (englisch):
[docs/dev/plugins-sdk/authoring.md](docs/dev/plugins-sdk/authoring.md),
[docs/dev/plugins-sdk/protocol.md](docs/dev/plugins-sdk/protocol.md).

## Aus dem Quellcode bauen

<details>
<summary><b>Bauen unter Windows 10/11 (x64)</b></summary>

Voraussetzungen (einmalig):
1. [Git](https://git-scm.com/), [Node.js 24](https://nodejs.org/) (Version siehe `.nvmrc`).
2. [rustup](https://rustup.rs/); rustup holt Rust 1.97.1 selbst (`rust-toolchain.toml`).
3. Visual Studio Build Tools 2022 oder neuer mit „Desktopentwicklung mit C++“ (MSVC, Windows SDK, CMake).
4. WebView2 (in Windows 11 enthalten).

Bauen (Eingabeaufforderung oder **Windows PowerShell 5.1**; für PowerShell 7 siehe Hinweis unten):
```
git clone --recurse-submodules https://github.com/hellraicer/RayCraft.git
cd RayCraft
git config core.longpaths true
npm ci
npm run generate:plugin-registry
npm run tauri:bundle:windows -- --config build-config/local-unsigned.conf.json
```
Ergebnis: `src-tauri/target/x86_64-pc-windows-msvc/release/RayCraft.exe` und der Installer in
`…/release/bundle/nsis/`. `build-config/local-unsigned.conf.json` schaltet die Update-Signatur ab (die braucht
den privaten Schlüssel des Herausgebers). Der Bau lädt das NSIS-Werkzeug und das InetC-Plug-in (Prüfsumme festgelegt).

Hinweise:
- In PowerShell 7 vorher `$env:PSModulePath = "$env:windir\system32\WindowsPowerShell\v1.0\Modules"` setzen,
  sonst fehlt den Windows-PowerShell-Skripten des Baus `Get-FileHash`.
- Wenig Arbeitsspeicher: `set CARGO_BUILD_JOBS=4`.
- Headless-Werkzeuge (optional): `cargo build --release --manifest-path rust/dragonfruit-cli/Cargo.toml`, ebenso
  `rust/dragonfruit-mesh-repair` (`--features manifold`) und `rust/dragonfruit-hive-infill`.

Nur die Oberfläche im Browser: `npm ci`, dann `npm run dev` und <http://localhost:3005> öffnen.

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

## Mitmachen
Siehe [CONTRIBUTING.md](CONTRIBUTING.md). Fehler und Ideen: [Issues](https://github.com/hellraicer/RayCraft/issues/new/choose) – GitHub Issues bleiben der Weg für nachverfolgbare Fehlermeldungen.
RayCraft-Discord: [News](https://discord.gg/QvQESnprV), [General](https://discord.gg/ZUp783sB3), [Bug-Report](https://discord.gg/KUAX4QYZC), [Feedback](https://discord.gg/JJ3pHgDyQ).
Die Projektregeln des Originals stehen weiter in `AGENTS.md`, `docs/` und `CODE_OF_CONDUCT.md`; Adressen darin
(Discord, Übersetzung, Spenden, Website) gehören zum Original-Projekt, nicht zu RayCraft.

## Lizenz und Herkunft
RayCraft ist eine geänderte Fassung von [DragonFruit](https://github.com/Open-Resin-Alliance/DragonFruit)
(Open Resin Alliance), Basis **DragonFruit 0.3.3** (Commit `968a73d9`). RayCraft ist **nicht** das Original und wird
von der Open Resin Alliance weder herausgegeben noch unterstützt. Alle Änderungen: `git log 968a73d9..HEAD`.

Eigener RayCraft-Code: **AGPL-3.0-or-later**; der Hive-Teil (Encrust) ist **AGPL-3.0-only**. Das Gesamtprogramm
steht deshalb unter der **GNU Affero General Public License, Version 3** – [LICENSE](LICENSE). Herkunft, fremder
Code, Änderungen: [NOTICE.md](NOTICE.md). Drittanbieter-Lizenzen:
[public/licenses/THIRD_PARTY_LICENSES.txt](public/licenses/THIRD_PARTY_LICENSES.txt), in der App unter
*Einstellungen → Info*. Urheberrechtsvermerke der DragonFruit-Autoren bleiben unverändert.
Drucker- und Herstellernamen dienen nur der Beschreibung der Kompatibilität.
