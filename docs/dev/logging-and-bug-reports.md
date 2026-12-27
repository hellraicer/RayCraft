# Logging and bug reports

The desktop app writes one log through `tauri-plugin-log`, configured in
`src-tauri/src/main.rs`. `src-tauri/src/diagnostics.rs` holds what sits around
it: the redaction filter, clearing the files, the bug report, the unclean-exit
marker and the rate limit for network entries. Settings → Logging
(`src/components/settings/LoggingSettingsTab.tsx`) is the user-facing side.

## Files

- `dragonfruit.log` in the app's log folder (`portable::app_log_dir`, so a
  portable copy uses its own `logs` folder). At 5 MB the plugin renames it to
  `dragonfruit_<date>_<time>.log` and keeps three of those
  (`RotationStrategy::KeepSome(3)`).
- Lines read `[YYYY-MM-DD][HH:MM:SS][LEVEL][target] message` in local time; the
  `[header]` line at start-up carries the UTC offset.
- `raycraft-session-<pid>.lock` and `raycraft-unclean-exit.txt` belong to the
  unclean-exit notice below.

## What to log

Slicing (`[slice]` start, done, cancelled, failed), mesh export
(`[export_mesh_file]`), saved print files (`[export]`) and printer network
requests (`[network]`, logged by `network::plugin_network_request` for every
network plugin) report format, counts, sizes, durations and the outcome.

- Never log a path, a model or file name, an IP address, a host name or a token.
  Log the format and the size instead.
- Error text is not under our control: pass it through `diagnostics::redact`
  before it reaches the log. Webview records (`console.warn`/`console.error`
  forwarded by `src/components/AppLogger.tsx`) are redacted in the log format
  function.
- Requests the UI repeats on a timer must not write a line each time.
  `diagnostics::log_network_result` logs polling operations
  (`diagnostics::is_polling_operation`) only when their outcome changes and caps
  all network lines per minute.

```rust
log::warn!("[export] save failed format={format} error={}", diagnostics::redact(&err));
```

## Redaction

`diagnostics::redact` replaces, in this order: the home folder, URLs (`file://`
becomes `<path>`, private hosts and IP literals become `<host>`/`<ip>`, user
info is dropped), Windows, UNC and Unix paths (`<path>.ext`, spaces inside a
path included; a path after a quote runs to the closing quote), IPv4/IPv6
addresses, host names with a local-network suffix such as `.local` or
`.fritz.box` (`<host>`), secrets in `key=value` and `Authorization: Bearer …`
form, long opaque tokens, file names with a 3D or print extension
(`<file>.stl`) and finally the user and computer names (whole words of three or
more letters, not inside identifiers such as `max_file_size`). Version numbers,
times and loopback addresses stay. An unquoted file name with spaces in plain
text keeps the words before the last one. It is a heuristic: over-redacting
is accepted, leaking is a bug — add the case to the tests in `diagnostics.rs`.

## IPC commands

| Command | Use |
| --- | --- |
| `read_log_tail` | Last lines of the active file for the live viewer. |
| `log_file_path` | The active file's full path, for display only. |
| `open_log_file` | Opens the file in the system editor. |
| `delete_log_file` | Empties the active file and deletes the rotated ones. The plugin keeps its handle, so logging continues; nothing outside the `dragonfruit*` pattern is touched. |
| `create_bug_report` | `{ path, gpu }`: writes the redacted report to a path the user picked with `pick_save_path`. Nothing is sent. |
| `unclean_exit_notice` / `ack_unclean_exit_notice` | Start time of a session that ended uncleanly, then forget it. |

## Unclean-exit notice

Each instance creates `raycraft-session-<pid>.lock` in `setup()` and removes it
on `RunEvent::Exit`, which also fires when Windows shuts down
(`WM_ENDSESSION`). On Windows the file stays open without delete sharing, so a
second instance cannot remove a live instance's marker. A marker that can be
removed at the next start belongs to a session that ended without that event;
`raycraft-unclean-exit.txt` keeps it until `UncleanExitNotice`
(`src/features/diagnostics/UncleanExitNotice.tsx`) has shown its notice once.
`updater_channel::install_downloaded_update` removes the marker before the
installer ends the process (`diagnostics::session_suspend`) and restores it if
the installer does not start.

## Related

- [Performance debugging](performance-debugging.md)
