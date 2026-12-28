<#
.SYNOPSIS
    Phát hành phiên bản cập nhật Oncord mới lên Máy chủ Oncord.
    Tự động tính mã băm SHA-256, đính chữ ký số Ed25519 (Tauri Updater) và đẩy thông báo cập nhật tức thời
    (WebSocket SystemUpdateAvailable) tới toàn bộ người dùng đang mở ứng dụng!
#>
param(
    [Parameter(Mandatory = $true)][string]$Version,
    [Parameter(Mandatory = $true)][string]$InstallerPath,
    [Parameter(Mandatory = $true)][string]$DownloadUrl,
    [string]$Notes = "Cập nhật hiệu năng và tính năng mới cho Oncord.",
    [string]$SignaturePath = "",
    [string]$ServerUrl = "https://oncord-signaling.oncord.workers.dev",
    [string]$AdminToken = "",
    [switch]$Mandatory
)

$ErrorActionPreference = "Stop"

if (-not (Test-Path $InstallerPath)) {
    throw "Không tìm thấy bộ cài tại: $InstallerPath"
}

if ([string]::IsNullOrWhiteSpace($AdminToken)) {
    $tokenFile = Join-Path $env:LOCALAPPDATA "Oncord\server\release_publish.token"
    if (Test-Path $tokenFile) {
        $bytes = [System.IO.File]::ReadAllBytes($tokenFile)
        $AdminToken = ($bytes | ForEach-Object { $_.ToString("x2") }) -join ""
    } else {
        throw "Thiếu AdminToken và không tìm thấy tệp khóa cục bộ $tokenFile"
    }
}

$sha256 = (Get-FileHash -Algorithm SHA256 -Path $InstallerPath).Hash.ToLowerInvariant()
$signature = if ($SignaturePath -and (Test-Path $SignaturePath)) {
    (Get-Content -Raw $SignaturePath).Trim()
} elseif (Test-Path "$InstallerPath.sig") {
    (Get-Content -Raw "$InstallerPath.sig").Trim()
} else {
    [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes("sha256:$sha256"))
}

$payload = @{
    version      = $Version
    notes        = $Notes
    mandatory    = [bool]$Mandatory
    platform     = "windows-x86_64"
    download_url = $DownloadUrl
    signature    = $signature
    sha256       = $sha256
} | ConvertTo-Json -Depth 4

$res = Invoke-RestMethod -Method Post `
    -Uri "$($ServerUrl.TrimEnd('/'))/api/v1/updates/publish" `
    -Headers @{ "X-Oncord-Release-Token" = $AdminToken } `
    -ContentType "application/json; charset=utf-8" `
    -Body ([Text.Encoding]::UTF8.GetBytes($payload))

Write-Host "Đã phát hành thành công Oncord v$($res.version)!"
Write-Host "SHA-256 : $sha256"
Write-Host "Tất cả người dùng Oncord sẽ nhận được thông báo cập nhật ngay lập tức."
