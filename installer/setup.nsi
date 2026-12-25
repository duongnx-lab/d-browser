; Bộ cài D-Browser. Dựng:  makensis -DVERSION=1.2.0 -DSRC=<thư mục chứa D-Browser.exe> setup.nsi
; Cài cho riêng người dùng hiện tại, không cần quyền quản trị.
; Tham số: /S cài im lặng, /OPEN cài xong mở D-Browser, /D=<thư mục>
Unicode true
SetCompressor /SOLID lzma
RequestExecutionLevel user
!include MUI2.nsh
!include LogicLib.nsh
!include FileFunc.nsh

!define KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\D-Browser"
Name "D-Browser"
OutFile "D-Browser-Setup.exe"
InstallDir "$LOCALAPPDATA\Programs\D-Browser"
InstallDirRegKey HKCU "${KEY}" "InstallLocation"
BrandingText "D-Browser ${VERSION} - Thái Dương"
VIProductVersion "${VERSION}.0"
VIAddVersionKey /LANG=1066 "ProductName" "D-Browser"
VIAddVersionKey /LANG=1066 "CompanyName" "Thai Duong"
VIAddVersionKey /LANG=1066 "FileDescription" "Bộ cài D-Browser"
VIAddVersionKey /LANG=1066 "FileVersion" "${VERSION}"
VIAddVersionKey /LANG=1066 "ProductVersion" "${VERSION}"
VIAddVersionKey /LANG=1066 "LegalCopyright" "GPL-3.0"

!define MUI_ICON "..\assets\app.ico"
!define MUI_UNICON "..\assets\app.ico"
!define MUI_ABORTWARNING
!define MUI_COMPONENTSPAGE_NODESC
!define MUI_FINISHPAGE_RUN "$INSTDIR\D-Browser.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Mở D-Browser"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "Vietnamese"

; Chờ D-Browser đóng hẳn: file đang chạy thì không mở để ghi được.
!macro WaitClosed un
Function ${un}WaitClosed
  StrCpy $1 0
  IfSilent +2
  StrCpy $1 34
  again:
    IfFileExists "$INSTDIR\D-Browser.exe" 0 free
    ClearErrors
    FileOpen $0 "$INSTDIR\D-Browser.exe" a
    IfErrors busy
    FileClose $0
    Goto free
  busy:
    IntOp $1 $1 + 1
    Sleep 500
    IntCmp $1 40 0 again 0
    IfSilent 0 ask
    SetErrorLevel 2
    Quit
  ask:
    StrCpy $1 34
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "D-Browser đang chạy. Hãy đóng mọi cửa sổ D-Browser rồi bấm Thử lại." IDRETRY again
    Quit
  free:
  Sleep 500 ; để aria2c tắt nốt
FunctionEnd
!macroend
!insertmacro WaitClosed ""
!insertmacro WaitClosed "un."

Section "D-Browser" Main
  SectionIn RO
  Call WaitClosed
  SetOutPath "$INSTDIR\tools"
  File "${SRC}\tools\aria2c.exe"
  File "${SRC}\tools\aria2-COPYING.txt"
  SetOutPath "$INSTDIR"
  File "${SRC}\WebView2Loader.dll"
  File "${SRC}\README.md"
  File "${SRC}\LICENSE.txt"
  File "${SRC}\D-Browser.exe"
  WriteUninstaller "$INSTDIR\Go-cai-dat.exe"
  CreateShortcut "$SMPROGRAMS\D-Browser.lnk" "$INSTDIR\D-Browser.exe"
  WriteRegStr HKCU "${KEY}" "DisplayName" "D-Browser"
  WriteRegStr HKCU "${KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${KEY}" "Publisher" "Thái Dương"
  WriteRegStr HKCU "${KEY}" "DisplayIcon" "$INSTDIR\D-Browser.exe"
  WriteRegStr HKCU "${KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${KEY}" "UninstallString" '"$INSTDIR\Go-cai-dat.exe"'
  WriteRegStr HKCU "${KEY}" "QuietUninstallString" '"$INSTDIR\Go-cai-dat.exe" /S'
  WriteRegDWORD HKCU "${KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${KEY}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD HKCU "${KEY}" "EstimatedSize" "$0"
SectionEnd

Section "Biểu tượng ngoài màn hình nền" Desktop
  ; cập nhật im lặng thì không tạo lại biểu tượng mà người dùng đã xoá
  IfSilent +2
  CreateShortcut "$DESKTOP\D-Browser.lnk" "$INSTDIR\D-Browser.exe"
SectionEnd

Function .onInstSuccess
  IfSilent 0 done
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/OPEN" $1
  IfErrors done
  Exec '"$INSTDIR\D-Browser.exe"'
  done:
FunctionEnd

Section "Uninstall"
  Call un.WaitClosed
  ExecWait '"$INSTDIR\D-Browser.exe" --unregister'
  Delete "$INSTDIR\D-Browser.exe"
  Delete "$INSTDIR\WebView2Loader.dll"
  Delete "$INSTDIR\README.md"
  Delete "$INSTDIR\LICENSE.txt"
  Delete "$INSTDIR\tools\aria2c.exe"
  Delete "$INSTDIR\tools\aria2-COPYING.txt"
  Delete "$INSTDIR\Go-cai-dat.exe"
  RMDir "$INSTDIR\tools"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\D-Browser.lnk"
  Delete "$DESKTOP\D-Browser.lnk"
  DeleteRegKey HKCU "${KEY}"
  MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "Xoá luôn dữ liệu duyệt web của D-Browser (dấu trang, lịch sử, mật khẩu đã lưu, tiện ích)?$\n$\nChọn Không nếu bạn định cài lại. File đã tải về không bị ảnh hưởng." /SD IDNO IDNO keep
  RMDir /r "$LOCALAPPDATA\D-Browser"
  keep:
SectionEnd
