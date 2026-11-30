; PhoLink installer for Windows.
; Built in CI from the repository root:
;   makensis /DVERSION=<x.y.z> scripts\packaging\agent-installer.nsi
; expecting the command-line agent (pholink.exe, FFmpeg and MSVC runtime
; DLLs) in .\pholink\ and the approval helper (windeployqt'ed) in
; .\pholink-helper\.
;
; The agent runs as the PhoLinkService Windows service (as SYSTEM in the
; console session, agent/src/win_service.rs), installed and started here. The
; tray and window (pholink-helper.exe, Qt) start at logon. Devices are
; added by an administrator, in the window or with pholink.exe --system pair.

!include "MUI2.nsh"

!ifndef VERSION
  !define VERSION "0.0.0"
!endif

!define APP     "PhoLink"
!define EXE     "pholink.exe"
!define UNINST  "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP}"

Name "${APP}"
; One LZMA stream over all files: about a third smaller than the default.
SetCompressor /SOLID lzma
OutFile "..\..\pholink-installer.exe"
InstallDir "$PROGRAMFILES64\${APP}"
InstallDirRegKey HKLM "Software\${APP}" "InstallDir"
RequestExecutionLevel admin
Unicode true

!define MUI_ABORTWARNING
!define MUI_ICON   "..\..\agent\icons\icon.ico"
!define MUI_UNICON "..\..\agent\icons\icon.ico"
!define MUI_FINISHPAGE_TEXT "PhoLink runs as a Windows service and starts with the computer.$\r$\n$\r$\nNext: open PhoLink (the bowl near the clock, or the Start menu) and choose $\"Let another device control this computer$\".$\r$\n$\r$\nSettings and log: %ProgramData%\PhoLink."

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_LICENSE "..\..\LICENSE"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"


; The agent's Windows service (PhoLinkService, `--install-service`, see
; agent/src/win_service.rs) runs the program from its install folder, which
; keeps the files in use. An install (also the app's silent update, `/S`)
; stops it before copying and starts it again afterwards when it was running.
Var ServiceWasRunning
Var ServiceExisted

; ---- Safe install / uninstall -------------------------------------------------
; The uninstaller removes only what the installer put there (install.log), never a
; whole folder, so a mistaken install folder cannot lose the user's own files.
Var LogFile

; An existing install folder must be empty or a previous install of this app
; (uninstaller + main exe). Result in $InstDirOk.
Var InstDirOk
Function CheckInstDir
  Push $0
  Push $1
  StrCpy $InstDirOk 1
  IfFileExists "$INSTDIR\*.*" 0 cid_done
  IfFileExists "$INSTDIR\uninstall.exe" 0 cid_scan
  IfFileExists "$INSTDIR\${EXE}" cid_done cid_scan
  cid_scan:
  FindFirst $0 $1 "$INSTDIR\*.*"
  cid_loop:
    StrCmp $1 "" cid_empty
    StrCmp $1 "." cid_next
    StrCmp $1 ".." cid_next
    FindClose $0
    StrCpy $InstDirOk 0
    Goto cid_done
  cid_next:
    FindNext $0 $1
    Goto cid_loop
  cid_empty:
    FindClose $0
  cid_done:
  Pop $1
  Pop $0
FunctionEnd

Function .onVerifyInstDir
  Call CheckInstDir
  StrCmp $InstDirOk 1 +2
    Abort
FunctionEnd

; Writes every file ("F|rel") and folder ("D|rel", after its contents) under
; $INSTDIR\<rel> to the log. Argument on the stack: rel ("" for the root).
Function LogDir
  Exch $R0
  Push $R1
  Push $R2
  Push $R3
  Push $R4
  StrCpy $R3 "$INSTDIR"
  StrCmp $R0 "" +2
    StrCpy $R3 "$INSTDIR\$R0"
  FindFirst $R1 $R2 "$R3\*.*"
  ld_loop:
    StrCmp $R2 "" ld_end
    StrCmp $R2 "." ld_next
    StrCmp $R2 ".." ld_next
    StrCpy $R4 "$R2"
    StrCmp $R0 "" +2
      StrCpy $R4 "$R0\$R2"
    IfFileExists "$R3\$R2\*.*" ld_dir ld_file
  ld_dir:
    Push $R4
    Call LogDir
    Goto ld_next
  ld_file:
    StrCmp $R4 "install.log" ld_next
    StrCmp $R4 "uninstall.exe" ld_next
    FileWrite $LogFile "F|$R4$\n"
  ld_next:
    FindNext $R1 $R2
    Goto ld_loop
  ld_end:
  FindClose $R1
  StrCmp $R0 "" +2
    FileWrite $LogFile "D|$R0$\n"
  Pop $R4
  Pop $R3
  Pop $R2
  Pop $R1
  Pop $R0
FunctionEnd

; 1 on the stack if the log path is unsafe (absolute, drive, or ..), else 0.
Function un.BadRel
  Exch $R0
  Push $R1
  Push $R2
  StrCpy $R1 0
  StrCpy $R2 $R0 1
  StrCmp $R2 "" br_bad
  StrCmp $R2 "\" br_bad
  StrCmp $R2 "/" br_bad
  br_loop:
    StrCpy $R2 $R0 2 $R1
    StrCmp $R2 ".." br_bad
    StrCpy $R2 $R0 1 $R1
    StrCmp $R2 "" br_good
    StrCmp $R2 ":" br_bad
    IntOp $R1 $R1 + 1
    Goto br_loop
  br_bad:
    StrCpy $R0 1
    Goto br_end
  br_good:
    StrCpy $R0 0
  br_end:
  Pop $R2
  Pop $R1
  Exch $R0
FunctionEnd

Section "PhoLink (service)" SecAgent
  SectionIn RO
  ; Shortcuts for everybody, also on an upgrade (and gone for everybody).
  SetShellVarContext all
  Call CheckInstDir
  StrCmp $InstDirOk 1 +3
    MessageBox MB_OK|MB_ICONSTOP "The install folder $INSTDIR is not empty and is not a previous install. Choose an empty folder." /SD IDOK
    Abort
  ; Only below Program Files, where nobody but an administrator can have made
  ; the folder, or one above it, beforehand: what is in it runs as SYSTEM.
  ; (Looked at before anything is stopped.)
  StrLen $0 "$PROGRAMFILES64\"
  StrCpy $1 $INSTDIR $0
  StrCmp $1 "$PROGRAMFILES64\" 0 dir_bad
  StrCpy $0 0
  dir_dots:
    StrCpy $1 $INSTDIR 2 $0
    StrCmp $1 "" dir_ok
    StrCmp $1 ".." dir_bad
    IntOp $0 $0 + 1
    Goto dir_dots
  dir_bad:
    MessageBox MB_OK|MB_ICONSTOP "PhoLink runs as a service, so it has to be installed in a folder below $PROGRAMFILES64. If it was installed elsewhere before, uninstall it there first (its settings are kept)." /SD IDOK
    Abort
  dir_ok:
  ; Stop the agent service (if installed and running) so its files can be replaced.
  StrCpy $ServiceWasRunning 0
  StrCpy $ServiceExisted 0
  nsExec::Exec 'sc query PhoLinkService'
  Pop $0
  StrCmp $0 0 0 +2
    StrCpy $ServiceExisted 1
  nsExec::Exec 'net stop PhoLinkService'
  Pop $0
  StrCmp $0 0 0 svc_not_running
    StrCpy $ServiceWasRunning 1
  svc_not_running:
  ; Replace a running copy on upgrade.
  nsExec::Exec 'taskkill /IM "${EXE}" /F'
  nsExec::Exec 'taskkill /IM "pholink-helper.exe" /F'

  ; A first install: settings found already may be another user's plant (any
  ; user can create a folder there, and keep it open). Set aside, not used.
  StrCmp $ServiceExisted 1 data_ok
    IfFileExists "$APPDATA\PhoLink\*.*" 0 data_ok
    System::Call 'kernel32::GetTickCount()i.r0'
    ClearErrors
    Rename "$APPDATA\PhoLink" "$APPDATA\PhoLink.old.$0"
    IfErrors 0 data_ok
      MessageBox MB_OK|MB_ICONSTOP "The folder $APPDATA\PhoLink exists and is in use. Close what uses it, delete it, and install again." /SD IDOK
      Abort
  data_ok:

  ; Restricted before anything is in it.
  SetOutPath "$INSTDIR"
  ; The service runs this folder's exe as SYSTEM and the approval channel
  ; trusts its folder: only SYSTEM and Administrators may change it, even
  ; when a custom folder was chosen (/D=).
  nsExec::ExecToLog 'icacls "$INSTDIR" /inheritance:r /grant:r *S-1-5-18:(OI)(CI)F *S-1-5-32-544:(OI)(CI)F *S-1-5-32-545:(OI)(CI)RX'
  Pop $0
  StrCmp $0 0 +2 0
    Abort "Could not restrict access to $INSTDIR"
  File /r "..\..\pholink\*"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  WriteRegStr HKLM "Software\${APP}" "InstallDir" "$INSTDIR"

  CreateDirectory "$SMPROGRAMS\${APP}"
  CreateShortcut "$SMPROGRAMS\${APP}\Uninstall ${APP}.lnk" "$INSTDIR\uninstall.exe"
  File /r "..\..\pholink-helper\*"
  ; Started at logon for every user, unelevated in each user's own session;
  ; users can turn it off in Task Manager's Startup apps.
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Run" "PhoLinkHelper" '"$INSTDIR\pholink-helper.exe"'
  CreateShortcut "$SMPROGRAMS\${APP}\${APP}.lnk" "$INSTDIR\pholink-helper.exe" "--show"

  ; The page and the media, on networks the person trusts: not on "Public"
  ; ones (a cafe). No other port, and nothing of the program beyond these.
  nsExec::Exec 'netsh advfirewall firewall delete rule name="${APP}"'
  nsExec::Exec 'netsh advfirewall firewall add rule name="${APP}" dir=in action=allow program="$INSTDIR\${EXE}" profile=private,domain protocol=TCP localport=6868 enable=yes'
  Pop $0
  StrCmp $0 0 +2 0
    DetailPrint "The firewall rule for the page could not be added ($0)"
  nsExec::Exec 'netsh advfirewall firewall add rule name="${APP}" dir=in action=allow program="$INSTDIR\${EXE}" profile=private,domain protocol=UDP localport=6868-6888 enable=yes'
  Pop $0
  StrCmp $0 0 +2 0
    DetailPrint "The firewall rule for the media could not be added ($0)"
