; Open VFX Studio installer additions (electron-builder NSIS `include`).
;
; Uninstall removes what OVS downloaded for itself into its home (OVS_HOME, else %USERPROFILE%\.ovs, as the core):
; ffmpeg, uv, Python and the generator's environment, the agent adapters. It asks before removing downloaded AI
; models (large; slow to fetch again). Projects are never touched: they live wherever the user saved them. Settings
; and the recent list stay, so a reinstall feels the same. An update (the old version's uninstaller run by the new
; installer) removes nothing.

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
