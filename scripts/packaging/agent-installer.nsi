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
!include "FileFunc.nsh"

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
; What was there before: a previous install, or somebody's folder.
Var OldDir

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

; Whose the folder on the stack is: "" for nobody else's than this computer's
; (SYSTEM, Administrators, TrustedInstaller), and no way to somewhere else (a
; junction); else what is wrong with it.
Function NotOurs
  Exch $R0
  Push $R1
  Push $R2
  Push $R3
  Push $R4
  Push $R5
  StrCpy $R5 "It cannot be told who owns it."
  System::Call 'kernel32::GetFileAttributesW(w R0) i .R1'
  StrCmp $R1 "-1" no_done
  IntOp $R1 $R1 & 0x400
  StrCmp $R1 0 no_link
    StrCpy $R5 "It is a link to another folder."
    Goto no_done
  no_link:
  ; SE_FILE_OBJECT, OWNER_SECURITY_INFORMATION
  System::Call 'advapi32::GetNamedSecurityInfoW(w R0, i 1, i 1, *p .R2, p 0, p 0, p 0, *p .R3) i .R1'
  StrCmp $R1 0 0 no_done
  System::Call 'advapi32::ConvertSidToStringSidW(p R2, *p .R4) i .R1'
  StrCmp $R1 0 no_free
  System::Call 'kernel32::lstrcpynW(w .R1, p R4, i 200) p'
  System::Call 'kernel32::LocalFree(p R4) p'
  StrCpy $R5 ""
  StrCmp $R1 "S-1-5-18" no_free
  StrCmp $R1 "S-1-5-32-544" no_free
  StrCmp $R1 "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464" no_free
  StrCpy $R5 "It belongs to somebody else ($R1)."
  no_free:
  System::Call 'kernel32::LocalFree(p R3) p'
  no_done:
  StrCpy $R0 $R5
  Pop $R5
  Pop $R4
  Pop $R3
  Pop $R2
  Pop $R1
  Exch $R0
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
  ; Stop the agent service (if installed and running) so its files can be replaced.
  StrCpy $ServiceWasRunning 0
  StrCpy $ServiceExisted 0
  nsExec::Exec '"$SYSDIR\sc.exe" query PhoLinkService'
  Pop $0
  StrCmp $0 0 0 +2
    StrCpy $ServiceExisted 1
  nsExec::Exec '"$SYSDIR\net.exe" stop PhoLinkService'
  Pop $0
  StrCmp $0 0 0 svc_not_running
    StrCpy $ServiceWasRunning 1
  svc_not_running:
  ; Replace a running copy on upgrade.
  nsExec::Exec '"$SYSDIR\taskkill.exe" /IM "${EXE}" /F'
  nsExec::Exec '"$SYSDIR\taskkill.exe" /IM "pholink-helper.exe" /F'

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

  ; Whoever owns a folder above this one could put another in its place.
  StrCpy $0 $INSTDIR 2
  StrCmp $0 "\\" 0 +3
    MessageBox MB_OK|MB_ICONSTOP "PhoLink runs as a service: install it on a drive of this computer." /SD IDOK
    Abort
  StrCpy $1 $INSTDIR
  above:
    ${GetParent} "$1" $1
    StrCmp $1 "" above_done
    StrCpy $2 $1
    StrLen $3 $1
    ; ("C:" is the folder one is in there.)
    IntCmp $3 2 0 0 +2
      StrCpy $2 "$1\"
    Push $2
    Call NotOurs
    Pop $3
    StrCmp $3 "" above
      MessageBox MB_OK|MB_ICONSTOP "PhoLink cannot be installed in $INSTDIR: the folder $2 could be changed by somebody who is not an administrator. $3" /SD IDOK
      Abort
  above_done:

  ; A folder that is there already is not used, whatever its rights are made
  ; now: somebody may have made it, and keep it (or a file in it) open with
  ; rights they had before. It is set aside, and a new one made. The parent of
  ; what was installed before is an administrator's, as checked above.
  StrCpy $OldDir ""
  ClearErrors
  FindFirst $0 $1 "$INSTDIR"
  FindClose $0
  StrCmp $1 "" dir_new
    System::Call 'kernel32::GetTickCount()i.r0'
    StrCpy $OldDir "$INSTDIR.old.$0"
    ; (Not kept open by this program.)
    SetOutPath "$TEMP"
    ; (What was stopped above may take a moment to be gone.)
    StrCpy $2 0
  dir_rename:
    ClearErrors
    Rename "$INSTDIR" "$OldDir"
    IfErrors 0 dir_new
      IntOp $2 $2 + 1
      Sleep 500
      IntCmp $2 20 0 dir_rename 0
      MessageBox MB_OK|MB_ICONSTOP "The folder $INSTDIR is in use. Close what uses it (or restart the computer), and install again." /SD IDOK
      Abort
  dir_new:

  ; Made by this program alone: CreateDirectory of NSIS says nothing when one
  ; is there already.
  System::Call 'kernel32::CreateDirectoryW(w "$INSTDIR", p 0) i .r0'
  StrCmp $0 0 0 +3
    MessageBox MB_OK|MB_ICONSTOP "The folder $INSTDIR could not be made." /SD IDOK
    Abort
  ; Restricted before anything is in it. (Administrators own it whoever of
  ; them installs: an owner may change the rights.)
  nsExec::ExecToLog '"$SYSDIR\icacls.exe" "$INSTDIR" /setowner *S-1-5-32-544'
  Pop $0
  StrCmp $0 0 +2 0
    Abort "Could not take $INSTDIR over"
  ; The service runs this folder's exe as SYSTEM and the approval channel
  ; trusts its folder: only SYSTEM and Administrators may change it, even
  ; when a custom folder was chosen (/D=).
  nsExec::ExecToLog '"$SYSDIR\icacls.exe" "$INSTDIR" /inheritance:r /grant:r *S-1-5-18:(OI)(CI)F *S-1-5-32-544:(OI)(CI)F *S-1-5-32-545:(OI)(CI)RX'
  Pop $0
  StrCmp $0 0 +2 0
    Abort "Could not restrict access to $INSTDIR"
  ; Nobody put anything there in between, and nobody's it is.
  Push "$INSTDIR"
  Call NotOurs
  Pop $0
  StrCmp $0 "" +2
    Abort "$INSTDIR: $0"
  FindFirst $0 $1 "$INSTDIR\*.*"
  dir_entries:
    StrCmp $1 "" dir_empty
    StrCmp $1 "." dir_next
    StrCmp $1 ".." dir_next
    FindClose $0
    Abort "Somebody puts files into $INSTDIR"
  dir_next:
    FindNext $0 $1
    Goto dir_entries
  dir_empty:
  FindClose $0
  SetOutPath "$INSTDIR"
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
  nsExec::Exec '"$SYSDIR\netsh.exe" advfirewall firewall delete rule name="${APP}"'
  nsExec::Exec '"$SYSDIR\netsh.exe" advfirewall firewall add rule name="${APP}" dir=in action=allow program="$INSTDIR\${EXE}" profile=private,domain protocol=TCP localport=6868 enable=yes'
  Pop $0
  StrCmp $0 0 +2 0
    DetailPrint "The firewall rule for the page could not be added ($0)"
  nsExec::Exec '"$SYSDIR\netsh.exe" advfirewall firewall add rule name="${APP}" dir=in action=allow program="$INSTDIR\${EXE}" profile=private,domain protocol=UDP localport=6868-6888 enable=yes'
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
    nsExec::Exec '"$SYSDIR\net.exe" start PhoLinkService'
    Pop $0
  svc_done:

  ; The install before this one is deleted: if it was one, and only an
  ; administrator could change it (deleting in somebody else's folder could be
  ; led elsewhere). rd does not follow links.
  StrCmp $OldDir "" old_done
    StrCmp $ServiceExisted 1 0 old_stays
    Push $OldDir
    Call NotOurs
    Pop $0
    StrCmp $0 "" 0 old_stays
    nsExec::Exec '"$SYSDIR\cmd.exe" /d /c rd /s /q "$OldDir"'
    Pop $0
    Goto old_done
  old_stays:
    DetailPrint "The folder that was there before is now $OldDir"
  old_done:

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
  nsExec::Exec '"$SYSDIR\taskkill.exe" /IM "${EXE}" /F'
  nsExec::Exec '"$SYSDIR\taskkill.exe" /IM "pholink-helper.exe" /F'
  DeleteRegValue HKLM "Software\Microsoft\Windows\CurrentVersion\Run" "PhoLinkHelper"
  nsExec::Exec '"$SYSDIR\netsh.exe" advfirewall firewall delete rule name="${APP}"'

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