SectionEnd

Section "-Service and records"
  ; Record what was installed so the uninstaller removes exactly that.
  FileOpen $LogFile "$INSTDIR\install.log" w
  Push ""
  Call LogDir
  FileClose $LogFile

  WriteRegStr HKLM "${UNINST}" "DisplayName" "${APP}"
  WriteRegStr HKLM "${UNINST}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKLM "${UNINST}" "Publisher" "PhoLink"
  WriteRegStr HKLM "${UNINST}" "DisplayIcon" '"$INSTDIR\${EXE}"'
  WriteRegStr HKLM "${UNINST}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKLM "${UNINST}" "URLInfoAbout" "https://github.com/VoidThrum/pholink"
  WriteRegDWORD HKLM "${UNINST}" "NoModify" 1
  WriteRegDWORD HKLM "${UNINST}" "NoRepair" 1

  ; The service: created on a first install (start at boot, started now), on
  ; an upgrade only started again when it was running (an administrator may
  ; have stopped it on purpose).
  StrCmp $ServiceExisted 1 svc_upgrade
    nsExec::ExecToLog '"$INSTDIR\${EXE}" --install-service'
    Pop $0
    StrCmp $0 0 +2
      MessageBox MB_OK|MB_ICONEXCLAMATION "The PhoLink service could not be installed (exit code $0). Run $\"$INSTDIR\${EXE}$\" --install-service from an elevated prompt." /SD IDOK
    Goto svc_done
  svc_upgrade:
  StrCmp $ServiceWasRunning 1 0 svc_done
    nsExec::Exec 'net start PhoLinkService'
    Pop $0
  svc_done:

  ; The helper for the person installing, now (unelevated, through Explorer);
  ; everyone else gets it at their next logon.
  ; Through the Start menu's entry: that one brings its window.
  IfSilent +2
    Exec '"$WINDIR\explorer.exe" "$SMPROGRAMS\${APP}\${APP}.lnk"'
