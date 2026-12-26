!ifndef DF_RUNTIME_PREREQUISITE_NSH
!define DF_RUNTIME_PREREQUISITE_NSH

!include "LogicLib.nsh"
!include "nsDialogs.nsh"
!include "${__FILEDIR__}\..\windows-resources\runtime-version.nsh"
!addplugindir /x86-unicode "${__FILEDIR__}\..\windows-resources\nsis-plugins\x86-unicode"

!define DF_VC_SCRIPTS "${__FILEDIR__}\..\..\scripts"
!define DF_VC_PLUGIN_NOTICE "${__FILEDIR__}\..\windows-resources\nsis-plugins\InetC.txt"
!define DF_VC_LICENSE_URL "https://visualstudio.microsoft.com/license-terms/vs2026-ga-visualcpp-v14-redist-runtime/"
!define DF_VC_DOWNLOAD_URL "https://aka.ms/vc14/vc_redist.x64.exe"

Var DF_VC_Sufficient
Var DF_VC_Consent
Var DF_VC_ConsentCheckbox
Var DF_VC_Passive
Var DF_VC_ExitCode
Var DF_VC_Message
Var DF_VC_Text

; German (1031) or English text into VAR, by the installer language ($LANGUAGE).
!macro DF_VC_TXT VAR DE EN
  ${If} $LANGUAGE == 1031
    StrCpy ${VAR} "${DE}"
  ${Else}
    StrCpy ${VAR} "${EN}"
  ${EndIf}
!macroend

; Hooks are included before Tauri's welcome/reinstall pages. Obtain consent
; and satisfy the prerequisite before those pages can remove an old install.
; PREINSTALL rechecks it, including the silent path that skips custom pages.
Page custom DF_VcConsentPage DF_VcConsentLeave

; Check the actual native x64 DLL, not the x86 registry view or a lexicographic
; version string. This also rejects an old DLL awaiting replacement on reboot.
Function DF_CheckVcRuntime
  Push $0
  Push $1
  Push $2
  Push $3
  StrCpy $DF_VC_Sufficient 0
  ${IfNot} ${RunningX64}
    Goto df_vc_check_done
  ${EndIf}
  SetRegView 64
  ClearErrors
  ReadRegDWORD $0 HKLM "SOFTWARE\Microsoft\VisualStudio\14.0\VC\Runtimes\X64" "Installed"
  SetRegView lastused
  IfErrors df_vc_check_done
  IntCmp $0 1 0 df_vc_check_done df_vc_check_done
  ${DisableX64FSRedirection}
  ClearErrors
  GetDLLVersion "$WINDIR\System32\msvcp140.dll" $0 $1
  ${EnableX64FSRedirection}
  IfErrors df_vc_check_done
  IntOp $2 $0 >> 16
  IntOp $2 $2 & 0xFFFF
  IntCmp $2 ${DF_VC_MAJOR} 0 df_vc_check_done df_vc_check_ok
  IntOp $3 $0 & 0xFFFF
  IntCmp $3 ${DF_VC_MINOR} 0 df_vc_check_done df_vc_check_ok
  IntOp $2 $1 >> 16
  IntOp $2 $2 & 0xFFFF
  IntCmp $2 ${DF_VC_BUILD} 0 df_vc_check_done df_vc_check_ok
  IntOp $3 $1 & 0xFFFF
  IntCmp $3 ${DF_VC_REVISION} df_vc_check_ok df_vc_check_done df_vc_check_ok
  df_vc_check_ok:
    StrCpy $DF_VC_Sufficient 1
  df_vc_check_done:
  Pop $3
  Pop $2
  Pop $1
  Pop $0
FunctionEnd

