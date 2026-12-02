!macro customInstall
  DetailPrint "Installing OpenScreen OCR Windows service"
  nsExec::ExecToLog '"$SYSDIR\sc.exe" stop OpenScreenOCR'
  nsExec::ExecToLog '"$SYSDIR\sc.exe" delete OpenScreenOCR'
  Sleep 1000
  ExpandEnvStrings $0 "%ProgramData%\OpenScreen\ocr-runtime"
  CreateDirectory "$0"
  nsExec::ExecToLog '"$SYSDIR\sc.exe" create OpenScreenOCR binPath= "\"$INSTDIR\resources\electron\native\bin\win32-x64\openscreen-ocr-service-wrapper.exe\" --service --exe \"$INSTDIR\resources\ocr-service\openscreen-ocr-service.exe\" --resources \"$INSTDIR\resources\" --data \"$0\"" start= auto DisplayName= "OpenScreen OCR Service"'
  nsExec::ExecToLog '"$SYSDIR\sc.exe" description OpenScreenOCR "Local OCR service used by OpenScreen guide capture."'
  nsExec::ExecToLog '"$SYSDIR\sc.exe" start OpenScreenOCR'

  ; --- Vietnamese OCR best-effort (installer runs elevated) ---
  ; Only when this user already uses Vietnamese and Windows lacks the OCR
  ; capability. Fire-and-forget: never blocks or fails the installation.
  DetailPrint "Checking Vietnamese OCR capability (background, best effort)"
  ExpandEnvStrings $1 "%ProgramData%\OpenScreen"
  CreateDirectory "$1"
  nsExec::Exec '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -WindowStyle Hidden -Command "$$u = Get-WinUserLanguageList; if ($$u.LanguageTag -contains 'vi-VN' -or $$u.LanguageTag -contains 'vi') { $$p1 = Join-Path $$env:WINDIR 'OCR\vi-vn'; $$p2 = Join-Path $$env:WINDIR 'OCR\vi-VN'; $$log = Join-Path $$env:ProgramData 'OpenScreen\setup-vi-ocr.log'; if (-not (Test-Path $$p1) -and -not (Test-Path $$p2)) { try { Add-WindowsCapability -Online -Name 'Language.OCR~~~vi-VN~0.0.1.0' | Out-File $$log } catch { 'error installing capability' | Out-File $$log } } else { 'already installed' | Out-File $$log } } else { 'user does not use Vietnamese' | Out-File $$log }"' $2

  ; --- Start Menu shortcuts: setup guide + one-click Vietnamese OCR ---
  CreateShortcut "$SMPROGRAMS\OpenScreen Hướng dẫn cài đặt.lnk" "$INSTDIR\resources\setup\HUONG-DAN-CAI-DAT.txt"
  CreateShortcut "$SMPROGRAMS\OpenScreen Cài OCR tiếng Việt.lnk" "$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" '-NoProfile -ExecutionPolicy Bypass -File "$INSTDIR\resources\setup\setup-vietnamese-ocr.ps1"'

!macroend

!macro customUnInstall
  DetailPrint "Removing OpenScreen OCR Windows service"
  nsExec::ExecToLog '"$SYSDIR\sc.exe" stop OpenScreenOCR'
  nsExec::ExecToLog '"$SYSDIR\sc.exe" delete OpenScreenOCR'
  Delete "$SMPROGRAMS\OpenScreen Hướng dẫn cài đặt.lnk"
  Delete "$SMPROGRAMS\OpenScreen Cài OCR tiếng Việt.lnk"
  ${ifNot} ${isUpdated}
    DetailPrint "Removing OpenScreen Windows startup entry"
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "OpenScreen"
  ${endif}
!macroend
