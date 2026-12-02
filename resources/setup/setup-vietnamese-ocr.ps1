# OpenScreen — cai dat OCR tieng Viet cho Windows.Media.Ocr
# Self-elevating: chuyen sang quyen admin neu cap thap, kiem tra + cai
# Language.OCR / Language.Basic cho tieng Viet, roi xac nhan ket qua.

$ErrorActionPreference = "Stop"

function Test-IsAdmin {
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    return ([Security.Principal.WindowsPrincipal]$identity).IsInRole(
        [Security.Principal.WindowsBuiltInRole]::Administrator)
}

function Add-UserLanguage {
    # Khong can admin: them vi-VN vao danh sach ngon ngu cua user.
    try {
        $list = Get-WinUserLanguageList
        if ($list.LanguageTag -notcontains "vi-VN" -and $list.LanguageTag -notcontains "vi") {
            $list.Add("vi-VN")
            Set-WinUserLanguageList $list -Force | Out-Null
            Write-Host "[OK] Da them tieng Viet vao danh sach ngon ngu nguoi dung."
        }
        else {
            Write-Host "[OK] Tieng Viet da co trong danh sach ngon ngu nguoi dung."
        }
    }
    catch {
        Write-Warning "Khong cap nhat duoc danh sach ngon ngu: $($_.Exception.Message)"
    }
}

function Test-OcrVietnamese {
    return (Test-Path "$env:WINDIR\OCR\vi-vn") -or (Test-Path "$env:WINDIR\OCR\vi-VN")
}

Write-Host "=== OpenScreen - Cai OCR tieng Viet cho Windows ==="
Write-Host ""

Add-UserLanguage

if (Test-OcrVietnamese) {
    Write-Host "[OK] OCR tieng Viet da duoc cai truoc do. Khong can lam gi them." -ForegroundColor Green
    Write-Host ""
    Read-Host "Nhan Enter de dong cua so"
    exit 0
}

if (-not (Test-IsAdmin)) {
    Write-Host "[..] Can quyen admin de cai OCR (Windows se hoi xac nhan UAC)..."
    $arguments = @("-NoProfile", "-ExecutionPolicy", "Bypass", "-File", $PSCommandPath)
    try {
        Start-Process powershell.exe -Verb RunAs -Wait -ArgumentList $arguments
    }
    catch {
        Write-Warning "Ban da tu choi UAC. Chua cai duoc OCR tieng Viet."
        Write-Host "Ban co the cai thu cong: mo PowerShell (Admin) va chay:"
        Write-Host '  Add-WindowsCapability -Online -Name "Language.OCR~~~vi-VN~0.0.1.0"'
        Write-Host ""
        Read-Host "Nhan Enter de dong cua so"
    }
    exit 0
}

# ---- phan admin ----
Write-Host "[..] Dang cai OCR tieng Viet tu Windows Update (20-60 MB)..."
$installedAny = $false
foreach ($name in @("Language.OCR~~~vi-VN~0.0.1.0", "Language.Basic~~~vi-VN~0.0.1.0")) {
    try {
        $cap = Get-WindowsCapability -Online -Name $name -ErrorAction Stop
        if ($cap.State -ne "Installed") {
            Write-Host "     cai $name ..."
            Add-WindowsCapability -Online -Name $name | Out-Null
            $installedAny = $true
        }
        else {
            Write-Host "[OK] $name da cai san."
        }
    }
    catch {
        Write-Warning "Loi voi $name : $($_.Exception.Message)"
    }
}

if (Test-OcrVietnamese) {
    Write-Host ""
    Write-Host "[XONG] OCR tieng Viet da san sang!" -ForegroundColor Green
    Write-Host "  - Mo OpenScreen (neu dang mo thi khoi dong lai app) va thu chup man hinh -> Text actions."
    if (-not $installedAny) {
        Write-Host "  - Neu Windows chua nhan ngon ngu, DANG XUAT/DANG NHAP LAI mot lan."
    }
}
else {
    Write-Host ""
    Write-Warning "Windows chua tao thu muc $env:WINDIR\OCR\vi-vn."
    Write-Host "  - Kiem tra internet/Windows Update roi chay lai script nay,"
    Write-Host "    hoac lam theo Cach B trong file HUONG-DAN-CAI-DAT.txt."
}
Write-Host ""
Read-Host "Nhan Enter de dong cua so"
