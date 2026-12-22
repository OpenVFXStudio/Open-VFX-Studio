; Open VFX Studio installer additions (electron-builder NSIS `include`).
;
; Uninstall removes what OVS downloaded for itself into its home (OVS_HOME, else %USERPROFILE%\.ovs, as the core):
; uv, Python and the generator's environment, the ffmpeg of versions up to 0.1.9, the agent adapters. It asks before removing downloaded AI
; models (large; slow to fetch again), wherever the user keeps them: `ovs models-folder` knows the folder, and deletes
; only what OVS put there (crates/ovs-core/src/models/folder_remove.rs). Projects are never touched: they live wherever the user saved them. Settings
; and the recent list stay, so a reinstall feels the same. An update (the old version's uninstaller run by the new
; installer) removes nothing.
;
; An update (in-app: the updater runs this installer with --updated /S /D=<the running app's folder>) must never leave
; OVS without a working core. It runs the old version's uninstaller first, which moves every file of the folder away
; and, when one is held by a running program, puts them back and fails; electron-builder then quit with nothing
; installed. The usual holder: an OVS window that an agent session reopened from app.json (open_ovs, spawn_core.rs)
; right after OVS closed for the update. electron-builder's own "close the running app" check looks only once, and its
; `(...).Count -gt 0` is $null for a single match in Windows PowerShell 5.1.
; - customInit: on an update, app.json is set aside (agents then start a headless core of their own) and put back in
;   customInstall; the registry's install folder becomes this one, because the old uninstaller is run on the folder
;   the registry names (another install of OVS would be removed otherwise); a core that 0.1.5 renamed in place is
;   copied back first, so stopping early still leaves a working OVS.
; - customCheckAppRunning: closes the app's own windows running from this folder, gently first, looking again until
;   none is left. Agents' ovs.exe processes (ovs mcp, headless cores) and the tools they run (chrome-headless-shell,
;   esbuild) keep running: a running exe can be moved within its drive.
; - customUnInstallCheck: if the old version's uninstaller still fails, install over it rather than quit.

; Our own question in the installer's language (build.mjs writes it from src/installerWords.ts).
!include "${__FILEDIR__}\build\installer-words.nsh"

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
  ; The updater's /D=<folder>: Node quotes an argument with spaces, and electron-builder's /D= reader (GetDParameter)
  ; takes everything after "/D=" to the end of the command line, closing quote included. So /D= must stay the last
  ; argument (electron-updater puts it last, followed only by --package-file, which the nsis-web target alone uses), and
  ; the quote is dropped here (no folder ends with a quote).
  StrCpy $0 $INSTDIR 1 -1
  ${if} $0 == '"'
    StrCpy $INSTDIR $INSTDIR -1
  ${endIf}
  ${if} ${isUpdated}
    !insertmacro ovsAppJsonAside
    WriteRegStr SHELL_CONTEXT "${INSTALL_REGISTRY_KEY}" InstallLocation "$INSTDIR"
    ${if} ${FileExists} "$INSTDIR\resources\ovs.exe.old"
    ${andIfNot} ${FileExists} "$INSTDIR\resources\ovs.exe"
      CopyFiles /SILENT "$INSTDIR\resources\ovs.exe.old" "$INSTDIR\resources\ovs.exe"
    ${endIf}
  ${endIf}
!macroend

; Inserted by electron-builder's CHECK_APP_RUNNING (installer and uninstaller), which sets $PowerShellPath. nsExec
; gives "error" (or "timeout") when PowerShell cannot run: then there is no check and no waiting.
!macro customCheckAppRunning
  Push $9
  Push $R7
  Push $R8
  System::Call 'kernel32::GetCurrentProcessId() i .r9'
  ; The app's exe goes to PowerShell in the environment: a path with an apostrophe would end a quoted string.
  System::Call 'kernel32::SetEnvironmentVariable(t "OVS_APP_EXE", t "$INSTDIR\${APP_EXECUTABLE_FILENAME}") i'
  ${ifNot} ${Silent}
  ${andIfNot} ${isUpdated}
    nsExec::Exec `"$PowerShellPath" -NoProfile -NonInteractive -ExecutionPolicy Bypass -C "exit @(Get-CimInstance -ClassName Win32_Process | ? { $$_.ExecutablePath -eq $$env:OVS_APP_EXE -and $$_.ProcessId -ne $9 }).Count"`
    Pop $R7
    ${if} $R7 != 0
    ${andIf} $R7 != "error"
    ${andIf} $R7 != "timeout"
      MessageBox MB_OKCANCEL|MB_ICONEXCLAMATION "$(appRunning)" IDOK +2
      Quit
    ${endIf}
  ${endIf}
  ; Ask its windows to close (OVS saves and stops its core), then force what is left; look again, since an agent may
  ; reopen OVS meanwhile (and app.json goes aside again: a reopened OVS writes it back). At most ~15 s, then on.
  nsExec::Exec `"$PowerShellPath" -NoProfile -NonInteractive -ExecutionPolicy Bypass -C "$$p = @(Get-CimInstance -ClassName Win32_Process | ? { $$_.ExecutablePath -eq $$env:OVS_APP_EXE -and $$_.ProcessId -ne $9 }); $$p | % { try { [void](Get-Process -Id $$_.ProcessId -ErrorAction Stop).CloseMainWindow() } catch {} }; exit $$p.Count"`
  Pop $R7
  ${if} $R7 == "error"
  ${orIf} $R7 == "timeout"
    Goto ovs_check_done
  ${endIf}
  ${if} $R7 != 0
    Sleep 3000
  ${endIf}
  StrCpy $R8 0
  ovs_close_loop:
    !ifndef BUILD_UNINSTALLER
      ${if} ${isUpdated}
        !insertmacro ovsAppJsonAside
      ${endIf}
    !endif
    nsExec::Exec `"$PowerShellPath" -NoProfile -NonInteractive -ExecutionPolicy Bypass -C "$$p = @(Get-CimInstance -ClassName Win32_Process | ? { $$_.ExecutablePath -eq $$env:OVS_APP_EXE -and $$_.ProcessId -ne $9 }); $$p | % { Stop-Process -Id $$_.ProcessId -Force -ErrorAction SilentlyContinue }; exit $$p.Count"`
    Pop $R7
    ${if} $R7 != 0
    ${andIf} $R7 != "error"
    ${andIf} $R7 != "timeout"
    ${andIf} $R8 < 15
      IntOp $R8 $R8 + 1
      Sleep 1000
      Goto ovs_close_loop
    ${endIf}
  ovs_check_done:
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

