; NSIS installer hooks for RayCraft (based on DragonFruit).
; Referenced by bundle.windows.nsis.installerHooks in tauri.windows.conf.json.
;
; Provides:
;   - Dark-mode page backgrounds via WM_CTLCOLOR message handling
;   - Direct-from-Microsoft Visual C++ prerequisite deployment
;   - Headless MCP/API folder: in-use check before update/uninstall, stale files removed
;   - VOXL thumbnail COM DLL registration (own CLSID, restores previous handler)
;   - Safe .voxl/.lumen association: a previous owner (e.g. DragonFruit) gets its
;     association back on uninstall, also after an update re-ran the installer.
;
; Note on dark mode: NSIS MUI2 does not support dark mode natively.
; The dark appearance in the branded regions (header/sidebar) comes from
; the dark BMP images. The page content area (dialog controls) will follow
; the Windows system theme. The SetCtlColors calls below darken the outer
; installer window background as much as NSIS allows through hooks.

!include "${__FILEDIR__}\runtime-prerequisite.nsh"

; ProgIDs must match bundle.fileAssociations[].name in tauri.conf.json.
!define RC_VOXL_CLASS "RayCraft Scene File"
!define RC_LUMEN_CLASS "RayCraft LUMEN File"
; Own value next to the extension's default: the class that owned the
; extension before RayCraft took it. Survives updates (the template's
; "<class>_backup" value is overwritten with our own class on reinstall).
!define RC_PREV_VALUE "RayCraft_previous_class"

Var RC_VoxlOwnerAtUninstall
Var RC_LumenOwnerAtUninstall

; Before Tauri's APP_ASSOCIATE: remember a foreign owner once.
!macro RC_REMEMBER_OWNER EXT CLASS
  Push $0
  ReadRegStr $0 SHCTX "Software\Classes\.${EXT}" ""
  ${If} $0 != ""
  ${AndIf} $0 != "${CLASS}"
    WriteRegStr SHCTX "Software\Classes\.${EXT}" "${RC_PREV_VALUE}" "$0"
  ${EndIf}
  Pop $0
!macroend

; After Tauri's APP_ASSOCIATE: make its backup value point at the real
; previous owner, so APP_UNASSOCIATE restores it.
!macro RC_FIX_TEMPLATE_BACKUP EXT CLASS
  Push $0
  ReadRegStr $0 SHCTX "Software\Classes\.${EXT}" "${RC_PREV_VALUE}"
  WriteRegStr SHCTX "Software\Classes\.${EXT}" "${CLASS}_backup" "$0"
  Pop $0
!macroend