Function DF_VcConsentPage
  Call DF_CheckVcRuntime
  ${If} $DF_VC_Sufficient = 1
    Abort
  ${EndIf}
  ClearErrors
  ${GetOptions} $CMDLINE "/P" $DF_VC_Passive
  ${IfNot} ${Errors}
    StrCpy $DF_VC_Passive 1
    Call DF_EnsureVcRuntime
  ${EndIf}
  ${If} ${Silent}
    Call DF_EnsureVcRuntime
  ${EndIf}
  !insertmacro DF_VC_TXT $DF_VC_Text "Ein separater Download von Microsoft wird benötigt." "A separate Microsoft download is required."
  !insertmacro DF_VC_TXT $DF_VC_Message "Voraussetzung Microsoft Visual C++" "Microsoft Visual C++ prerequisite"
  !insertmacro MUI_HEADER_TEXT "$DF_VC_Message" "$DF_VC_Text"
  nsDialogs::Create 1018
  Pop $0
  ${If} $0 == error
    StrCpy $DF_VC_ExitCode 1603
    !insertmacro DF_VC_TXT $DF_VC_Message "Die Zustimmung zur Microsoft-Voraussetzung kann nicht angezeigt werden. Bitte die x64-Laufzeit von ${DF_VC_DOWNLOAD_URL} installieren und das Setup erneut starten." "Unable to display Microsoft prerequisite consent. Install the x64 runtime from ${DF_VC_DOWNLOAD_URL}, then run setup again."
    Call DF_VcStop
  ${EndIf}
  !insertmacro DF_VC_TXT $DF_VC_Text "RayCraft benötigt Microsoft Visual C++ v14 Redistributable (x64) ${DF_VC_VERSION} oder neuer. Das Setup kann den offiziellen Installer direkt von Microsoft laden und still installieren. Dabei kann eine Administrator-Freigabe abgefragt werden." "RayCraft requires Microsoft Visual C++ v14 Redistributable (x64) ${DF_VC_VERSION} or newer. Setup can download the official installer directly from Microsoft and install it quietly. Administrator approval may be requested."
  ${NSD_CreateLabel} 0 0 100% 40u "$DF_VC_Text"
  Pop $0
  !insertmacro DF_VC_TXT $DF_VC_Text "Lizenzbedingungen von Microsoft für die Laufzeit lesen" "Read Microsoft's runtime license terms"
  ${NSD_CreateLink} 0 46u 100% 12u "$DF_VC_Text"
  Pop $0
  ${NSD_OnClick} $0 DF_VcOpenTerms
  !insertmacro DF_VC_TXT $DF_VC_Text "Das ist eigenständige Software von Microsoft und nicht Teil der AGPL-Lizenz von RayCraft. Das Setup startet Windows nicht automatisch neu." "This is separate Microsoft software, not part of RayCraft's AGPL license. Setup will not restart Windows automatically."
  ${NSD_CreateLabel} 0 65u 100% 25u "$DF_VC_Text"
  Pop $0
  !insertmacro DF_VC_TXT $DF_VC_Text "Ich akzeptiere die Lizenzbedingungen von Microsoft für die Laufzeit und bin einverstanden, dass die Voraussetzung geladen und installiert wird." "I accept Microsoft's runtime license terms and agree to download and install the prerequisite."
  ${NSD_CreateCheckbox} 0 96u 100% 30u "$DF_VC_Text"
  Pop $DF_VC_ConsentCheckbox
  ${If} $DF_VC_Consent = 1
    ${NSD_Check} $DF_VC_ConsentCheckbox
  ${EndIf}
  nsDialogs::Show
FunctionEnd

Function DF_VcOpenTerms
  Pop $0
  ExecShell "open" "${DF_VC_LICENSE_URL}"
FunctionEnd

Function DF_VcConsentLeave
  ${NSD_GetState} $DF_VC_ConsentCheckbox $DF_VC_Consent
  ${If} $DF_VC_Consent <> ${BST_CHECKED}
    !insertmacro DF_VC_TXT $DF_VC_Text "Bitte die Bedingungen von Microsoft akzeptieren, damit die Voraussetzung geladen wird, oder mit Abbrechen das Setup beenden. Sie können sie auch selbst von ${DF_VC_DOWNLOAD_URL} installieren." "Accept Microsoft's terms to download the prerequisite, or Cancel to exit setup. You can also install it yourself from ${DF_VC_DOWNLOAD_URL}."
    MessageBox MB_OK|MB_ICONINFORMATION "$DF_VC_Text"
    Abort
  ${EndIf}
  Call DF_EnsureVcRuntime
