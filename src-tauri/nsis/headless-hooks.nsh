; Headless MCP/API folder "$INSTDIR\headless" - update and uninstall without collateral damage.
; Included by thumbnail-hooks.nsh; also compiled alone by the hook tests.
;
; Rules:
;   - Only files RayCraft installed are deleted: the paths listed in the MANIFEST.txt of the
;     version that installed them ("<sha256>  <size>  <relative path>"). Files of the old
;     version that the new one no longer ships are deleted after a successful copy; files
;     nobody listed (the user's own) stay. Folders are removed only when empty (RMDir
;     without /r). A listed file goes only while it still has the listed size (else the
;     user changed or replaced it). Old files go only when the new manifest was read to its
;     end and lists the bundle; a manifest read that stops early counts as "listed".
;   - A manifest path is used only when it is relative, has no "..", ":", "/", wildcards or
;     empty parts, and no part of it below "headless" is a link (junction/symlink: reparse
;     point). A linked "headless", "bin", "node" or "printers" folder stops the installer or
;     uninstaller before anything is changed.
;   - Nothing old is deleted before the new files are in place. The programs that can
;     run (node.exe, the tools in bin\, under current and old names) are renamed to "<name>.rc-old<N>" right before the
;     copy, which Windows allows also while they run; so a client that restarts node.exe
;     during the update cannot block the copy. If the installation fails or is cancelled,
;     .onInstFailed renames them back. The aside copies are deleted after the update, or by
;     the next update/uninstall when they were still running.
;   - Only processes whose executable is exactly one of these programs (or an aside copy of
;     them) in this installation are ended - never any other node.exe.

!define RC_HL "$INSTDIR\headless"
!define RC_HL_ASIDE_MAX 5
; Shipped by every version (src-tauri/src/headless_info.rs BUNDLE_FILE).
!define RC_HL_BUNDLE "raycraft-headless.mjs"

Var RC_AsideNode
Var RC_AsideCli
Var RC_AsideMesh
Var RC_AsideHive
Var RC_AsideOldCli
Var RC_AsideOldMesh

!macro RC_HL_SAVE
  Push $0
  Push $1
  Push $R0
  Push $R1
  Push $R2
  Push $R3
  Push $R4
  Push $R5
  Push $R6
  Push $R7
  Push $R8
  Push $R9
!macroend

!macro RC_HL_RESTORE
  Pop $R9
  Pop $R8
  Pop $R7
  Pop $R6
  Pop $R5
  Pop $R4
  Pop $R3
  Pop $R2
  Pop $R1
  Pop $R0
  Pop $1
  Pop $0
!macroend

; Calls FUNC once per program, the relative path in $R1.
!macro RC_HL_EACH_PROGRAM FUNC
  StrCpy $R1 "node\node.exe"
  Call ${FUNC}
  StrCpy $R1 "bin\raycraft-cli.exe"
  Call ${FUNC}
  StrCpy $R1 "bin\raycraft-mesh-repair.exe"
  Call ${FUNC}
  StrCpy $R1 "bin\raycraft-hive.exe"
  Call ${FUNC}
  ; Names before the rename: an installation that is updated or removed may still hold them.
  StrCpy $R1 "bin\dragonfruit-cli.exe"
  Call ${FUNC}
  StrCpy $R1 "bin\dragonfruit-mesh-repair.exe"
  Call ${FUNC}
!macroend

!macro RC_HL_FUNCS UN
; $R0 path -> $R9 1 when it exists and is a reparse point (junction, symlink).
Function ${UN}RC_IsReparse
  System::Call 'kernel32::GetFileAttributesW(w r10) i .r19'
  ${If} $R9 = -1
    StrCpy $R9 0
  ${Else}
    IntOp $R9 $R9 & 0x400
    ${If} $R9 <> 0
      StrCpy $R9 1
    ${EndIf}
  ${EndIf}
FunctionEnd

; $R0 file -> $R9 1 when it exists and cannot be opened for writing (a running program).
Function ${UN}RC_ProbeInUse
  StrCpy $R9 0
  ${If} ${FileExists} "$R0"
    ClearErrors
    FileOpen $0 "$R0" a
    ${If} ${Errors}
      StrCpy $R9 1
    ${Else}
      FileClose $0
    ${EndIf}
  ${EndIf}