; After Tauri's APP_UNASSOCIATE (which already deleted our ProgID).
!macro RC_RESTORE_OWNER EXT CLASS OWNER_AT_UNINSTALL
  Push $0
  Push $1
  ${If} ${OWNER_AT_UNINSTALL} != ""
  ${AndIf} ${OWNER_AT_UNINSTALL} != "${CLASS}"
    ; Another program took the extension after us: keep its value.
    WriteRegStr SHCTX "Software\Classes\.${EXT}" "" "${OWNER_AT_UNINSTALL}"
  ${Else}
    ReadRegStr $0 SHCTX "Software\Classes\.${EXT}" ""
    ; Does the class exist? HKCR is the merged view (HKCU + HKLM): a class that
    ; lives only in HKLM is valid too. EnumRegKey sets the error flag only when
    ; the key cannot be opened, so a class without subkeys counts as present.
    ClearErrors
    EnumRegKey $1 HKCR "$0" 0
    ${If} $0 == ""
    ${OrIf} $0 == "${CLASS}"
    ${OrIf} ${Errors}
      ; Nothing valid to restore: drop only the dangling default value.
      DeleteRegValue SHCTX "Software\Classes\.${EXT}" ""
    ${EndIf}
  ${EndIf}
  DeleteRegValue SHCTX "Software\Classes\.${EXT}" "${CLASS}_backup"
  DeleteRegValue SHCTX "Software\Classes\.${EXT}" "${RC_PREV_VALUE}"
  ; Remove the extension key only when it holds nothing at all. ("DeleteRegKey
  ; /ifempty" checks subkeys only and would drop a restored default value.)
  ; At this point the default value is either a real owner or already deleted.
  ReadRegStr $0 SHCTX "Software\Classes\.${EXT}" ""
  ${If} $0 == ""
    EnumRegValue $0 SHCTX "Software\Classes\.${EXT}" 0
    EnumRegKey $1 SHCTX "Software\Classes\.${EXT}" 0
    ${If} $0 == ""
    ${AndIf} $1 == ""
      DeleteRegKey /ifempty SHCTX "Software\Classes\.${EXT}"
    ${EndIf}
  ${EndIf}
  Pop $1
  Pop $0
!macroend

; ── Headless MCP/API (folder "$INSTDIR\headless") ────────────────────────────
; The MCP server runs as "$INSTDIR\headless\node\node.exe" while an AI client
; (e.g. Claude Desktop) is open; its programs in "bin\" run during a job. Before
; an update or the uninstall replaces/deletes them, a running one is detected by
; opening the file for writing (a running .exe cannot be), the user is asked, and
; only processes whose image lies inside "$INSTDIR\headless\" are ended - never
; any other node.exe. Without consent nothing is changed (Abort).

!macro RC_HEADLESS_FUNCS UN
; Push 1 if a program of the headless folder is in use, else 0.
Function ${UN}RC_HeadlessInUse
  Push $0
  Push $1
  StrCpy $1 0
  !insertmacro RC_HEADLESS_PROBE "$INSTDIR\headless\node\node.exe"
  !insertmacro RC_HEADLESS_PROBE "$INSTDIR\headless\bin\dragonfruit-cli.exe"
  !insertmacro RC_HEADLESS_PROBE "$INSTDIR\headless\bin\dragonfruit-mesh-repair.exe"
  !insertmacro RC_HEADLESS_PROBE "$INSTDIR\headless\bin\raycraft-hive.exe"
  Exch $1
  Exch
  Pop $0
FunctionEnd

; Ends the processes whose executable lies inside "$INSTDIR\headless\" (the
; folder goes through an environment variable, so spaces, quotes and umlauts
; in the path need no escaping).
Function ${UN}RC_HeadlessStop
  Push $0
  System::Call 'kernel32::SetEnvironmentVariable(t "RC_HEADLESS_DIR", t "$INSTDIR\headless")'
  nsExec::Exec '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "$$d = [IO.Path]::GetFullPath($$env:RC_HEADLESS_DIR).TrimEnd([char]92) + [char]92; Get-CimInstance Win32_Process | Where-Object { $$_.ExecutablePath -and $$_.ExecutablePath.StartsWith($$d, [StringComparison]::OrdinalIgnoreCase) } | ForEach-Object { Stop-Process -Id $$_.ProcessId -Force -ErrorAction SilentlyContinue }"'
  Pop $0
  Sleep 1500
  Pop $0
FunctionEnd

Function ${UN}RC_HeadlessEnsureStopped
  Push $0
  IfFileExists "$INSTDIR\headless\*.*" 0 rc_hl_done
  Call ${UN}RC_HeadlessInUse
  Pop $0
  StrCmp $0 0 rc_hl_done
  ${If} $LANGUAGE == 1031
    MessageBox MB_YESNO|MB_ICONQUESTION "Der RayCraft MCP-Server oder die API läuft noch (zum Beispiel, weil Claude Desktop geöffnet ist).$\r$\n$\r$\nJetzt beenden und fortfahren? Beendet werden nur Programme aus$\r$\n$INSTDIR\headless$\r$\n$\r$\nNein bricht ab, ohne etwas zu ändern." /SD IDNO IDYES rc_hl_stop
  ${Else}
    MessageBox MB_YESNO|MB_ICONQUESTION "The RayCraft MCP server or API is still running (for example because Claude Desktop is open).$\r$\n$\r$\nEnd it now and continue? Only programs from$\r$\n$INSTDIR\headless$\r$\nare ended.$\r$\n$\r$\nNo cancels without changing anything." /SD IDNO IDYES rc_hl_stop
  ${EndIf}
  Goto rc_hl_abort
  rc_hl_stop:
  Call ${UN}RC_HeadlessStop
  Call ${UN}RC_HeadlessInUse
  Pop $0
  StrCmp $0 0 rc_hl_done
  ${If} $LANGUAGE == 1031
    MessageBox MB_OK|MB_ICONSTOP "Der RayCraft MCP-Server bzw. die API ließ sich nicht beenden. Bitte Claude Desktop (oder das Programm, das ihn nutzt) schließen und es erneut versuchen. Es wurde nichts geändert." /SD IDOK
  ${Else}
    MessageBox MB_OK|MB_ICONSTOP "The RayCraft MCP server or API could not be ended. Please close Claude Desktop (or the program using it) and try again. Nothing was changed." /SD IDOK
  ${EndIf}
  rc_hl_abort:
  Pop $0
  Abort
  rc_hl_done:
  Pop $0
FunctionEnd
!macroend

; Sets $1 to 1 when FILE exists and cannot be opened for writing (in use).
!macro RC_HEADLESS_PROBE FILE
  IfFileExists "${FILE}" 0 +7
  ClearErrors
  FileOpen $0 "${FILE}" a
  IfErrors 0 +3
  StrCpy $1 1
  Goto +2
  FileClose $0
!macroend

!insertmacro RC_HEADLESS_FUNCS ""
!insertmacro RC_HEADLESS_FUNCS "un."