; The first lines of the file `ovs models-folder` wrote, into VAR.
!macro ovsReadLines VAR
  Push $R0
  Push $R1
  StrCpy ${VAR} ""
  ClearErrors
  FileOpen $R0 "$PLUGINSDIR\models.txt" r
  ${ifNot} ${Errors}
    ${do}
      FileReadUTF16LE $R0 $R1
      ${if} ${Errors}
        ${break}
      ${endIf}
      StrCpy ${VAR} "${VAR}$R1"
    ${loop}
    FileClose $R0
  ${endIf}
  ClearErrors
  Pop $R1
  Pop $R0
!macroend

!macro customUnInstall
  ${ifNot} ${isUpdated}
    ReadEnvStr $R9 OVS_HOME
    StrCmp $R9 "" 0 +2
      StrCpy $R9 "$PROFILE\.ovs"
    ; The class Windows starts for a click on a notification (src/identity.ts), when it is this install's.
    ReadRegStr $R8 HKCU "Software\Classes\CLSID\{6B0B8D0C-6C0F-4C0B-9A55-0D8E7C1B52A1}\LocalServer32" ""
    StrCmp $R8 "$INSTDIR\${APP_EXECUTABLE_FILENAME}" 0 +2
      DeleteRegKey HKCU "Software\Classes\CLSID\{6B0B8D0C-6C0F-4C0B-9A55-0D8E7C1B52A1}"
    RMDir /r "$R9\runtime"
    RMDir /r "$R9\engine"
    RMDir /r "$R9\agents"
    RMDir /r "$R9\tmp"
    ; 0: there are models, in the folders the file names. 4: they are on a drive that is not connected.
    ; The core cannot run (not a number): nothing is deleted.
    InitPluginsDir
    nsExec::Exec '"$INSTDIR\resources\ovs.exe" models-folder --text "$PLUGINSDIR\models.txt"'
    Pop $R7
    StrCmp $R7 "4" ovs_models_stayed
    StrCmp $R7 "0" 0 ovs_no_models
      !insertmacro ovsReadLines $R6
      !insertmacro ovsAskDeleteModels $R8
      MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "$R8$\r$\n$\r$\n$R6" /SD IDNO IDNO ovs_no_models
      nsExec::Exec '"$INSTDIR\resources\ovs.exe" models-folder --text "$PLUGINSDIR\models.txt" --delete'
      Pop $R7
      StrCmp $R7 "0" 0 ovs_models_stayed
      ; What an agent made cannot be downloaded again: a question of its own, which names it.
      nsExec::Exec '"$INSTDIR\resources\ovs.exe" models-folder --text "$PLUGINSDIR\models.txt" --made'
      Pop $R7
      StrCmp $R7 "0" 0 ovs_no_models
      !insertmacro ovsReadLines $R6
      !insertmacro ovsAskDeleteMade $R8
      MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "$R8$\r$\n$\r$\n$R6" /SD IDNO IDNO ovs_no_models
      nsExec::Exec '"$INSTDIR\resources\ovs.exe" models-folder --text "$PLUGINSDIR\models.txt" --made --delete'
      Pop $R7
      StrCmp $R7 "0" ovs_no_models
      ovs_models_stayed:
        !insertmacro ovsReadLines $R6
        !insertmacro ovsSayModelsStayed $R8
        MessageBox MB_OK|MB_ICONINFORMATION "$R8$\r$\n$\r$\n$R6" /SD IDOK
    ovs_no_models:
  ${endIf}
!macroend