FunctionEnd

; $R1 program -> $R8 set to 1 when it or one of its aside copies runs.
Function ${UN}RC_ProbeProg
  StrCpy $R0 "${RC_HL}\$R1"
  Call ${UN}RC_ProbeInUse
  ${If} $R9 = 1
    StrCpy $R8 1
  ${EndIf}
  StrCpy $R2 1
  ${Do}
    StrCpy $R0 "${RC_HL}\$R1.rc-old$R2"
    Call ${UN}RC_ProbeInUse
    ${If} $R9 = 1
      StrCpy $R8 1
    ${EndIf}
    IntOp $R2 $R2 + 1
  ${LoopWhile} $R2 <= ${RC_HL_ASIDE_MAX}
FunctionEnd

; -> $R8 1 when one of the programs runs.
Function ${UN}RC_HeadlessInUse
  StrCpy $R8 0
  !insertmacro RC_HL_EACH_PROGRAM ${UN}RC_ProbeProg
FunctionEnd

; Ends exactly the programs of this installation (and their aside copies). The folder
; goes through an environment variable, so spaces, quotes and umlauts need no escaping.
Function ${UN}RC_HeadlessStop
  StrCpy $R0 "${RC_HL}"
  System::Call 'kernel32::SetEnvironmentVariable(t "RC_HEADLESS_DIR", t r10)'
  nsExec::Exec `"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "$$d = [IO.Path]::GetFullPath($$env:RC_HEADLESS_DIR).TrimEnd([char]92) + [char]92; $$r = [string][char]94 + [regex]::Escape($$d) + '(node\\node|bin\\raycraft-cli|bin\\raycraft-mesh-repair|bin\\raycraft-hive|bin\\dragonfruit-cli|bin\\dragonfruit-mesh-repair)\.exe(\.rc-old[1-5])?' + [char]36; Get-CimInstance Win32_Process | Where-Object { $$_.ExecutablePath -and $$_.ExecutablePath -match $$r } | ForEach-Object { Stop-Process -Id $$_.ProcessId -Force -ErrorAction SilentlyContinue }"`
  Pop $0
  Sleep 1500
FunctionEnd

; -> $R9 1 when "headless" or one of its program folders is a link.
Function ${UN}RC_HeadlessUnsafe
  StrCpy $R0 "${RC_HL}"
  Call ${UN}RC_IsReparse
  ${If} $R9 = 0
    StrCpy $R0 "${RC_HL}\bin"
    Call ${UN}RC_IsReparse
  ${EndIf}
  ${If} $R9 = 0
    StrCpy $R0 "${RC_HL}\node"
    Call ${UN}RC_IsReparse
  ${EndIf}
  ${If} $R9 = 0
    StrCpy $R0 "${RC_HL}\printers"
    Call ${UN}RC_IsReparse
  ${EndIf}
FunctionEnd

; $R1 relative manifest path -> $R9 1 when it may be deleted (see the rules above).
Function ${UN}RC_SafeRel
  StrCpy $R9 0
  StrLen $R3 $R1
  ${If} $R3 < 1
  ${OrIf} $R3 > 200
    Return
  ${EndIf}
  StrCpy $R4 $R1 1
  ${If} $R4 == "\"
    Return
  ${EndIf}
  StrCpy $R4 $R1 1 -1
  ${If} $R4 == "\"
    Return
  ${EndIf}
  StrCpy $R2 0
  ${Do}
    StrCpy $R4 $R1 1 $R2
    ${If} $R4 == ":"
    ${OrIf} $R4 == "/"
    ${OrIf} $R4 == "*"
    ${OrIf} $R4 == "?"
    ${OrIf} $R4 == '"'
    ${OrIf} $R4 == "<"
    ${OrIf} $R4 == ">"
    ${OrIf} $R4 == "|"
      StrCpy $R9 0
      Return
    ${EndIf}
    StrCpy $R4 $R1 2 $R2
    ${If} $R4 == ".."
    ${OrIf} $R4 == "\\"
      StrCpy $R9 0
      Return
    ${EndIf}
    StrCpy $R4 $R1 1 $R2
    ${If} $R4 == "\"
      StrCpy $R4 $R1 $R2
      StrCpy $R0 "${RC_HL}\$R4"
      Call ${UN}RC_IsReparse
      ${If} $R9 = 1
        StrCpy $R9 0
        Return
      ${EndIf}
    ${EndIf}
    IntOp $R2 $R2 + 1
  ${LoopUntil} $R2 >= $R3
  StrCpy $R0 "${RC_HL}\$R1"
  Call ${UN}RC_IsReparse
  ${If} $R9 = 1
    StrCpy $R9 0
    Return
  ${EndIf}
  StrCpy $R9 1
