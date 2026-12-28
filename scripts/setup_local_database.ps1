<#
.SYNOPSIS
    Cài đặt và khởi tạo đầy đủ Cơ sở dữ liệu SQLite (WAL + FTS5) cục bộ cho Oncord trên máy Windows hiện tại.
    Tối ưu lưu trữ tin nhắn văn bản cục bộ siêu nhẹ (< vài MB) tại %LOCALAPPDATA%\Oncord.
#>
$ErrorActionPreference = "Stop"

$SqliteExe = "C:\msys64\ucrt64\bin\sqlite3.exe"
if (-not (Test-Path $SqliteExe)) {
    $found = Get-Command sqlite3 -ErrorAction SilentlyContinue
    if ($found) { $SqliteExe = $found.Source }
    else { throw "Không tìm thấy sqlite3.exe trên hệ thống." }
}

$RepoRoot = Split-Path -Parent $PSScriptRoot
$ServerMigration = Join-Path $RepoRoot "crates\oncord-server\migrations\0001_init_sqlite.sql"
$ClientMigration = Join-Path $RepoRoot "apps\desktop\src-tauri\migrations\0001_client_local_vault.sql"

$OncordBase = Join-Path $env:LOCALAPPDATA "Oncord"
$ServerDir = Join-Path $OncordBase "server"
$ClientDir = Join-Path $OncordBase "client"
New-Item -ItemType Directory -Force -Path $ServerDir | Out-Null
New-Item -ItemType Directory -Force -Path $ClientDir | Out-Null

$ServerDb = Join-Path $ServerDir "oncord.db"
$ClientDb = Join-Path $ClientDir "local_messages.db"

Write-Host "=== [1/3] Khởi tạo Cơ sở dữ liệu Máy chủ Oncord (SQLite WAL + FTS5) ==="
Get-Content -Raw $ServerMigration | & $SqliteExe $ServerDb
& $SqliteExe $ServerDb "PRAGMA journal_mode=WAL; INSERT OR IGNORE INTO schema_migrations(version, name) VALUES (1, '0001_init_sqlite');" | Out-Null

Write-Host "=== [2/3] Khởi tạo Kho lưu trữ Tin nhắn Cục bộ Client (Giới hạn RAM Cache 1 MB) ==="
Get-Content -Raw $ClientMigration | & $SqliteExe $ClientDb

Write-Host "=== [3/3] Kiểm tra toàn vẹn Schema (PRAGMA integrity_check) ==="
$srvCheck = & $SqliteExe $ServerDb "PRAGMA integrity_check;"
$cliCheck = & $SqliteExe $ClientDb "PRAGMA integrity_check;"
$tables = & $SqliteExe $ServerDb "SELECT name FROM sqlite_master WHERE type IN ('table',' trigger') ORDER BY name;"

Write-Host "Server DB : $ServerDb (Integrity: $srvCheck)"
Write-Host "Client DB : $ClientDb (Integrity: $cliCheck)"
Write-Host "Các bảng đã cài đặt: $($tables -join ', ')"
Write-Host "Hoàn tất cài đặt cơ sở dữ liệu Oncord trên máy!"
