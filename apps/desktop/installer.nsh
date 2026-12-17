; Open VFX Studio installer additions (electron-builder NSIS `include`).
;
; Uninstall removes what OVS downloaded for itself into its home (OVS_HOME, else %USERPROFILE%\.ovs, as the core):
; ffmpeg, uv, Python and the generator's environment, the agent adapters. It asks before removing downloaded AI
; models (large; slow to fetch again). Projects are never touched: they live wherever the user saved them. Settings
; and the recent list stay, so a reinstall feels the same. An update (the old version's uninstaller run by the new
; installer) removes nothing.
;
; An update (in-app: the updater runs this installer with --updated /S) must never leave OVS without a working core:
; - customInit: agent sessions reopen OVS from app.json when they find it closed (open_ovs, spawn_core.rs). One that
;   does mid-update holds files of the folder being replaced, the old uninstaller cannot move them away and the update
;   used to give up with nothing installed. So app.json is set aside while the update runs (agents then start a
;   headless core of their own), and put back in customInstall.
; - customInit also reads the updater's /D=<the running app's folder>: Node quotes a path with spaces and
;   electron-builder's /D= reader keeps the closing quote, dropped here (no folder ends with a quote).
; - customCheckAppRunning: closes what runs from the install folder before the old uninstaller moves it.
;   electron-builder's own check filters processes on $_.Path, which Get-CimInstance objects do not have in Windows
;   PowerShell 5.1: it never finds anything, so nothing was closed. ovs.exe processes are left running (agent
;   sessions' `ovs mcp` and the headless cores they start): Windows lets a running exe be moved within its drive, so
;   they block nothing, and the sessions keep working.
; - customUnInstallCheck: if the old version's uninstaller still fails, install over it rather than quit.

; app.json aside (the installer only; the app does the same before it runs the update).
!macro ovsAppJsonAside
  Push $R9
  ReadEnvStr $R9 OVS_HOME
  StrCmp $R9 "" 0 +2
    StrCpy $R9 "$PROFILE\.ovs"
  ${if} ${FileExists} "$R9\app.json"
    Delete "$R9\app.json.updating"
    Rename "$R9\app.json" "$R9\app.json.updating"
  ${endIf}
  Pop $R9
!macroend

!macro customInit
  StrCpy $0 $INSTDIR 1 -1
  ${if} $0 == '"'
    StrCpy $INSTDIR $INSTDIR -1
  ${endIf}
  ${if} ${isUpdated}
    !insertmacro ovsAppJsonAside
  ${endIf}
!macroend

; Inserted by electron-builder's CHECK_APP_RUNNING (installer and uninstaller). $PowerShellPath is set there.
!macro customCheckAppRunning
  Push $9
  Push $R7
  Push $R8
  System::Call 'kernel32::GetCurrentProcessId() i .r9'
  ${ifNot} ${Silent}
  ${andIfNot} ${isUpdated}
    nsExec::Exec `"$PowerShellPath" -NoProfile -NonInteractive -ExecutionPolicy Bypass -C "exit @(Get-CimInstance -ClassName Win32_Process | ? { $$_.ExecutablePath -and $$_.ExecutablePath.StartsWith('$INSTDIR\', 'OrdinalIgnoreCase') -and $$_.Name -ne 'ovs.exe' -and $$_.ProcessId -ne $9 }).Count"`
    Pop $R7
    ${if} $R7 != 0
      MessageBox MB_OKCANCEL|MB_ICONEXCLAMATION "$(appRunning)" IDOK +2
      Quit
    ${endIf}
  ${endIf}
  ; Close, look again; an OVS window an agent reopened meanwhile is closed too (and app.json set aside again, since
  ; it writes it back). At most ~15 s, then the install goes on.
  StrCpy $R8 0
  ovs_close_loop:
    !ifndef BUILD_UNINSTALLER
      ${if} ${isUpdated}
        !insertmacro ovsAppJsonAside
      ${endIf}
    !endif
    nsExec::Exec `"$PowerShellPath" -NoProfile -NonInteractive -ExecutionPolicy Bypass -C "$$p = @(Get-CimInstance -ClassName Win32_Process | ? { $$_.ExecutablePath -and $$_.ExecutablePath.StartsWith('$INSTDIR\', 'OrdinalIgnoreCase') -and $$_.Name -ne 'ovs.exe' -and $$_.ProcessId -ne $9 }); $$p | % { Stop-Process -Id $$_.ProcessId -Force -ErrorAction SilentlyContinue }; exit $$p.Count"`
    Pop $R7
    ${if} $R7 != 0
    ${andIf} $R8 < 15
      IntOp $R8 $R8 + 1
      Sleep 1000
      Goto ovs_close_loop
    ${endIf}
  Pop $R8
  Pop $R7
  Pop $9
!macroend

; In place of electron-builder's "uninstall failed: quit" (handleUninstallResult): the old uninstaller put back what it
; could not move, so installing over it updates every file that is free; an in-use leftover stays until it is free.
!macro customUnInstallCheck
  ${if} ${Errors}
    DetailPrint "Could not run the old version's uninstaller; installing over it."
  ${elseIf} $R0 != 0
    DetailPrint "The old version's uninstaller could not remove every file (code $R0); installing over it."
  ${endIf}
  ClearErrors
!macroend

!macro customInstall
  ${if} ${isUpdated}
    ReadEnvStr $R9 OVS_HOME
    StrCmp $R9 "" 0 +2
      StrCpy $R9 "$PROFILE\.ovs"
    ${if} ${FileExists} "$R9\app.json.updating"
      ${ifNot} ${FileExists} "$R9\app.json"
        Rename "$R9\app.json.updating" "$R9\app.json"
      ${else}
        Delete "$R9\app.json.updating"
      ${endIf}
    ${endIf}
    ; Versions before 0.1.6 renamed a running core in place; it goes once no agent session runs it.
    Delete "$INSTDIR\resources\ovs.exe.old"
  ${endIf}
!macroend


!macro customUnInstall
  ${ifNot} ${isUpdated}
    ReadEnvStr $R9 OVS_HOME
    StrCmp $R9 "" 0 +2
      StrCpy $R9 "$PROFILE\.ovs"
    RMDir /r "$R9\runtime"
    RMDir /r "$R9\engine"
    RMDir /r "$R9\agents"
    RMDir /r "$R9\tmp"
    IfFileExists "$R9\models\*.*" 0 ovs_no_models
      MessageBox MB_YESNO|MB_ICONQUESTION "Also delete the AI models Open VFX Studio downloaded?$\r$\n($R9\models)$\r$\n$\r$\nOpen VFX Studio가 내려받은 AI 모델도 삭제할까요?" /SD IDNO IDNO ovs_no_models
      RMDir /r "$R9\models"
    ovs_no_models:
  ${endIf}
!macroend