FunctionEnd

; $R1 manifest line -> $R1 its path (third field) or "", $R8 its size (second field) or ""
; (uses $R2-$R4).
Function ${UN}RC_LinePath
  StrCpy $R8 ""
  ${Do}
    StrCpy $R2 $R1 1 -1
    ${If} $R2 == "$\r"
    ${OrIf} $R2 == "$\n"
      StrCpy $R1 $R1 -1
    ${Else}
      ${ExitDo}
    ${EndIf}
  ${Loop}
  StrCpy $R3 0
  StrCpy $R2 0
  ${Do}
    StrCpy $R4 $R1 2 $R2
    ${If} $R4 == ""
      StrCpy $R1 ""
      Return
    ${EndIf}
    ${If} $R4 == "  "
      ${If} $R3 = 1
        StrCpy $R8 $R1 $R2
      ${EndIf}
      IntOp $R2 $R2 + 2
      StrCpy $R1 $R1 "" $R2
      IntOp $R3 $R3 + 1
      ${If} $R3 = 2
        Return
      ${EndIf}
      StrCpy $R2 0
    ${Else}
      IntOp $R2 $R2 + 1
    ${EndIf}
  ${Loop}
FunctionEnd

; Open file $1 -> $R9 1 when the read position is at its end. FileRead reports the end of
; the file and a read error the same way; only the position tells them apart.
Function ${UN}RC_AtEnd
  FileSeek $1 0 CUR $R2
  FileSeek $1 0 END $R3
  StrCpy $R9 0
  ${If} $R2 == $R3
    StrCpy $R9 1
  ${EndIf}
FunctionEnd

; $R5 manifest file, $R7 path -> $R9 1 when listed. An unreadable manifest, or one whose
; reading stopped before its end, counts as "listed", so a read error never deletes a file
; of the new version.
Function ${UN}RC_ManifestHas
  StrCpy $R9 1
  ClearErrors
  FileOpen $1 "$R5" r
  ${If} ${Errors}
    Return
  ${EndIf}
  StrCpy $R9 0
  ${Do}
    ClearErrors
    FileRead $1 $R1
    ${If} ${Errors}
      ${ExitDo}
    ${EndIf}
    Call ${UN}RC_LinePath
    ${If} $R1 == $R7
      StrCpy $R9 1
      ${ExitDo}
    ${EndIf}
  ${Loop}
  ${If} $R9 = 0
    Call ${UN}RC_AtEnd
    ${If} $R9 = 0
      StrCpy $R9 1
    ${Else}
      StrCpy $R9 0
    ${EndIf}
  ${EndIf}
  FileClose $1
FunctionEnd

; $R7 relative path, $R8 size from the manifest -> $R9 1 when the file is absent or has
; exactly that size. A file that differs (changed or replaced by the user) or cannot be
; opened is not ours to delete.
Function ${UN}RC_SizeMatches
  StrCpy $R9 1
  ${IfNot} ${FileExists} "${RC_HL}\$R7"
    Return
  ${EndIf}
  StrCpy $R9 0
  ${If} $R8 == ""
    Return
  ${EndIf}
  ClearErrors
  FileOpen $1 "${RC_HL}\$R7" r
  ${If} ${Errors}
    Return
  ${EndIf}
  FileSeek $1 0 END $R4
  FileClose $1
  ${If} $R4 == $R8
    StrCpy $R9 1
  ${EndIf}
FunctionEnd

; $R7 relative path: removes its parent folders below "headless" while they are empty.
Function ${UN}RC_RemoveEmptyParents
  StrCpy $R3 $R7
  ${Do}
    StrLen $R4 $R3
    ${Do}
      IntOp $R4 $R4 - 1
      ${If} $R4 < 0
        ${ExitDo}
      ${EndIf}
      StrCpy $R2 $R3 1 $R4
      ${If} $R2 == "\"
        ${ExitDo}
      ${EndIf}
    ${Loop}
    ${If} $R4 < 1
      Return
    ${EndIf}
    StrCpy $R3 $R3 $R4
    RMDir "${RC_HL}\$R3"
  ${Loop}
