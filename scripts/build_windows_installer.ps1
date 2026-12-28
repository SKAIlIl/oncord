<#
.SYNOPSIS
    Đóng gói bộ cài đặt hoàn chỉnh Oncord cho Windows 10/11 64-bit (Oncord_<version>_x64-setup.exe)
    bao gồm cả Oncord Desktop, Oncord Local Server/SFU, trình tự động tải WebView2 Runtime và mã băm SHA-256 cho Auto-Updater.
#>
param(
    [string]$Version = "0.1.0"
)
$ErrorActionPreference = "Stop"

$RepoRoot = Split-Path -Parent $PSScriptRoot
$TargetRelease = "$env:LOCALAPPDATA\Oncord-Build\target\release"
$DesktopBin = Join-Path $TargetRelease "oncord-desktop.exe"
$ServerBin = Join-Path $TargetRelease "oncord-server.exe"
$IconPath = Join-Path $RepoRoot "apps\desktop\src-tauri\icons\icon.ico"
$NsiScript = Join-Path $RepoRoot "installer\oncord_installer.nsi"
$DistDir = Join-Path $RepoRoot "dist-installer"
New-Item -ItemType Directory -Force -Path $DistDir | Out-Null

if (-not (Test-Path $DesktopBin) -or -not (Test-Path $ServerBin)) {
    throw "Chưa có file thực thi Release tại $TargetRelease. Hãy chạy cargo build --release trước."
}

$MakeNsis = "C:\msys64\ucrt64\bin\makensis.exe"
if (-not (Test-Path $MakeNsis)) {
    $MakeNsis = (Get-Command makensis).Source
}

$OutInstaller = Join-Path $DistDir "Oncord_${Version}_x64-setup.exe"

# Check if WebView2Loader.dll was emitted into target/release
$Wv2Dll = Join-Path $TargetRelease "WebView2Loader.dll"
$extraDefines = @()
if (Test-Path $Wv2Dll) {
    $extraDefines += "/DWEBVIEW2_LOADER_DLL=$Wv2Dll"
}

& $MakeNsis `
    "/DAPP_VERSION=$Version" `
    "/DOUT_FILE=$OutInstaller" `
    "/DDESKTOP_BIN=$DesktopBin" `
    "/DSERVER_BIN=$ServerBin" `
    "/DICON_PATH=$IconPath" `
    @extraDefines `
    $NsiScript

if ($LASTEXITCODE -ne 0) {
    throw "Đóng gói bộ cài đặt NSIS thất bại với mã lỗi $LASTEXITCODE"
}

$sha256 = (Get-FileHash -Algorithm SHA256 -Path $OutInstaller).Hash.ToLowerInvariant()
$sizeMb = [math]::Round((Get-Item $OutInstaller).Length / 1MB, 2)
Set-Content -Path "$OutInstaller.sha256" -Value "$sha256  Oncord_${Version}_x64-setup.exe" -Encoding UTF8

Write-Host "=== ĐÓNG GÓI BỘ CÀI WINDOWS THÀNH CÔNG ==="
Write-Host "Bộ cài đặt : $OutInstaller"
Write-Host "Dung lượng : $sizeMb MB"
Write-Host "SHA-256    : $sha256"
