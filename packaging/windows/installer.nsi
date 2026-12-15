Unicode true
Icon "../../assets/lenvix.ico"
UninstallIcon "../../assets/lenvix.ico"
!include "x64.nsh"
!include "LogicLib.nsh"
!define UninstallKey "Software\Microsoft\Windows\CurrentVersion\Uninstall\Lenvix"
Name "Lenvix ${VERSION}"
OutFile "${OUTPUT}"
!define CameraId "{DAE6571C-2526-46BD-AB67-6AA1E03E5D48}"
!define CameraClass "Software\Classes\CLSID\${CameraId}"
!define CameraInstance "Software\Classes\CLSID\{860BB310-5D01-11D0-BD3B-00A0C911CE86}\Instance\${CameraId}"
RequestExecutionLevel admin
InstallDir "$PROGRAMFILES64\Lenvix"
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
  SetShellVarContext all
  SetRegView 64
  StrCpy $INSTDIR "$PROGRAMFILES64\Lenvix"
  SetOutPath "$INSTDIR\runtime"
  File /r /x "camera.ps1" /x "Remove-Camera.cmd" /x "LenvixCamera.dll" "${BUNDLE}\*"
  SetOutPath "$INSTDIR\Camera"
  File "/oname=LenvixCamera-${VERSION}.dll" "${BUNDLE}\LenvixCamera.dll"
  SetOutPath "$INSTDIR\runtime\bin"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  WriteRegStr HKLM "${UninstallKey}" "DisplayName" "Lenvix"
  WriteRegStr HKLM "${UninstallKey}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKLM "${UninstallKey}" "DisplayIcon" "$INSTDIR\runtime\bin\lenvix.exe"
  WriteRegStr HKLM "${UninstallKey}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  CreateShortcut "$SMPROGRAMS\Lenvix.lnk" "$INSTDIR\runtime\bin\lenvix.exe" "" "$INSTDIR\runtime\bin\lenvix.exe" 0
  ClearErrors
  WriteRegStr HKLM "${CameraClass}\InprocServer32" "" "$INSTDIR\Camera\LenvixCamera-${VERSION}.dll"
  WriteRegStr HKLM "${CameraClass}\InprocServer32" "ThreadingModel" "Both"
  WriteRegStr HKLM "${CameraInstance}" "CLSID" "${CameraId}"
  WriteRegStr HKLM "${CameraInstance}" "FriendlyName" "Lenvix"
  ${If} ${Errors}
    MessageBox MB_ICONSTOP "Falha ao registrar a camera virtual do Lenvix para todos os usuarios." /SD IDOK
    Abort
  ${EndIf}
  DeleteRegKey HKCU "${CameraInstance}"
  DeleteRegKey HKCU "${CameraClass}"
SectionEnd

Section "Uninstall"
  SetShellVarContext all
  StrCpy $INSTDIR "$PROGRAMFILES64\Lenvix"
  SetRegView 64
  DeleteRegKey HKLM "${CameraInstance}"
  DeleteRegKey HKLM "${CameraClass}"
  Delete /REBOOTOK "$INSTDIR\Camera\LenvixCamera-*.dll"
  RMDir /REBOOTOK "$INSTDIR\Camera"
  RMDir /r "$INSTDIR\runtime"
  IfFileExists "$INSTDIR\runtime\*.*" 0 +3
    MessageBox MB_ICONSTOP "Feche o Lenvix e tente novamente." /SD IDOK
    Abort
  Delete "$SMPROGRAMS\Lenvix.lnk"
  DeleteRegKey HKLM "${UninstallKey}"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
SectionEnd