FunctionEnd

; $R6 manifest whose files are deleted; $R5 manifest whose files are kept ("" = none).
Function ${UN}RC_RemoveListed
  ClearErrors
  FileOpen $0 "$R6" r
  ${If} ${Errors}
    Return
  ${EndIf}
  ${Do}
    ClearErrors
    FileRead $0 $R1
    ${If} ${Errors}
      ${ExitDo}
    ${EndIf}
    Call ${UN}RC_LinePath
    ${If} $R1 != ""
      StrCpy $R7 $R1
      Call ${UN}RC_SafeRel
      ${If} $R9 = 1
        Call ${UN}RC_SizeMatches
      ${EndIf}
      ${If} $R9 = 1
        StrCpy $R9 0
        ${If} $R5 != ""
          Call ${UN}RC_ManifestHas
        ${EndIf}
        ${If} $R9 = 0
          Delete "${RC_HL}\$R7"
          Call ${UN}RC_RemoveEmptyParents
        ${EndIf}
      ${EndIf}
    ${EndIf}
  ${Loop}
  FileClose $0
FunctionEnd

; $R1 program: deletes its aside copies (a still running one stays for the next run).
Function ${UN}RC_DeleteAsideProg
  StrCpy $R2 1
  ${Do}
    Delete "${RC_HL}\$R1.rc-old$R2"
    IntOp $R2 $R2 + 1
  ${LoopWhile} $R2 <= ${RC_HL_ASIDE_MAX}
FunctionEnd

Function ${UN}RC_DeleteAside
  !insertmacro RC_HL_EACH_PROGRAM ${UN}RC_DeleteAsideProg
FunctionEnd
!macroend

!insertmacro RC_HL_FUNCS ""
!insertmacro RC_HL_FUNCS "un."

; ── Installer ────────────────────────────────────────────────────────────────

; $R5 manifest -> $R9 1 when it opens, reads to its end and lists the bundle (every
; version ships it). Only then may it decide which old files go.
Function RC_ManifestComplete
  StrCpy $R9 0
  ClearErrors
  FileOpen $1 "$R5" r
  ${If} ${Errors}
    Return
  ${EndIf}
  StrCpy $R7 0
  ${Do}
    ClearErrors
    FileRead $1 $R1
    ${If} ${Errors}
      ${ExitDo}
    ${EndIf}
    Call RC_LinePath
    ${If} $R1 == "${RC_HL_BUNDLE}"
      StrCpy $R7 1
    ${EndIf}
  ${Loop}
  Call RC_AtEnd
  FileClose $1
  ${If} $R7 <> 1
    StrCpy $R9 0
  ${EndIf}
FunctionEnd

