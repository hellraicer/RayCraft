; NSIS installer hooks for RayCraft (based on DragonFruit).
; Referenced by bundle.windows.nsis.installerHooks in tauri.windows.conf.json.
;
; Provides:
;   - Dark-mode page backgrounds via WM_CTLCOLOR message handling
;   - Direct-from-Microsoft Visual C++ prerequisite deployment
;   - Headless MCP/API folder: in-use check before update/uninstall, only manifest-listed
;     files removed, running programs renamed aside with rollback (headless-hooks.nsh)
;   - VOXL thumbnail COM DLL registration (own CLSID, restores previous handler)
;   - Safe .voxl/.lumen association: a previous owner (e.g. DragonFruit) gets its
;     association back on uninstall, also after an update re-ran the installer.
;   - Uninstall leaves no empty ShellEx keys and no install-folder/language values behind
;     (only RayCraft's own values, keys only when empty); saves the installer language
;     for the uninstaller (two languages: English first = fallback, German).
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

; Deletes KEY only when it holds nothing: no subkey, no named value and no default value.
; ("DeleteRegKey /ifempty" alone checks subkeys only and would drop values.)
!macro RC_DELETE_KEY_IF_EMPTY ROOT KEY
  Push $0
  Push $1
  Push $2
  ClearErrors
  ReadRegStr $2 ${ROOT} "${KEY}" ""
  ${IfNot} ${Errors}
    StrCpy $2 "default"
  ${EndIf}
  EnumRegValue $0 ${ROOT} "${KEY}" 0
  EnumRegKey $1 ${ROOT} "${KEY}" 0
  ${If} $0 == ""
  ${AndIf} $1 == ""
  ${AndIf} $2 != "default"
    DeleteRegKey /ifempty ${ROOT} "${KEY}"
  ${EndIf}
  Pop $2
  Pop $1
  Pop $0
!macroend

; ── Page "already installed": preselect the recommended choice ────────────────
; Tauri's page checks its second choice when $ReinstallPageCheck is 2 (installer.nsi,
; PageReinstall). Only when upgrading is that choice the recommended "Do not uninstall";
; for the same version it means "uninstall", for a downgrade it is a disabled button
; (allowDowngrades false). So 2 is set only when the installed version is older, compared like the template
; (same registry value, SemverCompare). Runs once in .onGUIInit, before any page.
; The variable is declared by the template after this file, so the function body is
; inserted from the language file (nsis/languages/English.nsh), included after it.
!define MUI_CUSTOMFUNCTION_GUIINIT RC_ReinstallDefault
!macro RC_REINSTALL_DEFAULT_FUNCTION
Function RC_ReinstallDefault
  Push $0
  ${If} $ReinstallPageCheck == ""
    ReadRegStr $0 SHCTX "${UNINSTKEY}" "DisplayVersion"
    ${If} $0 != ""
      nsis_tauri_utils::SemverCompare "${VERSION}" $0
      Pop $0
      ${If} $0 = 1
        StrCpy $ReinstallPageCheck 2
      ${EndIf}
    ${EndIf}
  ${EndIf}
  Pop $0
FunctionEnd
!macroend

; ── Headless MCP/API (folder "$INSTDIR\headless") ────────────────────────────
; Update/uninstall rules (manifest-only deletion, links, renaming running programs
; aside, rollback): headless-hooks.nsh.
!include "${__FILEDIR__}\headless-hooks.nsh"

