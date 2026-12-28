<#
.SYNOPSIS
    Sao lưu trực tuyến an toàn (Online Hot Backup - VACUUM INTO) và kiểm tra SHA-256 cho cơ sở dữ liệu Oncord.
#>
param(
    [string]$BackupDir = "$env:LOCALAPPDATA\Oncord\backups"
)
$ErrorActionPreference = "Stop"

$SqliteExe = "C:\msys64\ucrt64\bin\sqlite3.exe"
if (-not (Test-Path $SqliteExe)) {
    $SqliteExe = (Get-Command sqlite3).Source
}

New-Item -ItemType Directory -Force -Path $BackupDir | Out-Null
$stamp = Get-Date -Format "yyyyMMdd_HHmmss"

foreach ($item in @(
    @{ Name = "server_oncord"; Path = "$env:LOCALAPPDATA\Oncord\server\oncord.db" },
    @{ Name = "client_messages"; Path = "$env:LOCALAPPDATA\Oncord\client\local_messages.db" }
)) {
    if (Test-Path $item.Path) {
        $dest = Join-Path $BackupDir "$($item.Name)_$stamp.db"
        $escaped = $dest.Replace("'", "''")
        & $SqliteExe $item.Path "VACUUM INTO '$escaped';"
        $integrity = & $SqliteExe $dest "PRAGMA integrity_check;"
        $hash = (Get-FileHash -Algorithm SHA256 -Path $dest).Hash
        Write-Host "Đã sao lưu $($item.Name) -> $dest | Integrity: $integrity | SHA256: $hash"
    }
}