; Before anything is changed: links stop the installer; a running MCP server / API is
; reported. Yes ends exactly our programs; No continues and leaves them running (they keep
; the old version until their client restarts them); Cancel changes nothing. Silent mode
; (/S) takes No: the update goes through and nothing the user runs is ended.
Function RC_HeadlessPrepareInstall
  !insertmacro RC_HL_SAVE
  ${If} ${FileExists} "${RC_HL}\*.*"
    Call RC_HeadlessUnsafe
    ${If} $R9 = 1
      ${If} $LANGUAGE == 1031
        MessageBox MB_OK|MB_ICONSTOP "Der Ordner$\r$\n${RC_HL}$\r$\n(oder bin, node, printers darin) ist eine Verknüpfung. Aus Sicherheitsgründen bricht die Installation ab; es wurde nichts geändert." /SD IDOK
      ${Else}
        MessageBox MB_OK|MB_ICONSTOP "The folder$\r$\n${RC_HL}$\r$\n(or bin, node, printers inside it) is a link. For safety the installation stops; nothing was changed." /SD IDOK
      ${EndIf}
      Abort
    ${EndIf}
    Call RC_HeadlessInUse
    ${If} $R8 = 1
      ${If} $LANGUAGE == 1031
        MessageBox MB_YESNOCANCEL|MB_ICONQUESTION "Der RayCraft MCP-Server oder die API läuft noch (zum Beispiel, weil Claude Desktop geöffnet ist).$\r$\n$\r$\nJa: jetzt beenden und aktualisieren. Beendet werden nur die RayCraft-Programme aus$\r$\n${RC_HL}$\r$\n$\r$\nNein: weiterlaufen lassen und aktualisieren. Er arbeitet mit der alten Version weiter, bis das Programm, das ihn nutzt, neu gestartet wird.$\r$\n$\r$\nAbbrechen: nichts ändern." /SD IDNO IDYES rc_prep_stop IDNO rc_prep_done
      ${Else}
        MessageBox MB_YESNOCANCEL|MB_ICONQUESTION "The RayCraft MCP server or API is still running (for example because Claude Desktop is open).$\r$\n$\r$\nYes: end it now and update. Only the RayCraft programs from$\r$\n${RC_HL}$\r$\nare ended.$\r$\n$\r$\nNo: keep it running and update. It keeps working with the old version until the program using it is restarted.$\r$\n$\r$\nCancel: change nothing." /SD IDNO IDYES rc_prep_stop IDNO rc_prep_done
      ${EndIf}
      Abort
      rc_prep_stop:
      Call RC_HeadlessStop
    ${EndIf}
  ${EndIf}
  rc_prep_done:
  !insertmacro RC_HL_RESTORE
FunctionEnd

; $R1 program -> renamed to "<name>.rc-old<N>", $R5 = N ("" when the file is absent).
; A file that cannot be renamed (held open by another program): Retry/Cancel; Cancel
; (also in silent mode) aborts, and .onInstFailed puts back what was renamed.
Function RC_AsideProg
  rc_aside_retry:
  StrCpy $R5 ""
  StrCpy $R0 "${RC_HL}\$R1"
  ${IfNot} ${FileExists} "$R0"
    Return
  ${EndIf}
  StrCpy $R2 1
  ${Do}
    StrCpy $R3 "$R0.rc-old$R2"
    Delete "$R3"
    ${IfNot} ${FileExists} "$R3"
      ClearErrors
      Rename "$R0" "$R3"
      ${IfNot} ${Errors}
        StrCpy $R5 $R2
        Return
      ${EndIf}
      ${ExitDo}
    ${EndIf}
    IntOp $R2 $R2 + 1
  ${LoopWhile} $R2 <= ${RC_HL_ASIDE_MAX}
  ${If} $LANGUAGE == 1031
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Die Datei$\r$\n$R0$\r$\nist von einem anderen Programm gesperrt und kann nicht ersetzt werden. Bitte das Programm schließen und Wiederholen wählen.$\r$\n$\r$\nAbbrechen lässt die bisherige Version unverändert." /SD IDCANCEL IDRETRY rc_aside_retry
  ${Else}
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "The file$\r$\n$R0$\r$\nis locked by another program and cannot be replaced. Please close that program and choose Retry.$\r$\n$\r$\nCancel leaves the current version unchanged." /SD IDCANCEL IDRETRY rc_aside_retry
  ${EndIf}
  Abort
FunctionEnd