!macro NSIS_HOOK_PREINSTALL
  !if "${ARCH}" != "x64"
    !error "The RayCraft Visual C++ prerequisite supports x64 packages only."
  !endif
  ; Nothing old is deleted here: links/running MCP first (may abort without change), the
  ; template's own app check, then the programs go aside (.onInstFailed undoes it). Old
  ; files the new version no longer ships go only after the copy (POSTINSTALL).
  Call RC_HeadlessPrepareInstall
  !insertmacro CheckIfAppIsRunning "${MAINBINARYNAME}.exe" "${PRODUCTNAME}"
  Call DF_EnsureVcRuntime
  Call RC_HeadlessSetAside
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
  Push $1
  ReadRegStr $0 HKCU "Software\Classes\CLSID\${RC_THUMB_CLSID}\InProcServer32" ""
  ; Register the thumbnail provider (per-user, no elevation needed). The old DLL goes only
  ; when the new one registered (exit code 0) and the class now points at the new file;
  ; otherwise Explorer still uses the old one.
  StrCpy $1 ""
  ClearErrors
  ExecWait '"$SYSDIR\regsvr32.exe" /s "$INSTDIR\raycraft_voxl_thumbnail_com.dll"' $1
  ${If} ${Errors}
    StrCpy $1 "error"
  ${EndIf}
  ${If} $1 == "0"
  ${AndIf} $0 == "$INSTDIR\${RC_OLD_THUMB_DLL}"
    ReadRegStr $0 HKCU "Software\Classes\CLSID\${RC_THUMB_CLSID}\InProcServer32" ""
    ${If} $0 == "$INSTDIR\raycraft_voxl_thumbnail_com.dll"
      Delete "$INSTDIR\${RC_OLD_THUMB_DLL}"
    ${EndIf}
  ${ElseIf} $1 != "0"
    ${If} $LANGUAGE == 1031
      DetailPrint "regsvr32 raycraft_voxl_thumbnail_com.dll: $1 (alte Vorschau-DLL bleibt)"
    ${Else}
      DetailPrint "regsvr32 raycraft_voxl_thumbnail_com.dll: $1 (old thumbnail DLL kept)"
    ${EndIf}
  ${EndIf}
  Pop $1
  Pop $0
  ; The uninstaller takes its language from here (MUI_UNGETLANGUAGE); without it, two
  ; installer languages make it ask for one. Tauri's template never saves it.
  !ifdef MUI_LANGDLL_REGISTRY_ROOT & MUI_LANGDLL_REGISTRY_KEY & MUI_LANGDLL_REGISTRY_VALUENAME
    WriteRegStr "${MUI_LANGDLL_REGISTRY_ROOT}" "${MUI_LANGDLL_REGISTRY_KEY}" "${MUI_LANGDLL_REGISTRY_VALUENAME}" $LANGUAGE
  !endif
  Call RC_HeadlessCleanupInstall
  ; Notify Explorer so open windows pick up the new handler immediately
  System::Call 'shell32::SHChangeNotify(i 0x8000000, i 0, p 0, p 0)'
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  Call un.RC_HeadlessPrepareUninstall
  ReadRegStr $RC_VoxlOwnerAtUninstall SHCTX "Software\Classes\.voxl" ""
  ReadRegStr $RC_LumenOwnerAtUninstall SHCTX "Software\Classes\.lumen" ""
  ; Restores the previous thumbnail handler where the key still points at us.
  ExecWait '"$SYSDIR\regsvr32.exe" /s /u "$INSTDIR\raycraft_voxl_thumbnail_com.dll"'
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ; The template deleted the current files one by one; remove what else the installed
  ; manifest lists (never other files), once RayCraft itself is gone.
  ${IfNot} ${FileExists} "$INSTDIR\${MAINBINARYNAME}.exe"
    Call un.RC_HeadlessCleanupUninstall
  ${EndIf}
  ; regsvr32 /u (PREUNINSTALL) removes the handler subkey but leaves "ShellEx" behind.
  ; Only empty keys go; a handler of another program keeps its key. Before
  ; RC_RESTORE_OWNER, which removes the extension key only when it is empty.
  !insertmacro RC_DELETE_KEY_IF_EMPTY HKCU "Software\Classes\.voxl\ShellEx"
  !insertmacro RC_DELETE_KEY_IF_EMPTY HKCU "Software\Classes\.lumen\ShellEx"
  !insertmacro RC_DELETE_KEY_IF_EMPTY HKCU "Software\Classes\SystemFileAssociations\.voxl\ShellEx"
  !insertmacro RC_DELETE_KEY_IF_EMPTY HKCU "Software\Classes\SystemFileAssociations\.voxl"
  !insertmacro RC_DELETE_KEY_IF_EMPTY HKCU "Software\Classes\SystemFileAssociations\.lumen\ShellEx"
  !insertmacro RC_DELETE_KEY_IF_EMPTY HKCU "Software\Classes\SystemFileAssociations\.lumen"
  ; The DLL also registers the handler under the ProgID "VoxlFile" (shellex); its
  ; unregister removes only the leaf. Innermost first, empty keys only.
  !insertmacro RC_DELETE_KEY_IF_EMPTY HKCU "Software\Classes\VoxlFile\shellex"
  !insertmacro RC_DELETE_KEY_IF_EMPTY HKCU "Software\Classes\VoxlFile"
  ; Install folder and language: the template removes them only with "delete app data".
  ; Not during an update and not while RayCraft is still there (the next install reads
  ; the folder; it rewrites both). Only RayCraft's two values, then the keys if empty.
  ${If} $UpdateMode <> 1
  ${AndIfNot} ${FileExists} "$INSTDIR\${MAINBINARYNAME}.exe"
    DeleteRegValue SHCTX "${MANUPRODUCTKEY}" ""
    DeleteRegValue HKCU "${MANUPRODUCTKEY}" "Installer Language"
    !insertmacro RC_DELETE_KEY_IF_EMPTY SHCTX "${MANUPRODUCTKEY}"
    !insertmacro RC_DELETE_KEY_IF_EMPTY SHCTX "${MANUKEY}"
    !insertmacro RC_DELETE_KEY_IF_EMPTY HKCU "${MANUPRODUCTKEY}"
    !insertmacro RC_DELETE_KEY_IF_EMPTY HKCU "${MANUKEY}"
  ${EndIf}
  !insertmacro RC_RESTORE_OWNER "voxl" "${RC_VOXL_CLASS}" $RC_VoxlOwnerAtUninstall
  !insertmacro RC_RESTORE_OWNER "lumen" "${RC_LUMEN_CLASS}" $RC_LumenOwnerAtUninstall
  System::Call 'shell32::SHChangeNotify(i 0x8000000, i 0, p 0, p 0)'
!macroend
