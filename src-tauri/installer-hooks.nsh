; 일반 설치는 PREINSTALL보다 먼저 0.2.8 제거 프로그램을 실행할 수 있다.
; 구버전은 내용 확인 없이 네 문서를 지우므로 그동안만 삭제를 막는다.
!include "Win\WinError.nsh"
!define MUI_CUSTOMFUNCTION_GUIINIT ProtectOldNotices
Var OldLicense
Var OldNotices
Var OldThirdParty
Var OldEspcn

!macro ProtectNotice name handle
  StrCpy $1 "$0\${name}"
  ; FILE_READ_DATA로 열어 읽기와 쓰기만 공유한다. 접근 권한이 0이면 삭제를 막지 못한다.
  ; OPEN_EXISTING, FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS
  System::Call 'kernel32::CreateFileW(w r1, i 1, i 3, p 0, i 3, i 0x02200000, p 0) p.r2 ?e'
  Pop $3
  ${If} $2 != -1
    StrCpy ${handle} $2
  ${ElseIf} $3 != ${ERROR_FILE_NOT_FOUND}
  ${AndIf} $3 != ${ERROR_PATH_NOT_FOUND}
    MessageBox MB_ICONSTOP "기존 문서를 보호할 수 없어 설치를 중단합니다.$\r$\n$1" /SD IDOK
    SetErrorLevel 1
    Quit
  ${EndIf}
!macroend

Function ProtectOldNotices
  ReadRegStr $0 SHCTX "Software\Microsoft\Windows\CurrentVersion\Uninstall\OpenCam" "DisplayVersion"
  ${If} $0 == "0.2.8"
    ; 새 설치 위치가 바뀌어도 구버전 제거 프로그램이 쓰는 폴더를 보호한다.
    ReadRegStr $0 SHCTX "Software\opencam\OpenCam" ""
    ${If} $0 != ""
      !insertmacro ProtectNotice "LICENSE.txt" $OldLicense
      !insertmacro ProtectNotice "THIRD_PARTY_NOTICES.md" $OldNotices
      !insertmacro ProtectNotice "THIRD_PARTY_LICENSES.txt" $OldThirdParty
      !insertmacro ProtectNotice "LICENSE-ESPCN.txt" $OldEspcn
    ${EndIf}
  ${EndIf}
  ClearErrors
FunctionEnd

!macro ReleaseNotice handle
  ${If} ${handle} != ""
    System::Call 'kernel32::CloseHandle(p ${handle})'
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREINSTALL
  !insertmacro ReleaseNotice $OldLicense
  !insertmacro ReleaseNotice $OldNotices
  !insertmacro ReleaseNotice $OldThirdParty
  !insertmacro ReleaseNotice $OldEspcn
!macroend

; 0.2.8의 문서를 새 README로 교체한 뒤에만 원본 확인을 맡긴다.
!macro NSIS_HOOK_POSTINSTALL
  ${If} ${FileExists} "$INSTDIR\LICENSE.txt"
  ${OrIf} ${FileExists} "$INSTDIR\THIRD_PARTY_NOTICES.md"
  ${OrIf} ${FileExists} "$INSTDIR\THIRD_PARTY_LICENSES.txt"
  ${OrIf} ${FileExists} "$INSTDIR\LICENSE-ESPCN.txt"
    ExecWait '"$INSTDIR\${MAINBINARYNAME}.exe" --opencam-upgrade-notices'
  ${EndIf}
!macroend