; Right before the template copies the new files: programs aside, old manifest kept.
Function RC_HeadlessSetAside
  !insertmacro RC_HL_SAVE
  StrCpy $RC_AsideNode ""
  StrCpy $RC_AsideCli ""
  StrCpy $RC_AsideMesh ""
  StrCpy $RC_AsideHive ""
  StrCpy $RC_AsideOldCli ""
  StrCpy $RC_AsideOldMesh ""
  InitPluginsDir
  ${If} ${FileExists} "${RC_HL}\*.*"
    StrCpy $R1 "node\node.exe"
    Call RC_AsideProg
    StrCpy $RC_AsideNode $R5
    StrCpy $R1 "bin\raycraft-cli.exe"
    Call RC_AsideProg
    StrCpy $RC_AsideCli $R5
    StrCpy $R1 "bin\raycraft-mesh-repair.exe"
    Call RC_AsideProg
    StrCpy $RC_AsideMesh $R5
    StrCpy $R1 "bin\raycraft-hive.exe"
    Call RC_AsideProg
    StrCpy $RC_AsideHive $R5
    ; Programs under the names before the rename go aside too. The new version does not
    ; ship them, so the cleanup after a successful copy deletes the aside copies; a failed
    ; installation puts them back (RC_HeadlessUndoAside).
    StrCpy $R1 "bin\dragonfruit-cli.exe"
    Call RC_AsideProg
    StrCpy $RC_AsideOldCli $R5
    StrCpy $R1 "bin\dragonfruit-mesh-repair.exe"
    Call RC_AsideProg
    StrCpy $RC_AsideOldMesh $R5
    ${If} ${FileExists} "${RC_HL}\MANIFEST.txt"
      CreateDirectory "$PLUGINSDIR\rcold"
      CopyFiles /SILENT /FILESONLY "${RC_HL}\MANIFEST.txt" "$PLUGINSDIR\rcold"
      ; Without this copy the cleanup after the update cannot tell old files from new ones
      ; (and later updates no longer can either): one more try, e.g. after a virus scanner.
      ${IfNot} ${FileExists} "$PLUGINSDIR\rcold\MANIFEST.txt"
        Sleep 1000
        CopyFiles /SILENT /FILESONLY "${RC_HL}\MANIFEST.txt" "$PLUGINSDIR\rcold"
      ${EndIf}
    ${EndIf}
  ${EndIf}
  !insertmacro RC_HL_RESTORE
FunctionEnd

!macro RC_HL_UNDO_ASIDE VAR REL
  ${If} ${VAR} != ""
    ${IfNot} ${FileExists} "${RC_HL}\${REL}"
      Rename "${RC_HL}\${REL}.rc-old${VAR}" "${RC_HL}\${REL}"
    ${EndIf}
  ${EndIf}
!macroend

Function RC_HeadlessUndoAside
  !insertmacro RC_HL_UNDO_ASIDE $RC_AsideNode "node\node.exe"
  !insertmacro RC_HL_UNDO_ASIDE $RC_AsideCli "bin\raycraft-cli.exe"
  !insertmacro RC_HL_UNDO_ASIDE $RC_AsideMesh "bin\raycraft-mesh-repair.exe"
  !insertmacro RC_HL_UNDO_ASIDE $RC_AsideHive "bin\raycraft-hive.exe"
  !insertmacro RC_HL_UNDO_ASIDE $RC_AsideOldCli "bin\dragonfruit-cli.exe"
  !insertmacro RC_HL_UNDO_ASIDE $RC_AsideOldMesh "bin\dragonfruit-mesh-repair.exe"
FunctionEnd

; Failed or cancelled installation: the old programs come back to their names.
Function .onInstFailed
  Call RC_HeadlessUndoAside
FunctionEnd

; After a successful copy: files the old version listed and the new one does not, and
; aside copies that no longer run.
Function RC_HeadlessCleanupInstall
  !insertmacro RC_HL_SAVE
  InitPluginsDir
  ${If} ${FileExists} "${RC_HL}\*.*"
    Call RC_HeadlessUnsafe
    ${If} $R9 = 0
      ${If} ${FileExists} "$PLUGINSDIR\rcold\MANIFEST.txt"
      ${AndIf} ${FileExists} "${RC_HL}\MANIFEST.txt"
        ; An incomplete new manifest would let files of the new version look old.
        StrCpy $R5 "${RC_HL}\MANIFEST.txt"
        Call RC_ManifestComplete
        ${If} $R9 <> 1
          ; One more try (a scanner may hold the freshly written file).
          Sleep 1000
          Call RC_ManifestComplete
        ${EndIf}
        ${If} $R9 = 1
          StrCpy $R6 "$PLUGINSDIR\rcold\MANIFEST.txt"
          Call RC_RemoveListed
        ${Else}
          ${If} $LANGUAGE == 1031
            DetailPrint "headless\MANIFEST.txt unvollständig: alte Dateien bleiben"
          ${Else}
            DetailPrint "headless\MANIFEST.txt incomplete: old files kept"
          ${EndIf}
        ${EndIf}
      ${EndIf}
      Call RC_DeleteAside
    ${EndIf}
  ${EndIf}
  !insertmacro RC_HL_RESTORE
FunctionEnd

; ── Uninstaller ──────────────────────────────────────────────────────────────