; Removes the headless folder of an earlier version, so no stale file survives
; an update (all of it is program files; user data lives in the app data folder).
!macro RC_REMOVE_OLD_HEADLESS
  IfFileExists "$INSTDIR\headless\raycraft-headless.mjs" 0 +2
  RMDir /r "$INSTDIR\headless"
!macroend

!macro NSIS_HOOK_PREINSTALL
  !if "${ARCH}" != "x64"
    !error "The RayCraft Visual C++ prerequisite supports x64 packages only."
  !endif
  Call RC_HeadlessEnsureStopped
  ; The template's own check comes right after this hook; run it first, so an
  ; aborted update never leaves a removed headless folder behind.
  !insertmacro CheckIfAppIsRunning "${MAINBINARYNAME}.exe" "${PRODUCTNAME}"
  !insertmacro RC_REMOVE_OLD_HEADLESS
  Call DF_EnsureVcRuntime
  !insertmacro RC_REMEMBER_OWNER "voxl" "${RC_VOXL_CLASS}"
  !insertmacro RC_REMEMBER_OWNER "lumen" "${RC_LUMEN_CLASS}"
!macroend

; ── Dark mode outer window coloring ──────────────────────────────────────────
!macro customInstall
  ; Paint the outer dialog background dark to blend with the dark header/sidebar.
  ; This affects the outer frame but not MUI inner pages.
  SetCtlColors $HWNDPARENT 0x16161E 0xE8E8F0
!macroend

; ── VOXL Thumbnail COM extension ─────────────────────────────────────────────
; bundle.resources maps the DLL to the install root: "$INSTDIR\<name>.dll"
; (the generated installer.nsi writes it there, not into "resources\").
; DllRegisterServer writes to HKCU\SOFTWARE\Classes (no elevation required),
; saves any previous thumbnail handler and adds the CLSID to the approved list.

; RayCraft's own thumbnail CLSID (rust/dragonfruit-voxl-thumbnail/windows-com).
!define RC_THUMB_CLSID "{4BD52DE7-67AD-438E-B3FB-E49D244332D0}"
; File name up to 0.4.0-beta.1; the same name as DragonFruit's DLL.
!define RC_OLD_THUMB_DLL "dragonfruit_voxl_thumbnail_com.dll"

!macro NSIS_HOOK_POSTINSTALL
  !insertmacro RC_FIX_TEMPLATE_BACKUP "voxl" "${RC_VOXL_CLASS}"
  !insertmacro RC_FIX_TEMPLATE_BACKUP "lumen" "${RC_LUMEN_CLASS}"
  ; Update from beta.1: the old file belongs to RayCraft only if RayCraft's own
  ; class points at it. A DragonFruit DLL in the same folder is left alone.
  Push $0
  ReadRegStr $0 HKCU "Software\Classes\CLSID\${RC_THUMB_CLSID}\InProcServer32" ""
  ; Register the thumbnail provider (per-user, no elevation needed)
  ExecWait '"$SYSDIR\regsvr32.exe" /s "$INSTDIR\raycraft_voxl_thumbnail_com.dll"'
  ${If} $0 == "$INSTDIR\${RC_OLD_THUMB_DLL}"
    Delete "$INSTDIR\${RC_OLD_THUMB_DLL}"
  ${EndIf}
  Pop $0
  ; Notify Explorer so open windows pick up the new handler immediately
  System::Call 'shell32::SHChangeNotify(i 0x8000000, i 0, p 0, p 0)'
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  Call un.RC_HeadlessEnsureStopped
  ReadRegStr $RC_VoxlOwnerAtUninstall SHCTX "Software\Classes\.voxl" ""
  ReadRegStr $RC_LumenOwnerAtUninstall SHCTX "Software\Classes\.lumen" ""
  ; Restores the previous thumbnail handler where the key still points at us.
  ExecWait '"$SYSDIR\regsvr32.exe" /s /u "$INSTDIR\raycraft_voxl_thumbnail_com.dll"'
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ; Files of the headless folder are deleted one by one by the template; drop
  ; whatever an earlier version left there, once RayCraft itself is gone.
  IfFileExists "$INSTDIR\${MAINBINARYNAME}.exe" +3 0
  IfFileExists "$INSTDIR\headless\*.*" 0 +2
  RMDir /r "$INSTDIR\headless"
  !insertmacro RC_RESTORE_OWNER "voxl" "${RC_VOXL_CLASS}" $RC_VoxlOwnerAtUninstall
  !insertmacro RC_RESTORE_OWNER "lumen" "${RC_LUMEN_CLASS}" $RC_LumenOwnerAtUninstall
  System::Call 'shell32::SHChangeNotify(i 0x8000000, i 0, p 0, p 0)'
!macroend
