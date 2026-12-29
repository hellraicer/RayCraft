# RayCraft updates – release helpers

**Feed (fixed address, includes betas):**
`https://raw.githubusercontent.com/hellraicer/RayCraft/update-feed/latest.json`
(file `latest.json` on the orphan branch `update-feed` of `hellraicer/RayCraft`; no GitHub Pages, no Actions).
Installers: `https://github.com/hellraicer/RayCraft/releases/download/v<version>/RayCraft_<version>_x64-setup.exe`.

## DE – Ablauf je Release
1. Version in `tauri.conf.json`, `package.json`, `Cargo.toml` (+ Locks) anheben.
2. Signiert bauen: `createUpdaterArtifacts: true`, Schlüssel **nur** über
   `TAURI_SIGNING_PRIVATE_KEY` (Pfad) und `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` (aus der Passwortdatei gelesen).
   Der Privatschlüssel liegt nie im Repo.
3. Release-Text (`notes.md`, derselbe Text für das GitHub-Release und den Feed): zuerst `## English`, darunter `## Deutsch` (siehe `AGENTS.md`, „Languages“).
   `node scripts/release/updateFeed.mjs build --installer <exe> --sig <exe>.sig --notes-file notes.md --previous-feed <altes latest.json> --out latest.json`
   prüft Version, Dateiname, https-Adresse, kein Downgrade und die Signatur gegen den pubkey in `tauri.conf.json`.
4. Erst das Release mit Installer + `.sig` veröffentlichen, **danach** `latest.json` auf den Branch `update-feed` legen.
   Die neueste Beta immer als normales Release mit „Latest“ veröffentlichen, nicht als Pre-release:
   `gh release edit v<version> --draft=false --prerelease=false --latest` (bzw. `gh release create … --latest`).
5. Gegenprobe: `node scripts/release/updateFeed.mjs check --feed latest.json --installer <exe>`.

## EN – per release
Bump the version, build with `createUpdaterArtifacts: true` and the signing key passed only through
`TAURI_SIGNING_PRIVATE_KEY` / `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`, run `updateFeed.mjs build …`, publish
the release assets first and the feed file last, then `updateFeed.mjs check …`. Release notes (one file for
the GitHub release and the feed): `## English` first, `## Deutsch` below (see `AGENTS.md`, "Languages").
The newest beta is always published as a normal release marked "Latest", not as a pre-release
(`gh release edit v<version> --draft=false --prerelease=false --latest`).

## Local test feed (test builds only)
- Build with `--features updater-test-feed` (Cargo) and `--config scripts/release/updater-test-feed.conf.json`
  (allows http), or use a debug build. Release builds contain no code that reads the variable below.
- `node scripts/release/updateFeed.mjs build … --test-base-url http://127.0.0.1:8765/ --out <dir>/latest.json`
- `node scripts/release/serveTestFeed.mjs <dir> 8765`
- Start the test build with `RAYCRAFT_UPDATER_TEST_FEED=http://127.0.0.1:8765/latest.json`.
  The signature is still checked against the real pubkey: a manipulated installer or `.sig` must be rejected.

## Screenshots
Ändert sich die Oberfläche sichtbar, die App-Bilder in `docs/images/readme/` unter gleichem Namen neu aufnehmen (EN und DE); README und Webseite übernehmen sie dann von selbst. / If the UI visibly changes, re-capture the app images in `docs/images/readme/` under the same names (EN and DE); the README and the website pick them up automatically.
