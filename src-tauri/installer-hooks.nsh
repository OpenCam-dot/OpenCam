; 0.2.8의 문서를 새 README로 교체한 뒤에만 원본 확인을 맡긴다.
!macro NSIS_HOOK_POSTINSTALL
  ${If} ${FileExists} "$INSTDIR\LICENSE.txt"
  ${OrIf} ${FileExists} "$INSTDIR\THIRD_PARTY_NOTICES.md"
  ${OrIf} ${FileExists} "$INSTDIR\THIRD_PARTY_LICENSES.txt"
  ${OrIf} ${FileExists} "$INSTDIR\LICENSE-ESPCN.txt"
    ExecWait '"$INSTDIR\${MAINBINARYNAME}.exe" --opencam-upgrade-notices'
  ${EndIf}
!macroend