; Before anything is deleted. Yes (also silent mode /S) ends exactly our programs; No, a
; link or a program that does not end stops the uninstaller without any change.
Function un.RC_HeadlessPrepareUninstall
  !insertmacro RC_HL_SAVE
  InitPluginsDir
  ${If} ${FileExists} "${RC_HL}\*.*"
    Call un.RC_HeadlessUnsafe
    ${If} $R9 = 1
      ${If} $LANGUAGE == 1031
        MessageBox MB_OK|MB_ICONSTOP "Der Ordner$\r$\n${RC_HL}$\r$\n(oder bin, node, printers darin) ist eine Verknüpfung. Aus Sicherheitsgründen bricht die Deinstallation ab; es wurde nichts geändert." /SD IDOK
      ${Else}
        MessageBox MB_OK|MB_ICONSTOP "The folder$\r$\n${RC_HL}$\r$\n(or bin, node, printers inside it) is a link. For safety the uninstallation stops; nothing was changed." /SD IDOK
      ${EndIf}
      Abort
    ${EndIf}
    Call un.RC_HeadlessInUse
    ${If} $R8 = 1
      ${If} $LANGUAGE == 1031
        MessageBox MB_YESNO|MB_ICONQUESTION "Der RayCraft MCP-Server oder die API läuft noch (zum Beispiel, weil Claude Desktop geöffnet ist).$\r$\n$\r$\nJetzt beenden und deinstallieren? Beendet werden nur die RayCraft-Programme aus$\r$\n${RC_HL}$\r$\n$\r$\nNein bricht ab, ohne etwas zu ändern." /SD IDYES IDYES rc_unprep_stop
      ${Else}
        MessageBox MB_YESNO|MB_ICONQUESTION "The RayCraft MCP server or API is still running (for example because Claude Desktop is open).$\r$\n$\r$\nEnd it now and uninstall? Only the RayCraft programs from$\r$\n${RC_HL}$\r$\nare ended.$\r$\n$\r$\nNo cancels without changing anything." /SD IDYES IDYES rc_unprep_stop
      ${EndIf}
      Abort
      rc_unprep_stop:
      Call un.RC_HeadlessStop
      Call un.RC_HeadlessInUse
      ${If} $R8 = 1
        ${If} $LANGUAGE == 1031
          MessageBox MB_OK|MB_ICONSTOP "Der RayCraft MCP-Server bzw. die API ließ sich nicht beenden. Bitte Claude Desktop (oder das Programm, das ihn nutzt) schließen und es erneut versuchen. Es wurde nichts geändert." /SD IDOK
        ${Else}
          MessageBox MB_OK|MB_ICONSTOP "The RayCraft MCP server or API could not be ended. Please close Claude Desktop (or the program using it) and try again. Nothing was changed." /SD IDOK
        ${EndIf}
        Abort
      ${EndIf}
    ${EndIf}
    ${If} ${FileExists} "${RC_HL}\MANIFEST.txt"
      CreateDirectory "$PLUGINSDIR\rcman"
      CopyFiles /SILENT /FILESONLY "${RC_HL}\MANIFEST.txt" "$PLUGINSDIR\rcman"
    ${EndIf}
  ${EndIf}
  !insertmacro RC_HL_RESTORE
FunctionEnd

; After the template deleted the current files: whatever else this version listed, aside
; copies, the manifest itself, then empty folders. Foreign files and their folders stay.
Function un.RC_HeadlessCleanupUninstall
  !insertmacro RC_HL_SAVE
  InitPluginsDir
  ${If} ${FileExists} "${RC_HL}\*.*"
    Call un.RC_HeadlessUnsafe
    ${If} $R9 = 0
      ${If} ${FileExists} "$PLUGINSDIR\rcman\MANIFEST.txt"
        StrCpy $R6 "$PLUGINSDIR\rcman\MANIFEST.txt"
        StrCpy $R5 ""
        Call un.RC_RemoveListed
      ${EndIf}
      Call un.RC_DeleteAside
      Delete "${RC_HL}\MANIFEST.txt"
      RMDir "${RC_HL}\bin"
      RMDir "${RC_HL}\node"
      RMDir "${RC_HL}"
      RMDir "$INSTDIR"
    ${EndIf}
  ${EndIf}
  !insertmacro RC_HL_RESTORE
FunctionEnd
