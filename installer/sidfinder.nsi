; SID Finder 설치 파일 (NSIS)
Unicode true
ManifestDPIAware true
!include "MUI2.nsh"

!ifndef VERSION
  !define VERSION "0.0.0"
!endif
!define APP "SID Finder"
!define SVC "SIDFinderIndex"
!define UNINST "Software\Microsoft\Windows\CurrentVersion\Uninstall\SIDFinder"

Name "${APP} ${VERSION}"
OutFile "..\target\SIDFinder_${VERSION}_setup.exe"
InstallDir "$PROGRAMFILES64\${APP}"
RequestExecutionLevel admin
SetCompressor /SOLID lzma
BrandingText "SID"

!define MUI_ICON "..\crates\app\res\app.ico"
!define MUI_UNICON "..\crates\app\res\app.ico"
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_TEXT "SID Finder 실행"
!define MUI_FINISHPAGE_RUN_FUNCTION RunAsUser
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "Korean"

VIProductVersion "${VERSION}.0"
VIAddVersionKey /LANG=${LANG_KOREAN} "ProductName" "${APP}"
VIAddVersionKey /LANG=${LANG_KOREAN} "FileDescription" "${APP} 설치"
VIAddVersionKey /LANG=${LANG_KOREAN} "FileVersion" "${VERSION}"
VIAddVersionKey /LANG=${LANG_KOREAN} "CompanyName" "SID"

Function RunAsUser
  ; 설치 프로그램은 관리자 권한이라, 탐색기를 거쳐 일반 권한으로 실행
  Exec '"$WINDIR\explorer.exe" "$INSTDIR\sidfinder.exe"'
FunctionEnd

Section "설치"
  SetShellVarContext all
  ; 이전 버전 끄기
  nsExec::Exec 'taskkill /F /IM sidfinder.exe'
  nsExec::Exec 'sc stop ${SVC}'
  Sleep 800

  SetOutPath "$INSTDIR"
  File "..\target\release\sidfinder.exe"
  ; 느림 기록에 함수 이름이 나오게 (없어도 동작)
  File /nonfatal "..\target\release\sidfinder.pdb"
  File "..\target\release\sidfinder-svc.exe"
  WriteUninstaller "$INSTDIR\uninstall.exe"

  ; 색인 서비스 (NTFS 를 직접 읽음 — 관리자 권한은 이 서비스만)
  nsExec::Exec 'sc create ${SVC} binPath= "\"$INSTDIR\sidfinder-svc.exe\"" start= auto DisplayName= "SID Finder 색인 서비스"'
  nsExec::Exec 'sc config ${SVC} binPath= "\"$INSTDIR\sidfinder-svc.exe\"" start= auto'
  nsExec::Exec 'sc description ${SVC} "SID Finder 가 드라이브의 파일 목록(MFT)과 변경 기록(USN)을 읽을 수 있게 합니다."'
  nsExec::Exec 'sc failure ${SVC} reset= 86400 actions= restart/5000/restart/5000/restart/30000'
  nsExec::Exec 'sc start ${SVC}'

  ; 바로 가기, 로그인 때 트레이로 실행
  CreateDirectory "$SMPROGRAMS\${APP}"
  CreateShortcut "$SMPROGRAMS\${APP}\${APP}.lnk" "$INSTDIR\sidfinder.exe"
  CreateShortcut "$DESKTOP\${APP}.lnk" "$INSTDIR\sidfinder.exe"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Run" "SIDFinder" '"$INSTDIR\sidfinder.exe" --background'
  ; 탐색기 오른쪽 버튼: 폴더 빈 곳 / 폴더 / 드라이브 → "SID Finder 검색..."
  WriteRegStr HKLM "Software\Classes\Directory\Background\shell\SIDFinder" "" "SID Finder 검색..."
  WriteRegStr HKLM "Software\Classes\Directory\Background\shell\SIDFinder" "Icon" '"$INSTDIR\sidfinder.exe",0'
  WriteRegStr HKLM "Software\Classes\Directory\Background\shell\SIDFinder\command" "" '"$INSTDIR\sidfinder.exe" --path "%V"'
  WriteRegStr HKLM "Software\Classes\Directory\shell\SIDFinder" "" "SID Finder 검색..."
  WriteRegStr HKLM "Software\Classes\Directory\shell\SIDFinder" "Icon" '"$INSTDIR\sidfinder.exe",0'
  WriteRegStr HKLM "Software\Classes\Directory\shell\SIDFinder\command" "" '"$INSTDIR\sidfinder.exe" --path "%1"'
  WriteRegStr HKLM "Software\Classes\Drive\shell\SIDFinder" "" "SID Finder 검색..."
  WriteRegStr HKLM "Software\Classes\Drive\shell\SIDFinder" "Icon" '"$INSTDIR\sidfinder.exe",0'
  WriteRegStr HKLM "Software\Classes\Drive\shell\SIDFinder\command" "" '"$INSTDIR\sidfinder.exe" --path "%1"'

  ; 프로그램 추가/제거
  WriteRegStr HKLM "${UNINST}" "DisplayName" "${APP}"
  WriteRegStr HKLM "${UNINST}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKLM "${UNINST}" "Publisher" "SID"
  WriteRegStr HKLM "${UNINST}" "DisplayIcon" "$INSTDIR\sidfinder.exe"
  WriteRegStr HKLM "${UNINST}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegDWORD HKLM "${UNINST}" "NoModify" 1
  WriteRegDWORD HKLM "${UNINST}" "NoRepair" 1
SectionEnd

Section "Uninstall"
  SetShellVarContext all
  nsExec::Exec 'taskkill /F /IM sidfinder.exe'
  nsExec::Exec 'sc stop ${SVC}'
  Sleep 800
  nsExec::Exec 'sc delete ${SVC}'
  DeleteRegValue HKLM "Software\Microsoft\Windows\CurrentVersion\Run" "SIDFinder"
  DeleteRegKey HKLM "Software\Classes\Directory\Background\shell\SIDFinder"
  DeleteRegKey HKLM "Software\Classes\Directory\shell\SIDFinder"
  DeleteRegKey HKLM "Software\Classes\Drive\shell\SIDFinder"
  DeleteRegKey HKLM "${UNINST}"
  Delete "$DESKTOP\${APP}.lnk"
  RMDir /r "$SMPROGRAMS\${APP}"
  Delete "$INSTDIR\sidfinder.exe"
  Delete "$INSTDIR\sidfinder.pdb"
  Delete "$INSTDIR\sidfinder-svc.exe"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
SectionEnd
