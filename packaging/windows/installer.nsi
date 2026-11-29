; Citylive 2 per-user installer (NSIS, Unicode).
;
; Build:  bin/build-installer.sh   (passes the defines below)
;   makensis -DVERSION=0.2.0 -DSRCDIR=dist/windows -DICON=assets/windows/citylive.ico \
;            -DLICENSE=LICENSE -DOUTFILE=dist/Citylive2-Setup-0.2.0.exe packaging/windows/installer.nsi
;
; Installs to %LOCALAPPDATA%\Programs\Citylive 2 without administrator rights.
; Command line: /S silent, /D=dir (last), /UPDATE (silent update by the program itself:
; keeps the user's start-with-Windows choice and starts the new version),
; /NOAUTOSTART (silent: do not register start with Windows), /NOLAUNCH (silent: do not start it).
;
; B323: an update starts this installer while the old program is still shutting
; down. So the install waits for it to be gone, moves the old programs aside
; before writing (Windows lets a running exe be renamed), checks every write and
; fails with exit code 1 (restoring the old programs, saying why in
; install.log) rather than leaving half an update. It starts the new program
; only once its files are in place.

Unicode true
SetCompressor /SOLID lzma
RequestExecutionLevel user
ManifestDPIAware true

!ifndef VERSION
  !error "pass -DVERSION=x.y.z"
!endif
!ifndef SRCDIR
  !define SRCDIR "dist\windows"
!endif
!ifndef OUTFILE
  !define OUTFILE "Citylive2-Setup-${VERSION}.exe"
!endif

!define APP "Citylive 2"
!define PUBLISHER "Deluxescout1"
!define UNINSTKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Citylive2"
!define RUNKEY "Software\Microsoft\Windows\CurrentVersion\Run"
!define RUNVALUE "Citylive 2"
!define OLDEXE "$LOCALAPPDATA\Programs\CityLive\CityLive.exe"

Name "${APP}"
OutFile "${OUTFILE}"
InstallDir "$LOCALAPPDATA\Programs\${APP}"
InstallDirRegKey HKCU "${UNINSTKEY}" "InstallLocation"
BrandingText "${APP} ${VERSION}"

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "${APP} installer"
VIAddVersionKey "CompanyName" "${PUBLISHER}"
VIAddVersionKey "FileDescription" "${APP} setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "Copyright (c) 2026 ${PUBLISHER}"

!include MUI2.nsh
!include LogicLib.nsh
!include FileFunc.nsh
!include WordFunc.nsh
!include nsDialogs.nsh

!insertmacro GetParameters
!insertmacro GetOptions
!insertmacro GetSize
!insertmacro GetTime
!insertmacro WordFind

!define MUI_ICON "${ICON}"
!define MUI_UNICON "${ICON}"
!define MUI_ABORTWARNING

Var Dialog
Var AutoStartBox
Var AutoStart
Var OldBox
Var StopOld
Var OldFound
Var IsUpdate
Var NoLaunch
Var PurgeBox
Var Purge
Var LogStamp

; ------------------------------------------------------------------ pages
!insertmacro MUI_PAGE_WELCOME
!ifdef LICENSE
  !insertmacro MUI_PAGE_LICENSE "${LICENSE}"
!endif
!insertmacro MUI_PAGE_DIRECTORY
Page custom OptionsPage OptionsLeave
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_TEXT "Start ${APP} now"
!define MUI_FINISHPAGE_RUN_FUNCTION LaunchApp
!define MUI_FINISHPAGE_LINK "Citylive 2 on GitHub"
!define MUI_FINISHPAGE_LINK_LOCATION "https://github.com/Deluxescout1/citylive-2"
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
UninstPage custom un.OptionsPage un.OptionsLeave
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"

; ------------------------------------------------------------------ helpers
; B323: one line in `$INSTDIR\install.log` (and in the installer's detail log);
; push the text and call this.
; B323 r2: `FileOpen ... a` alone opens at the START of the file (the append
; flag only affects the file mode), so every line overwrote the first one and
; left the tail of a longer older line behind it. Seek to the end to append.
Function Log
  Pop $R5
  Push $R6
  DetailPrint "$R5"
  FileOpen $R6 "$INSTDIR\install.log" a
  ${If} $R6 != ""
    FileSeek $R6 0 END
    FileWrite $R6 "[$LogStamp] $R5$\r$\n"
    FileClose $R6
  ${EndIf}
  Pop $R6
FunctionEnd

; B323: wait until no program of this install is running any more (up to 30 s),
; polling instead of sleeping a fixed time and hoping. An update starts this
; installer while the old program is still on its way out, and a file that is
; still mapped cannot be written.
Function WaitForOurs
  Push $R1
  Push $R2
  StrCpy $R1 0
  ${Do}
    nsExec::Exec `powershell.exe -NoProfile -NonInteractive -WindowStyle Hidden -Command "$$p=@(Get-CimInstance Win32_Process -ErrorAction SilentlyContinue | Where-Object { ($$_.Name -eq 'citylive.exe' -or $$_.Name -eq 'citylive-settings.exe') -and $$_.ExecutablePath -like '$INSTDIR\*' }); if ($$p.Count -eq 0) { exit 0 } else { exit 1 }"`
    Pop $R2
    ${If} $R2 == "0"
      ${ExitDo}
    ${EndIf}
    Sleep 500
    IntOp $R1 $R1 + 1
    ${If} $R1 >= 60
      Push "a program of this install is still running after 30 s; going on"
      Call Log
      ${ExitDo}
    ${EndIf}
  ${Loop}
  Pop $R2
  Pop $R1
FunctionEnd

; Stop programs of this install (by path, so another program with the same
; image name, such as the old CityLive, is not touched), then wait for them.
; By CIM, not Get-Process: NSIS is 32-bit, so its PowerShell is too, and a
; 32-bit Get-Process sees no Path for a 64-bit program (nothing was matched).
Function StopOurs
  nsExec::Exec `powershell.exe -NoProfile -NonInteractive -WindowStyle Hidden -Command "Get-CimInstance Win32_Process -ErrorAction SilentlyContinue | Where-Object { ($$_.Name -eq 'citylive.exe' -or $$_.Name -eq 'citylive-settings.exe') -and $$_.ExecutablePath -like '$INSTDIR\*' } | ForEach-Object { Stop-Process -Id $$_.ProcessId -Force -ErrorAction SilentlyContinue }"`
  Pop $0
  Call WaitForOurs
FunctionEnd

; B323: move an existing file aside before the new one is written. Windows lets
; a running exe be renamed, so this works even while the old process is in its
; last moments; NSIS cannot overwrite a file that is still mapped.
; $R0 = file name.
Function MoveAside
  Push $R1
  ${If} ${FileExists} "$INSTDIR\$R0"
    Delete "$INSTDIR\$R0.old"
    ClearErrors
    Rename "$INSTDIR\$R0" "$INSTDIR\$R0.old"
    ${If} ${Errors}
      Push "could not move $R0 aside (it may still be running)"
      Call Log
    ${Else}
      Push "moved $R0 aside ($R0.old)"
      Call Log
    ${EndIf}
  ${EndIf}
  Pop $R1
FunctionEnd

; B323: put a file that was moved aside back (if the update cannot finish).
; $R0 = file name.
Function RestoreOld
  ${If} ${FileExists} "$INSTDIR\$R0.old"
    Delete "$INSTDIR\$R0"
    ClearErrors
    Rename "$INSTDIR\$R0.old" "$INSTDIR\$R0"
  ${EndIf}
FunctionEnd

; B323: delete the files moved aside (best effort: one may be a program that is
; still closing; the program deletes it at its next start too).
Function CleanOld
  Delete "$INSTDIR\citylive.exe.old"
  Delete "$INSTDIR\citylive-settings.exe.old"
  Delete "$INSTDIR\Uninstall.exe.old"
FunctionEnd

; B323: a file could not be written. Put the old programs back, say what
; happened in install.log, and end with exit code 1: a half-installed update is
; worse than none, and the updater retries once when this happens.
; $R0 = the file that could not be written.
Function Failed
  Push $R1
  Push "FAILED: could not write $INSTDIR\$R0"
  Call Log
  StrCpy $R0 "citylive.exe"
  Call RestoreOld
  StrCpy $R0 "citylive-settings.exe"
  Call RestoreOld
  StrCpy $R0 "Uninstall.exe"
  Call RestoreOld
  Push "the update did not complete; $INSTDIR has the previous version and it was not started"
  Call Log
  SetErrorLevel 1
  Pop $R1
  Abort
FunctionEnd

Function StopOldCityLive
  nsExec::Exec `powershell.exe -NoProfile -NonInteractive -WindowStyle Hidden -Command "Get-Process -Name CityLive -ErrorAction SilentlyContinue | Where-Object { $$_.Path -like '*\Programs\CityLive\*' } | Stop-Process -Force"`
  Pop $0
  ; Turn off the old program's start with Windows: every Run value that points into
  ; its folder. The program itself is left installed.
  StrCpy $1 0
  ${Do}
    EnumRegValue $2 HKCU "${RUNKEY}" $1
    ${If} $2 == ""
      ${Break}
    ${EndIf}
    ReadRegStr $3 HKCU "${RUNKEY}" "$2"
    ClearErrors
    ${WordFind} "$3" "\Programs\CityLive\CityLive.exe" "E+1{" $4
    ${If} ${Errors}
      IntOp $1 $1 + 1
    ${Else}
      DeleteRegValue HKCU "${RUNKEY}" "$2"
      ; the list shifted: look at the same index again
    ${EndIf}
  ${Loop}
FunctionEnd

Function .onInit
  ${GetParameters} $R0
  ; B323: this run's install.log, with the previous run's kept beside it.
  Rename "$INSTDIR\install.log" "$INSTDIR\install.log.previous"
  ${GetTime} "" "L" $0 $1 $2 $3 $4 $5 $6
  StrCpy $LogStamp "$2-$1-$0 $4:$5:$6"
  StrCpy $IsUpdate 0
  StrCpy $NoLaunch 0
  ClearErrors
  ${GetOptions} $R0 "/UPDATE" $R1
  ${IfNot} ${Errors}
    StrCpy $IsUpdate 1
  ${EndIf}
  ClearErrors
  ${GetOptions} $R0 "/NOLAUNCH" $R1
  ${IfNot} ${Errors}
    StrCpy $NoLaunch 1
  ${EndIf}
  ; Start with Windows: on for a fresh install, unchanged for an update.
  StrCpy $AutoStart 1
  ClearErrors
  ${GetOptions} $R0 "/NOAUTOSTART" $R1
  ${IfNot} ${Errors}
    StrCpy $AutoStart 0
  ${EndIf}
  ${If} $IsUpdate == 1
    ReadRegStr $R2 HKCU "${RUNKEY}" "${RUNVALUE}"
    ${If} $R2 == ""
      StrCpy $AutoStart 0
    ${Else}
      StrCpy $AutoStart 1
    ${EndIf}
  ${EndIf}
  ; The old Electron CityLive?
  StrCpy $OldFound 0
  IfFileExists "${OLDEXE}" 0 +2
    StrCpy $OldFound 1
  StrCpy $StopOld 0
FunctionEnd

; ------------------------------------------------------------------ options page
Function OptionsPage
  ${If} ${Silent}
    Abort
  ${EndIf}
  !insertmacro MUI_HEADER_TEXT "Options" "Choose how ${APP} starts."
  nsDialogs::Create 1018
  Pop $Dialog
  ${If} $Dialog == error
    Abort
  ${EndIf}
  ${NSD_CreateCheckbox} 0 8u 100% 12u "Start ${APP} when I sign in to Windows"
  Pop $AutoStartBox
  ${If} $AutoStart == 1
    ${NSD_Check} $AutoStartBox
  ${EndIf}
  ${NSD_CreateLabel} 12u 22u 95% 24u "The wallpaper runs quietly in the background and pauses while a full-screen app is in front. You can change this later in the settings window or in Task Manager, Startup apps."
  Pop $0
  ${If} $OldFound == 1
    ${NSD_CreateCheckbox} 0 58u 100% 12u "Stop the old CityLive and turn off its start with Windows"
    Pop $OldBox
    ${NSD_Check} $OldBox
    ${NSD_CreateLabel} 12u 72u 95% 24u "The old CityLive was found on this computer. Two wallpapers cannot share the desktop. It is not uninstalled or deleted; you can remove it later from Settings, Apps."
    Pop $0
  ${EndIf}
  nsDialogs::Show
FunctionEnd

Function OptionsLeave
  ${NSD_GetState} $AutoStartBox $0
  ${If} $0 == ${BST_CHECKED}
    StrCpy $AutoStart 1
  ${Else}
    StrCpy $AutoStart 0
  ${EndIf}
  ${If} $OldFound == 1
    ${NSD_GetState} $OldBox $0
    ${If} $0 == ${BST_CHECKED}
      StrCpy $StopOld 1
    ${Else}
      StrCpy $StopOld 0
    ${EndIf}
  ${EndIf}
FunctionEnd

; ------------------------------------------------------------------ install
Section "Install"
  SetShellVarContext current
  CreateDirectory "$INSTDIR"
  SetOutPath "$INSTDIR"
  Push "${APP} ${VERSION} installer starting (update: $IsUpdate) in $INSTDIR"
  Call Log
  Call StopOurs
  ; Silent installs (including updates) stop the old CityLive only when asked to
  ; by /STOPOLD; the interactive page asks the user.
  ${If} ${Silent}
    ClearErrors
    ${GetParameters} $R0
    ${GetOptions} $R0 "/STOPOLD" $R1
    ${IfNot} ${Errors}
      StrCpy $StopOld 1
    ${EndIf}
  ${EndIf}
  ${If} $StopOld == 1
    Call StopOldCityLive
  ${EndIf}

  ; B323: move the programs of the previous version aside first. The update
  ; starts this installer while the old program is still closing, and a file
  ; that is still mapped cannot be overwritten; renaming works.
  StrCpy $R0 "citylive.exe"
  Call MoveAside
  StrCpy $R0 "citylive-settings.exe"
  Call MoveAside
  StrCpy $R0 "Uninstall.exe"
  Call MoveAside

  ; Every write is checked: a failure restores the old files and ends with exit
  ; code 1 (see Failed), so a half-updated install cannot look like success.
  SetOverwrite on
  ClearErrors
  File "/oname=citylive.exe" "${SRCDIR}\citylive.exe"
  ${If} ${Errors}
    StrCpy $R0 "citylive.exe"
    Call Failed
  ${EndIf}
  ClearErrors
  File "/oname=citylive-settings.exe" "${SRCDIR}\citylive-settings.exe"
  ${If} ${Errors}
    StrCpy $R0 "citylive-settings.exe"
    Call Failed
  ${EndIf}
  !ifdef LICENSE
    ClearErrors
    File "/oname=LICENSE.txt" "${LICENSE}"
    ${If} ${Errors}
      StrCpy $R0 "LICENSE.txt"
      Call Failed
    ${EndIf}
  !endif
  Push "wrote citylive.exe and citylive-settings.exe"
  Call Log

  ClearErrors
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  ${If} ${Errors}
    StrCpy $R0 "Uninstall.exe"
    Call Failed
  ${EndIf}
  Push "wrote Uninstall.exe"
  Call Log

  ; Start menu
  CreateDirectory "$SMPROGRAMS\${APP}"
  CreateShortcut "$SMPROGRAMS\${APP}\${APP}.lnk" "$INSTDIR\citylive.exe" "" "$INSTDIR\citylive.exe" 0
  CreateShortcut "$SMPROGRAMS\${APP}\${APP} Settings.lnk" "$INSTDIR\citylive-settings.exe" "" "$INSTDIR\citylive-settings.exe" 0

  ; Start with Windows (the same value the program's own checkbox writes)
  ${If} $AutoStart == 1
    WriteRegStr HKCU "${RUNKEY}" "${RUNVALUE}" '"$INSTDIR\citylive.exe"'
  ${Else}
    DeleteRegValue HKCU "${RUNKEY}" "${RUNVALUE}"
  ${EndIf}

  ; Add/Remove Programs
  WriteRegStr HKCU "${UNINSTKEY}" "DisplayName" "${APP}"
  WriteRegStr HKCU "${UNINSTKEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTKEY}" "Publisher" "${PUBLISHER}"
  WriteRegStr HKCU "${UNINSTKEY}" "DisplayIcon" "$INSTDIR\citylive.exe"
  WriteRegStr HKCU "${UNINSTKEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTKEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${UNINSTKEY}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegStr HKCU "${UNINSTKEY}" "URLInfoAbout" "https://github.com/Deluxescout1/citylive-2"
  WriteRegDWORD HKCU "${UNINSTKEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTKEY}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD HKCU "${UNINSTKEY}" "EstimatedSize" "$0"

  ; B323: everything is in place; drop the files moved aside and start the new
  ; program once (only here, never before the files are written).
  Call CleanOld
  Push "install of ${VERSION} complete"
  Call Log
  ${If} ${Silent}
  ${AndIf} $NoLaunch == 0
    ${If} ${FileExists} "$INSTDIR\citylive.exe"
      Exec '"$INSTDIR\citylive.exe"'
      Push "started $INSTDIR\citylive.exe"
      Call Log
    ${Else}
      Push "not starting: $INSTDIR\citylive.exe is missing"
      Call Log
      SetErrorLevel 1
    ${EndIf}
  ${EndIf}
SectionEnd

Function LaunchApp
  Exec '"$INSTDIR\citylive.exe"'
FunctionEnd

; ------------------------------------------------------------------ uninstall
; B323: the uninstaller deletes the programs, so it must not run while one of
; them is still there (an uninstaller started from the settings window returns
; at once). Same polling as the installer's WaitForOurs.
Function un.WaitForOurs
  Push $R1
  Push $R2
  StrCpy $R1 0
  ${Do}
    nsExec::Exec `powershell.exe -NoProfile -NonInteractive -WindowStyle Hidden -Command "$$p=@(Get-CimInstance Win32_Process -ErrorAction SilentlyContinue | Where-Object { ($$_.Name -eq 'citylive.exe' -or $$_.Name -eq 'citylive-settings.exe') -and $$_.ExecutablePath -like '$INSTDIR\*' }); if ($$p.Count -eq 0) { exit 0 } else { exit 1 }"`
    Pop $R2
    ${If} $R2 == "0"
      ${ExitDo}
    ${EndIf}
    Sleep 500
    IntOp $R1 $R1 + 1
    ${If} $R1 >= 60
      ${ExitDo}
    ${EndIf}
  ${Loop}
  Pop $R2
  Pop $R1
FunctionEnd

Function un.OptionsPage
  ${If} ${Silent}
    Abort
  ${EndIf}
  !insertmacro MUI_HEADER_TEXT "Your worlds" "Choose what to keep."
  nsDialogs::Create 1018
  Pop $Dialog
  ${NSD_CreateLabel} 0 4u 100% 36u "Your saved cities and settings are kept by default, so installing ${APP} again brings the same city back."
  Pop $0
  ${NSD_CreateCheckbox} 0 46u 100% 12u "Also delete my saved cities, settings and caches"
  Pop $PurgeBox
  nsDialogs::Show
FunctionEnd

Function un.OptionsLeave
  ${NSD_GetState} $PurgeBox $Purge
FunctionEnd

Section "Uninstall"
  SetShellVarContext current
  nsExec::Exec `powershell.exe -NoProfile -NonInteractive -WindowStyle Hidden -Command "Get-CimInstance Win32_Process -ErrorAction SilentlyContinue | Where-Object { ($$_.Name -eq 'citylive.exe' -or $$_.Name -eq 'citylive-settings.exe') -and $$_.ExecutablePath -like '$INSTDIR\*' } | ForEach-Object { Stop-Process -Id $$_.ProcessId -Force -ErrorAction SilentlyContinue }"`
  Pop $0
  Call un.WaitForOurs
  Delete "$INSTDIR\citylive.exe"
  Delete "$INSTDIR\citylive-settings.exe"
  Delete "$INSTDIR\LICENSE.txt"
  Delete "$INSTDIR\Uninstall.exe"
  Delete "$INSTDIR\install.log"
  Delete "$INSTDIR\install.log.previous"
  Delete "$INSTDIR\citylive.exe.old"
  Delete "$INSTDIR\citylive-settings.exe.old"
  Delete "$INSTDIR\Uninstall.exe.old"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\${APP}\${APP}.lnk"
  Delete "$SMPROGRAMS\${APP}\${APP} Settings.lnk"
  RMDir "$SMPROGRAMS\${APP}"
  DeleteRegValue HKCU "${RUNKEY}" "${RUNVALUE}"
  DeleteRegKey HKCU "${UNINSTKEY}"
  ${If} $Purge == ${BST_CHECKED}
    RMDir /r "$LOCALAPPDATA\CityLive"
    RMDir /r "$APPDATA\CityLive"
    RMDir /r "$LOCALAPPDATA\citylive-iso"
  ${EndIf}
SectionEnd

Function un.onInit
  StrCpy $Purge 0
FunctionEnd