FunctionEnd

Function DF_VcStop
  DetailPrint "$DF_VC_Message"
  ; /S must never block on an error dialog. Tauri's /P (passive) is what the in-app update
  ; uses: the user is there, and without the message the installer would just vanish.
  ${IfNot} ${Silent}
    MessageBox MB_OK|MB_ICONEXCLAMATION "$DF_VC_Message"
  ${Else}
    System::Call 'kernel32::AttachConsole(i -1)i.r0'
    ${If} $0 <> 0
      System::Call 'kernel32::GetStdHandle(i -11)p.r0'
      FileWrite $0 "$DF_VC_Message$\r$\n"
    ${EndIf}
  ${EndIf}
  SetErrorLevel $DF_VC_ExitCode
  ; Unlike a successful section return, Quit cannot reach Tauri's finish-page
  ; RunMainBinary or .onInstSuccess /R auto-launch path.
  Quit
FunctionEnd

Function DF_EnsureVcRuntime
  Call DF_CheckVcRuntime
  ${If} $DF_VC_Sufficient = 1
    Return
  ${EndIf}
  ClearErrors
  ${GetOptions} $CMDLINE "/P" $DF_VC_Passive
  ${IfNot} ${Errors}
    StrCpy $DF_VC_Passive 1
  ${EndIf}
  ${If} ${Silent}
  ${OrIf} $DF_VC_Passive = 1
  ${OrIf} $DF_VC_Consent <> 1
    StrCpy $DF_VC_ExitCode 1603
    !insertmacro DF_VC_TXT $DF_VC_Message "Microsoft Visual C++ x64 ${DF_VC_VERSION} oder neuer wird benötigt. Bitte von ${DF_VC_DOWNLOAD_URL} installieren oder das RayCraft-Setup von Hand starten, um dem Download von Microsoft zuzustimmen. RayCraft wurde nicht geändert." "Microsoft Visual C++ x64 ${DF_VC_VERSION} or newer is required. Install it from ${DF_VC_DOWNLOAD_URL}, or run RayCraft setup by hand to consent to the Microsoft download. RayCraft was not changed."
    Call DF_VcStop
  ${EndIf}

  InitPluginsDir
  File "/oname=$PLUGINSDIR\verify-windows-runtime.ps1" "${DF_VC_SCRIPTS}\verify-windows-runtime.ps1"
  File "/oname=$PLUGINSDIR\InetC.txt" "${DF_VC_PLUGIN_NOTICE}"
  Delete "$PLUGINSDIR\VC_redist.x64.exe"
  !insertmacro DF_VC_TXT $DF_VC_Text "Lade die aktuelle Microsoft Visual C++ x64-Laufzeit (mindestens ${DF_VC_VERSION}) ..." "Downloading the latest Microsoft Visual C++ x64 runtime (minimum ${DF_VC_VERSION})..."
  DetailPrint "$DF_VC_Text"
  ; InetC uses WinINet TLS; NSISdl only supports HTTP. Never use /WEAKSECURITY.
  inetc::get /POPUP "Microsoft Visual C++" /CONNECTTIMEOUT 30 /RECEIVETIMEOUT 60 /NOCOOKIES "${DF_VC_DOWNLOAD_URL}" "$PLUGINSDIR\VC_redist.x64.exe" /END
  Pop $0
  ${If} $0 != "OK"
    Delete "$PLUGINSDIR\VC_redist.x64.exe"
    StrCpy $DF_VC_ExitCode 1603
    !insertmacro DF_VC_TXT $DF_VC_Message "Der Download der Microsoft-Voraussetzung ist fehlgeschlagen oder wurde abgebrochen: $0. Das RayCraft-Setup kann nicht weitermachen. Bitte die Laufzeit von ${DF_VC_DOWNLOAD_URL} installieren und das Setup erneut starten." "Microsoft prerequisite download failed or was canceled: $0. RayCraft setup cannot continue. Install the runtime from ${DF_VC_DOWNLOAD_URL}, then run setup again."
    Call DF_VcStop
  ${EndIf}

  !insertmacro DF_VC_TXT $DF_VC_Text "Prüfe die Microsoft-Signatur und die Mindestversion ..." "Verifying the Microsoft signature and minimum runtime version..."
  DetailPrint "$DF_VC_Text"
  ClearErrors
  ExecWait '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$PLUGINSDIR\verify-windows-runtime.ps1" -InstallerPath "$PLUGINSDIR\VC_redist.x64.exe" -MinimumVersion "${DF_VC_VERSION}"' $DF_VC_ExitCode
  ${If} ${Errors}
  ${OrIf} $DF_VC_ExitCode <> 0
    Delete "$PLUGINSDIR\VC_redist.x64.exe"
    StrCpy $DF_VC_ExitCode 1603
    !insertmacro DF_VC_TXT $DF_VC_Message "Die Microsoft-Voraussetzung ließ sich nicht prüfen. Nichts Heruntergeladenes wird ausgeführt. Bitte die Laufzeit von ${DF_VC_DOWNLOAD_URL} installieren und das Setup erneut starten." "The Microsoft prerequisite could not be verified. Nothing downloaded will be executed. Install the runtime from ${DF_VC_DOWNLOAD_URL}, then run setup again."
    Call DF_VcStop
  ${EndIf}

  !insertmacro DF_VC_TXT $DF_VC_Text "Installiere die geprüfte Microsoft-Voraussetzung (eine Administrator-Freigabe kann abgefragt werden) ..." "Installing the verified Microsoft prerequisite (administrator approval may be requested)..."
  DetailPrint "$DF_VC_Text"
  ; Microsoft's Burn bootstrapper requests elevation for its per-machine
  ; packages and waits for them. ExecWait observes its final result, including
  ; a declined UAC prompt. /norestart forbids an automatic reboot.
  ClearErrors
  ExecWait '"$PLUGINSDIR\VC_redist.x64.exe" /q /norestart' $DF_VC_ExitCode
  ${If} ${Errors}
    StrCpy $DF_VC_ExitCode 1603
  ${EndIf}
  Delete "$PLUGINSDIR\VC_redist.x64.exe"
  Call DF_CheckVcRuntime
  ${If} $DF_VC_ExitCode = 3010
    ; Stop before application files/COM registration and all launch callbacks.
    ; A successful runtime install is not yet a completed DragonFruit install.
    !insertmacro DF_VC_TXT $DF_VC_Message "Microsoft Visual C++ braucht einen Neustart von Windows. RayCraft wurde in diesem Lauf nicht installiert. Bitte Windows selbst neu starten und das RayCraft-Setup erneut ausführen." "Microsoft Visual C++ requires a Windows restart. RayCraft has not been installed by this run. Restart Windows yourself, then run RayCraft setup again."
    Call DF_VcStop
  ${EndIf}
  ${If} $DF_VC_ExitCode = 0
  ${OrIf} $DF_VC_ExitCode = 1638
    ${If} $DF_VC_Sufficient = 1
      !insertmacro DF_VC_TXT $DF_VC_Text "Microsoft Visual C++ x64 ist bereit." "Microsoft Visual C++ x64 prerequisite is ready."
      DetailPrint "$DF_VC_Text"
      Return
    ${EndIf}
  ${EndIf}
  !insertmacro DF_VC_TXT $DF_VC_Message "Die Installation der Microsoft-Voraussetzung ist fehlgeschlagen, wurde abgebrochen oder lieferte nicht die nötige x64-Laufzeit (Code $DF_VC_ExitCode). Bitte von ${DF_VC_DOWNLOAD_URL} installieren und das Setup erneut starten." "Microsoft prerequisite installation failed, was canceled, or did not provide the required x64 runtime (exit $DF_VC_ExitCode). Install it from ${DF_VC_DOWNLOAD_URL}, then run setup again."
  StrCpy $DF_VC_ExitCode 1603
  Call DF_VcStop
FunctionEnd

!endif
