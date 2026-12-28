; Tauri includes this file before the installer pages, so these texts replace the NSIS defaults.
; Save as UTF-8 with BOM.

Caption "에고버스 런처 설치"
UninstallCaption "에고버스 런처 제거"

; The NSIS default for Korean is Gulim.
SetFont /LANG=1042 "맑은 고딕" 9

!define MUI_HEADERIMAGE_RIGHT

!define MUI_WELCOMEPAGE_TITLE "에고버스 런처"
!define MUI_WELCOMEPAGE_TEXT "에고버스 서버에 바로 접속하는 전용 런처입니다.$\r$\n$\r$\n마인크래프트와 모드는 처음 플레이할 때 자동으로 준비됩니다."

; The folder page is the first one with a header, so it takes these two.
!define MUI_PAGE_HEADER_TEXT "설치 위치"
!define MUI_PAGE_HEADER_SUBTEXT "바꿀 필요가 없으면 그대로 넘어가 주세요."
!define MUI_DIRECTORYPAGE_TEXT_TOP "에고버스 런처를 설치할 폴더입니다."

!define MUI_FINISHPAGE_TITLE "설치를 마쳤습니다"
!define MUI_FINISHPAGE_TEXT "이제 에고버스에 접속할 수 있습니다."
!define MUI_FINISHPAGE_RUN_TEXT "에고버스 런처 실행"

!define MUI_UNCONFIRMPAGE_TEXT_TOP "에고버스 런처를 이 PC에서 제거합니다."

; Go straight to the finish page. A failed install still stops on the log.
!macro NSIS_HOOK_POSTINSTALL
  SetAutoClose true
!macroend
