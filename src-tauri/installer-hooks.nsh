; 일반 설치는 PREINSTALL보다 먼저 0.2.8 제거 프로그램을 실행할 수 있다.
; 구버전은 내용 확인 없이 네 문서를 지우므로 그동안만 삭제를 막는다.
!include "Win\WinError.nsh"
!define MUI_CUSTOMFUNCTION_GUIINIT ProtectOldNotices
Var OldNoticeDir
Var OldLicense
Var OldNotices
Var OldThirdParty
Var OldEspcn

!macro ProtectNotice name handle
  StrCpy $1 "$OldNoticeDir\${name}"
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

Function FindOldNotices
  ReadRegStr $0 SHCTX "Software\Microsoft\Windows\CurrentVersion\Uninstall\OpenCam" "DisplayVersion"
  ${If} $0 == "0.2.8"
    ReadRegStr $0 SHCTX "Software\opencam\OpenCam" ""
    ${If} $0 != ""
    ${AndIf} ${FileExists} "$0\uninstall.exe"
      StrCpy $OldNoticeDir $0
    ${EndIf}
  ${EndIf}
  ClearErrors
FunctionEnd

Function ProtectOldNotices
  Call FindOldNotices
  ${If} $OldNoticeDir != ""
    !insertmacro ProtectNotice "LICENSE.txt" $OldLicense
    !insertmacro ProtectNotice "THIRD_PARTY_NOTICES.md" $OldNotices
    !insertmacro ProtectNotice "THIRD_PARTY_LICENSES.txt" $OldThirdParty
    !insertmacro ProtectNotice "LICENSE-ESPCN.txt" $OldEspcn
  ${EndIf}
  ClearErrors
FunctionEnd

!macro ReleaseNotice handle
  ${If} ${handle} != ""
    System::Call 'kernel32::CloseHandle(p ${handle})'
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREINSTALL
  ; 무인 설치는 GUI 초기화와 구버전 제거 화면을 건너뛴다.
  ${If} ${Silent}
  ${AndIf} $OldNoticeDir == ""
    Call FindOldNotices
  ${EndIf}
  !insertmacro ReleaseNotice $OldLicense
  !insertmacro ReleaseNotice $OldNotices
  !insertmacro ReleaseNotice $OldThirdParty
  !insertmacro ReleaseNotice $OldEspcn
!macroend

; 다른 폴더로 옮겼을 때는 설치 시작 때 보호한 파일만 확인한다.
; 검사 중 교체와 쓰기를 막고, 원본으로 확인된 파일을 같은 핸들로 정리한다.
!macro CleanPreviousNotice name protected
  ${If} ${protected} != ""
    StrCpy $1 "$OldNoticeDir\${name}"
    ; FILE_READ_DATA | DELETE, FILE_SHARE_READ, OPEN_EXISTING, FILE_FLAG_OPEN_REPARSE_POINT
    System::Call 'kernel32::CreateFileW(w r1, i 0x10001, i 1, p 0, i 3, i 0x00200000, p 0) p.r2'
    ${If} $2 != -1
      ClearErrors
      ExecWait '"$INSTDIR\${MAINBINARYNAME}.exe" --opencam-check-notice "$1"' $3
      ${IfNot} ${Errors}
      ${AndIf} $3 = 42 ; 원본 확인 전용 종료 코드
        ; FileDispositionInfo
        System::Call 'kernel32::SetFileInformationByHandle(p r2, i 4, *i 1, i 4) i.r3'
      ${EndIf}
      System::Call 'kernel32::CloseHandle(p r2)'
    ${EndIf}
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ${If} $OldNoticeDir != ""
  ${AndIf} ${FileExists} "$INSTDIR\README.txt"
  ${AndIf} ${FileExists} "$INSTDIR\uninstall.exe"
    ${If} $OldNoticeDir == $INSTDIR
      ExecWait '"$INSTDIR\${MAINBINARYNAME}.exe" --opencam-upgrade-notices'
    ${ElseIfNot} ${FileExists} "$OldNoticeDir\opencam.exe"
    ${AndIfNot} ${FileExists} "$OldNoticeDir\uninstall.exe"
      !insertmacro CleanPreviousNotice "LICENSE.txt" $OldLicense
      !insertmacro CleanPreviousNotice "THIRD_PARTY_NOTICES.md" $OldNotices
      !insertmacro CleanPreviousNotice "THIRD_PARTY_LICENSES.txt" $OldThirdParty
      !insertmacro CleanPreviousNotice "LICENSE-ESPCN.txt" $OldEspcn
    ${EndIf}
    ClearErrors
  ${EndIf}
!macroend