SectionEnd

Section "Uninstall"
  SetShellVarContext all
  ; The service first (it runs the program from this folder).
  nsExec::ExecToLog '"$INSTDIR\${EXE}" --uninstall-service'
  nsExec::Exec 'taskkill /IM "${EXE}" /F'
  nsExec::Exec 'taskkill /IM "pholink-helper.exe" /F'
  DeleteRegValue HKLM "Software\Microsoft\Windows\CurrentVersion\Run" "PhoLinkHelper"
  nsExec::Exec 'netsh advfirewall firewall delete rule name="${APP}"'

  Delete "$SMPROGRAMS\${APP}\${APP}.lnk"
  Delete "$SMPROGRAMS\${APP}\Uninstall ${APP}.lnk"
  RMDir "$SMPROGRAMS\${APP}"
  Delete "$DESKTOP\${APP}.lnk"

  DeleteRegKey HKLM "${UNINST}"
  DeleteRegKey HKLM "Software\${APP}"
  ; Remove what the installer recorded, then the folder only if it is now empty.
  IfFileExists "$INSTDIR\install.log" 0 un_nolog
  FileOpen $0 "$INSTDIR\install.log" r
  un_loop:
    FileRead $0 $1
    StrCmp $1 "" un_done
  un_trim:
    StrCpy $2 $1 1 -1
    StrCmp $2 "$\n" un_cut
    StrCmp $2 "$\r" un_cut
    Goto un_trimmed
  un_cut:
    StrCpy $1 $1 -1
    Goto un_trim
  un_trimmed:
    StrCpy $2 $1 2
    StrCpy $3 $1 "" 2
    Push $3
    Call un.BadRel
    Pop $4
    StrCmp $4 1 un_loop
    StrCmp $2 "F|" un_file
    StrCmp $2 "D|" un_dir
    Goto un_loop
  un_file:
    Delete "$INSTDIR\$3"
    Goto un_loop
  un_dir:
    RMDir "$INSTDIR\$3"
    Goto un_loop
  un_done:
  FileClose $0
  Delete "$INSTDIR\install.log"
  un_nolog:
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  ; Settings in %ProgramData%\PhoLink (the service's) and
  ; %APPDATA%\pholink are kept.
SectionEnd
