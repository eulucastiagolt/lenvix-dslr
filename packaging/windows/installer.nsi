Unicode true
!include "x64.nsh"
!include "LogicLib.nsh"
!define UninstallKey "Software\Microsoft\Windows\CurrentVersion\Uninstall\Lenvix"
Name "Lenvix ${VERSION}"
OutFile "${OUTPUT}"
RequestExecutionLevel user
InstallDir "$LOCALAPPDATA\Programs\Lenvix"
SetCompressor /SOLID lzma
Page instfiles
UninstPage uninstConfirm
UninstPage instfiles
LoadLanguageFile "${NSISDIR}\Contrib\Language files\PortugueseBR.nlf"

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP "O Lenvix requer Windows de 64 bits."
    Abort
  ${EndIf}
FunctionEnd

Section
  StrCpy $INSTDIR "$LOCALAPPDATA\Programs\Lenvix"
  SetOutPath "$INSTDIR\runtime"
  File /r "${BUNDLE}\*"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  WriteRegStr HKCU "${UninstallKey}" "DisplayName" "Lenvix"
  WriteRegStr HKCU "${UninstallKey}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UninstallKey}" "DisplayIcon" "$INSTDIR\runtime\bin\lenvix.exe"
  WriteRegStr HKCU "${UninstallKey}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  CreateShortcut "$SMPROGRAMS\Lenvix.lnk" "$INSTDIR\runtime\bin\lenvix.exe"
  nsExec::ExecToLog '"$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$INSTDIR\runtime\camera.ps1"'
  Pop $0
  ${If} $0 != 0
    MessageBox MB_ICONEXCLAMATION "Feche os aplicativos de vídeo e execute $INSTDIR\runtime\Install-Camera.cmd para registrar a câmera virtual." /SD IDOK
  ${EndIf}
SectionEnd

Section "Uninstall"
  StrCpy $INSTDIR "$LOCALAPPDATA\Programs\Lenvix"
  IfFileExists "$INSTDIR\runtime\camera.ps1" 0 cleanup
  nsExec::ExecToLog '"$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$INSTDIR\runtime\camera.ps1" -Remove'
  Pop $0
  ${If} $0 != 0
    MessageBox MB_ICONSTOP "Feche os aplicativos que usam a câmera e tente novamente." /SD IDOK
    Abort
  ${EndIf}
cleanup:
  RMDir /r "$INSTDIR\runtime"
  IfFileExists "$INSTDIR\runtime\*.*" 0 +3
    MessageBox MB_ICONSTOP "Feche o Lenvix e tente novamente." /SD IDOK
    Abort
  Delete "$SMPROGRAMS\Lenvix.lnk"
  DeleteRegKey HKCU "${UninstallKey}"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
SectionEnd
