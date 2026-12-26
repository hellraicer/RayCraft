RayCraft – MCP server and HTTP API / MCP-Server und HTTP-API
=============================================================

Deutsch
-------
Dieser Ordner gehört zur RayCraft-Installation. Damit lassen sich Modelle ohne Fenster prüfen,
reparieren, aushöhlen und slicen: per MCP (z. B. Claude Desktop) oder lokaler HTTP-API.
Nichts davon startet von allein; nichts kann an einen Drucker senden.

- Eintrag für Claude Desktop: RayCraft → Einstellungen → „MCP und API“ (zum Kopieren).
  Befehl:  <dieser Ordner>\node\node.exe   Argumente:  <dieser Ordner>\raycraft-headless.mjs  mcp
- HTTP-API (standardmäßig aus): RayCraft-API.cmd starten. Nur 127.0.0.1, mit Token.
- Daten: %APPDATA%\io.github.hellraicer.raycraft\headless\ (arbeit = erlaubter Ordner für
  Modelle und Ergebnisse, tmp, api-token). Einstellbar mit RAYCRAFT_HEADLESS_DATA,
  RAYCRAFT_HEADLESS_ROOTS, RAYCRAFT_HEADLESS_TMP, RAYCRAFT_API_TOKEN_FILE, RAYCRAFT_API_PORT.
- Updates und Deinstallation ersetzen bzw. entfernen diesen Ordner; die Daten bleiben, außer
  beim Deinstallieren ist „App-Daten löschen“ angehakt.

English
-------
This folder is part of the RayCraft installation. It checks, repairs, hollows and slices models
without a window, through MCP (e.g. Claude Desktop) or a local HTTP API. Nothing here starts by
itself, and nothing can send to a printer.

- Claude Desktop entry: RayCraft → Settings → "MCP and API" (ready to copy).
  Command:  <this folder>\node\node.exe   Arguments:  <this folder>\raycraft-headless.mjs  mcp
- HTTP API (off by default): run RayCraft-API.cmd. 127.0.0.1 only, with a token.
- Data: %APPDATA%\io.github.hellraicer.raycraft\headless\ (arbeit = allowed folder for models and
  results, tmp, api-token). Override with RAYCRAFT_HEADLESS_DATA, RAYCRAFT_HEADLESS_ROOTS,
  RAYCRAFT_HEADLESS_TMP, RAYCRAFT_API_TOKEN_FILE, RAYCRAFT_API_PORT.
- Updates and the uninstaller replace or remove this folder; the data stays unless
  "Delete app data" is ticked when uninstalling.

Licences: node\LICENSE.txt (Node.js), BUNDLED_PACKAGES.txt and ..\licenses\ (RayCraft AGPL-3.0,
third-party components). Details: docs/reference/headless-mcp-api.md in the source code.
