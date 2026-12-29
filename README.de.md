# RayCraft – Slicer für Resin-3D-Drucker

[English](README.md) · **Deutsch**

RayCraft ist eine geänderte Fassung von [DragonFruit](https://github.com/Open-Resin-Alliance/DragonFruit)
(Open Resin Alliance), Basis **DragonFruit 0.3.3** (Commit `968a73d9`). RayCraft ist **nicht** das Original
und wird von der Open Resin Alliance weder herausgegeben noch unterstützt. Fragen und Fehler zu RayCraft
bitte nur hier melden: <https://github.com/hellraicer/RayCraft/issues>.

> **Beta:** Version `0.4.0-beta.13`. Die Änderungen (GOO/CTB-Export, Maß- und Fußausgleich, Hive-Infill)
> sind mit Tests und Dateivergleichen geprüft, aber **noch nicht im echten Druck erprobt**. Bitte zuerst mit
> einem Testteil drucken.

## Was RayCraft bietet
- Eigener Name, eigene Kennung `io.github.hellraicer.raycraft`: eigener Daten-/Einstellungsordner, eigener
  Eintrag „Programme und Features“; eine vorhandene Installation des Originals bleibt unberührt.
- Eigene Updates aus `github.com/hellraicer/RayCraft` (signiert), nur nach Zustimmung im Dialog.
- GOO-/CTB-Export-Korrekturen, Maßausgleich, Fuß-/Erosionsausgleich, Hive-Infill (aus Encrust, Standard aus).
- Neu in `0.4.0-beta.7`: Oberflächengröße 80–200 % (*Einstellungen → Allgemein*), Netzwerk-Upload an
  SDCP-Drucker mit MD5-Prüfung und Bestätigung über die Dateiliste, bevor der Druck startet; GOO-Dateien nennen
  RayCraft als erzeugendes Programm.
- Neu in `0.4.0-beta.8`: zusätzliche Elegoo-Profile (**GOO V3.0** für Saturn 3 Ultra, Saturn 4 Ultra und Mars 5 Ultra;
  **LUMEN** „· LUMEN (experimentell)“ ohne Netzwerk-Upload für Saturn 4 Ultra 16K, Saturn 4 Ultra, Saturn 4, Saturn 3 Ultra,
  Mars 5 und Mars 5 Ultra); Mars 5 (GOO) Bauhöhe 150 statt 165 mm; GOO-Rückzug bei V1.2 fährt den ganzen Hub zurück
  (Saturn 4, Mars 5, Mars 4, Mars 4 DLP, Mars 4 Max) mit neuem Feld „Retract Distance 2“; Kantenglättung „Balanced“
  ohne Z-Blur bei feinen Displays (Pixelkante ≤ 20 µm); Korrektur beim Zurückstellen des Ausgabeformats; Harz-Import
  behält Bodentoleranz, Verlauf, Fußausgleich und Farbe; schnellerer, genau einmal gesendeter Druckstart (SDCP).
  **Ehrlich zum Stand:** Der Saturn 4 Ultra 16K nimmt GOO V3.0 per Netzwerk an, ein **fertiger Druck** mit dieser Version
  steht noch aus. Der neue Druckstart ist nur gegen einen simulierten Drucker getestet. Die anderen Drucker und LUMEN
  sind am Gerät **nicht geprüft**. Einzelheiten: Release-Text.
- Neu in `0.4.0-beta.9`: Plugins bekommen einen eigenen Datenordner, der bei Plugin-Updates erhalten bleibt (beim Entfernen
  wird gefragt, ob die Daten behalten oder gelöscht werden); Nachfrage beim Import einer älteren Plugin-Version; Plugins, die
  RayCraft nicht starten kann, bleiben mit Grund in der Liste; strengere Prüfung von Plugin-Kennungen; Korrektur: In einigen
  Dialogen standen Kürzel statt Text (schon in beta.8), die Plugin-Dialoge sind auf Deutsch. Slicing und Dateiformate sind
  unverändert; GOO V3.0 und der neue Druckstart sind weiterhin in keinem fertigen Druck am Gerät erprobt.
- Neu in `0.4.0-beta.10`: Ein installiertes Plugin kann auf Wunsch die Szene lesen (Modelle, Lage, Drucker- und Harzwerte; noch keine
  Netze). Das ist **standardmäßig aus** und wird pro Plugin unter *Einstellungen → Plugins* eingeschaltet. Im Modus *Vorbereiten*
  gibt es dann die Karte „Plugin-Analyse“ mit Fortschritt und Abbruch. Plugins laufen **nicht in einer abgeschirmten Umgebung**
  (kein Sandboxing): nur Plugins installieren, denen du vertraust. Slicing und Dateiformate sind unverändert.
- Neu in `0.4.0-beta.13`: LUMEN und Anycubic sind jetzt normale Ordner im Repository (Herkunft und Lizenz bleiben, siehe `plugins/lumen/ORIGIN.md`, `plugins/anycubic/ORIGIN.md` und `NOTICE.md`; Hinweis für bestehende Klone in `docs/dev/contributing.md`). CTB: die in der Datei gespeicherte Druckzeit ist richtig gerechnet (die in der App angezeigte Zeit ist eine eigene Schätzung); Volumen, Gewicht und Kosten stehen als 0 in der Datei statt falscher Werte; die Bewegung ist unverändert. LUMEN: der Rückzug entspricht jetzt dem Hub (vorher zu kurz); das Format ist unverändert. Anycubic (AFF): Druckzeit korrigiert. NanoDLP: nur Tests, kein geändertes Verhalten. **Am Gerät ungetestet: Anycubic, NanoDLP, LUMEN.** Bekannt: Bei Kippwannen-Druckern ist die CTB-Druckzeit weiter zu kurz (die Kippzeit fehlt).
- Neu in `0.4.0-beta.12`: Plugins können mit eigener Erlaubnis auch die Modellnetze der Szene lesen (Schalter „Darf Modellnetze lesen“ pro Plugin unter *Einstellungen → Plugins*, **standardmäßig aus**, nur zusammen mit „Darf die Szene lesen“; Plugin-Schnittstelle `hostApi` 2). Plugins laufen mit deinen Benutzerrechten, der Schalter ist **keine Abschirmung**. Slicing und Druckdateien sind unverändert.
- Neu in `0.4.0-beta.11`: Jupiter 2 (GOO V5.1) fährt beim Rückzug jetzt fast den ganzen Hub zurück (wie CHITUBOX);
  neue Profile „Saturn 4 · GOO V3.0“ und „Mars 5 · GOO V3.0“ neben den unveränderten V1.2-Profilen; Druckzeit in der GOO-Datei
  bei zweistufigem Hub genauer (weiter etwa 6–13 % unter CHITUBOX); beim Import und Entfernen von Plugins wird die Szene vor dem
  Neuladen gesichert und danach zur Wiederherstellung angeboten (sonst fragt RayCraft vorher); Hinweis, wenn sehr große STL-Dateien
  verkleinert geladen werden; mehr deutsche Texte (u. a. Profilfenster), die Hauptansicht ist noch englisch. Jupiter 2 und die
  beiden V3.0-Profile sind **an keinem Gerät getestet**; beim Mars 5 „Retract Distance 2“ von Hand auf 2,0 mm stellen.
- Protokoll mit Fehlerbericht (*Einstellungen → Protokoll*): Der Bericht wird nur lokal als Datei gespeichert,
  nichts wird gesendet; Pfade, Adressen und Namen werden dabei automatisch unkenntlich gemacht, die Ersetzung ist aber
  nicht vollständig – die Datei vor dem Weitergeben ansehen.
- Liste aller Änderungen: `git log 968a73d9..HEAD`, Herkunft und Lizenzen: [NOTICE.md](NOTICE.md).

## VOXL-Kompatibilität
RayCraft liest und schreibt `.voxl`-Szenen im **gleichen Format** wie das Original (MIME
`application/vnd.dragonfruit.voxl+json` unverändert). Szenen lassen sich in beide Richtungen öffnen; neue
Einstellungen von RayCraft (z. B. Fußausgleich, Hive) kennt das Original nicht; sie werden dort voraussichtlich übergangen (nicht geprüft). Der Installer
übernimmt die `.voxl`-Zuordnung und gibt sie beim Deinstallieren an das vorherige Programm zurück.

## Installation (Windows)
Installer `RayCraft_<version>_x64-setup.exe` von den [Releases](https://github.com/hellraicer/RayCraft/releases)
(RayCraft-Versionen sind derzeit Vorabversionen; bitte den neuesten Eintrag der Liste nehmen).
Der Installer ist **nicht signiert** (kein Code-Signing-Zertifikat). Windows SmartScreen zeigt deshalb
„Der Computer wurde durch Windows geschützt“. Prüfe die SHA-256-Prüfsumme aus dem Release-Text
(`Get-FileHash .\RayCraft_<version>_x64-setup.exe`) und wähle dann „Weitere Informationen → Trotzdem ausführen“.

Der Installer ist auf deutschem Windows deutsch, sonst englisch. Ist RayCraft schon installiert, empfiehlt er das
Darüberinstallieren (Einstellungen und Daten bleiben). Updates kommen aus RayCraft heraus, nur nach Zustimmung.
Ab `0.4.0-beta.3` zeigt ein solches Update nur den Fortschritt und startet RayCraft danach neu; ein Update von
einer älteren Version zeigt noch alle Installer-Seiten (einfach mit „Weiter“ durchgehen). Das Update von beta.3 auf
beta.4 aus der App heraus wurde einmal ausprobiert und lief durch (27.12.2026); welche Seiten erschienen und ob
RayCraft selbst neu startete, wurde nicht festgehalten.

Bekannte Probleme: Bei der Installation von Hand reagiert „Weiter“ vereinzelt nicht auf den ersten Klick (dann
noch einmal klicken). Bis `0.4.0-beta.3` blieb nach der Deinstallation ein leerer Registry-Schlüssel der
Dateizuordnung (`VoxlFile`) zurück; ab `0.4.0-beta.4` räumt der Installer ihn mit auf (auf einem echten Windows-System
geprüft). Der SDCP-Netzwerk-Upload ist am Saturn 4 Ultra 16K getestet, andere SDCP-Drucker sind ungetestet; der neue Druckstart (seit beta.8) ist nur simuliert getestet, nicht am Drucker; die neuen Profile und LUMEN sind am Gerät ungeprüft;
eine gleichnamige ältere Datei auf dem Drucker gilt als Bestätigung. Das automatische Entfernen privater Daten im Protokoll und im Fehlerbericht ist nicht vollständig.

## MCP und API (ohne Fenster)
Der Windows-Installer bringt einen **MCP-Server** (stdio, z. B. für Claude Desktop) und eine **lokale HTTP-API** mit
(Ordner `headless\` der Installation, eigene Node-Laufzeit, keine weitere Installation nötig). Damit lassen sich
Modelle prüfen, reparieren, aushöhlen und als GOO/CTB slicen. **Nichts startet von allein**, nichts kann an einen
Drucker senden; die API ist standardmäßig aus und hört nur auf `127.0.0.1` mit Token.
Den fertigen Eintrag für Claude Desktop (mit dem richtigen Installationspfad) zeigt **Einstellungen → MCP und API**
zum Kopieren; RayCraft trägt ihn nicht selbst ein. Modelle und Ergebnisse liegen in
`%APPDATA%\io.github.hellraicer.raycraft\headless\arbeit`. Läuft der Server bei einem Update oder der Deinstallation,
fragt der Installer, ob er beendet werden soll. Details: [docs/reference/headless-mcp-api.md](docs/reference/headless-mcp-api.md).
## Selbst bauen (Windows 10/11, x64)
Voraussetzungen (einmalig):
1. [Git](https://git-scm.com/), [Node.js 24](https://nodejs.org/) (Version siehe `.nvmrc`).
2. [rustup](https://rustup.rs/); die Rust-Version 1.97.1 holt rustup selbst (`rust-toolchain.toml`).
3. Visual Studio Build Tools 2022 oder neuer mit „Desktopentwicklung mit C++“ (MSVC, Windows SDK, CMake).
4. WebView2 (in Windows 11 enthalten).

Bauen (Eingabeaufforderung oder **Windows PowerShell 5.1**; in PowerShell 7 siehe Hinweis unten):
```
git clone --recurse-submodules https://github.com/hellraicer/RayCraft.git
cd RayCraft
git config core.longpaths true
npm ci
npm run generate:plugin-registry
npm run tauri:bundle:windows -- --config build-config/local-unsigned.conf.json
```
Ergebnis: `src-tauri/target/x86_64-pc-windows-msvc/release/RayCraft.exe` und der Installer unter
`…/release/bundle/nsis/`. `build-config/local-unsigned.conf.json` schaltet die Update-Signatur ab (die braucht
den privaten Schlüssel des Herausgebers). Der Bau lädt das NSIS-Werkzeug und das InetC-Plug-in (mit
festgelegter Prüfsumme) aus dem Netz.

Hinweise:
- Unter PowerShell 7 vorher `$env:PSModulePath = "$env:windir\system32\WindowsPowerShell\v1.0\Modules"` setzen,
  sonst fehlt den Windows-PowerShell-Skripten des Baus `Get-FileHash`.
- Bei wenig Arbeitsspeicher: `set CARGO_BUILD_JOBS=4`.
- Werkzeuge ohne Fenster (optional): `cargo build --release --manifest-path rust/dragonfruit-cli/Cargo.toml`,
  ebenso `rust/dragonfruit-mesh-repair` (`--features manifold`) und `rust/dragonfruit-hive-infill`.

Nur Oberfläche im Browser: `npm ci`, dann `npm run dev` und <http://localhost:3005> öffnen.

## Tests
```
npx tsc --noEmit
npm test
npm run test:dom
cargo test --manifest-path src-tauri/Cargo.toml
```

## Mitmachen
Siehe [CONTRIBUTING.md](CONTRIBUTING.md). Die Projektregeln des Originals stehen weiter in `AGENTS.md`,
`docs/` und `CODE_OF_CONDUCT.md`; Adressen darin (Discord, Übersetzung, Spenden, Website) gehören zum
Original-Projekt, nicht zu RayCraft.

## Lizenz
Eigener RayCraft-Code: **AGPL-3.0-or-later**; der Hive-Teil (Encrust) ist **AGPL-3.0-only**. Das Gesamtprogramm
steht deshalb unter der **GNU Affero General Public License, Version 3** – [LICENSE](LICENSE). Herkunft, fremder Code, Änderungen:
[NOTICE.md](NOTICE.md). Drittanbieter-Lizenzen: [public/licenses/THIRD_PARTY_LICENSES.txt](public/licenses/THIRD_PARTY_LICENSES.txt),
in der App unter *Einstellungen → Info*. Urheberrechtsvermerke der DragonFruit-Autoren bleiben unverändert.
Drucker- und Herstellernamen dienen nur der Beschreibung der Kompatibilität.
