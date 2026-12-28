<#
.SYNOPSIS
    Bộ đo Benchmark thực tế toàn bộ cây tiến trình của Oncord trên Windows (Mục 4.3 & 4.4).
    Đo tách biệt:
      - Tiến trình chính (oncord-desktop.exe)
      - Toàn bộ tiến trình con WebView2 (msedgewebview2.exe thuộc cây tiến trình Oncord)
      - Tổng RAM toàn ứng dụng: Private Working Set (chuẩn Task Manager), Total Working Set & Private Bytes
      - Mức sử dụng CPU và Thời gian khởi động lạnh (Cold Start).
#>
param(
    [string]$DesktopExe = "$env:LOCALAPPDATA\Oncord-Build\target\release\oncord-desktop.exe",
    [string]$ServerExe = "$env:LOCALAPPDATA\Oncord-Build\target\release\oncord-server.exe",
    [string]$OutputJson = "$PSScriptRoot\latest_benchmark_results.json"
)

$ErrorActionPreference = "Stop"

function Get-ProcessTreeMetrics {
    param([int]$RootPid)
    $allProcs = Get-CimInstance Win32_Process
    $perfRows = Get-CimInstance Win32_PerfFormattedData_PerfProc_Process

    $perfByPid = @{}
    foreach ($r in $perfRows) {
        $perfByPid[[int]$r.IDProcess] = $r
    }

    # BFS to collect entire descendant process tree + any msedgewebview2.exe tagged with --webview-exe-name=oncord-desktop.exe
    $treePids = New-Object System.Collections.Generic.HashSet[int]
    $queue = New-Object System.Collections.Generic.Queue[int]
    $null = $treePids.Add($RootPid)
    $queue.Enqueue($RootPid)

    foreach ($p in $allProcs) {
        if ($p.Name -eq "msedgewebview2.exe" -and $p.CommandLine -like "*oncord-desktop.exe*") {
            $cid = [int]$p.ProcessId
            if ($treePids.Add($cid)) {
                $queue.Enqueue($cid)
            }
        }
    }

    while ($queue.Count -gt 0) {
        $cur = $queue.Dequeue()
        foreach ($p in $allProcs) {
            $childId = [int]$p.ProcessId
            if ([int]$p.ParentProcessId -eq $cur -and $p.Name -ne "oncord-server.exe" -and -not $treePids.Contains($childId)) {
                $null = $treePids.Add($childId)
                $queue.Enqueue($childId)
            }
        }
    }

    $mainPrivateWs = 0.0
    $mainTotalWs = 0.0
    $mainCommit = 0.0
    $childCount = 0
    $childPrivateWs = 0.0
    $childTotalWs = 0.0
    $childCommit = 0.0
    $cpuPct = 0.0

    foreach ($pidItem in $treePids) {
        $sysProc = Get-Process -Id $pidItem -ErrorAction SilentlyContinue
        if (-not $sysProc) { continue }
        $wsMb = [math]::Round($sysProc.WorkingSet64 / 1MB, 2)
        $commitMb = [math]::Round($sysProc.PrivateMemorySize64 / 1MB, 2)
        $privWsMb = if ($perfByPid.ContainsKey($pidItem)) {
            [math]::Round($perfByPid[$pidItem].WorkingSetPrivate / 1MB, 2)
        } else {
            $commitMb
        }
        $procCpu = if ($perfByPid.ContainsKey($pidItem)) {
            [double]$perfByPid[$pidItem].PercentProcessorTime
        } else { 0.0 }
        $cpuPct += $procCpu

        if ($pidItem -eq $RootPid) {
            $mainPrivateWs = $privWsMb
            $mainTotalWs = $wsMb
            $mainCommit = $commitMb
        } else {
            $childCount += 1
            $childPrivateWs += $privWsMb
            $childTotalWs += $wsMb
            $childCommit += $commitMb
        }
    }

    return [ordered]@{
        main_private_ws_mb   = [math]::Round($mainPrivateWs, 2)
        main_working_set_mb  = [math]::Round($mainTotalWs, 2)
        main_private_bytes_mb = [math]::Round($mainCommit, 2)
        child_process_count  = $childCount
        child_private_ws_mb  = [math]::Round($childPrivateWs, 2)
        child_working_set_mb = [math]::Round($childTotalWs, 2)
        total_private_ws_mb  = [math]::Round($mainPrivateWs + $childPrivateWs, 2)
        total_working_set_mb = [math]::Round($mainTotalWs + $childTotalWs, 2)
        total_commit_mb      = [math]::Round($mainCommit + $childCommit, 2)
        cpu_percent          = [math]::Round($cpuPct / [Environment]::ProcessorCount, 2)
    }
}

function Stop-OncordDesktopClean {
    param([int]$RootPid)
    Stop-Process -Id $RootPid -Force -ErrorAction SilentlyContinue
    Get-CimInstance Win32_Process | Where-Object {
        $_.Name -eq "msedgewebview2.exe" -and $_.CommandLine -like "*oncord-desktop.exe*"
    } | ForEach-Object {
        Stop-Process -Id ([int]$_.ProcessId) -Force -ErrorAction SilentlyContinue
    }
    Start-Sleep -Seconds 2
}

$os = Get-CimInstance Win32_OperatingSystem
$cpu = Get-CimInstance Win32_Processor | Select-Object -First 1

$report = [ordered]@{
    measured_at_utc = (Get-Date).ToUniversalTime().ToString("o")
    machine = [ordered]@{
        os_caption = $os.Caption
        os_build   = $os.BuildNumber
        cpu_name   = $cpu.Name
        cores      = $cpu.NumberOfLogicalProcessors
        ram_gb     = [math]::Round($os.TotalVisibleMemorySize / 1MB, 1)
    }
    scenarios = @()
}

if (-not (Test-Path $DesktopExe)) {
    throw "Chưa tìm thấy bản build Release tại $DesktopExe. Hãy chạy cargo build --release trước."
}

# Start local Oncord Server + SFU for real benchmark (optional when testing against 24/7 Cloud)
$srvProc = $null
if (-not [string]::IsNullOrWhiteSpace($ServerExe) -and (Test-Path $ServerExe)) {
    $srvProc = Start-Process -FilePath $ServerExe -PassThru -WindowStyle Hidden
    Start-Sleep -Seconds 2
}

try {
    # Scenario 1 & 2: Full UI Mode (Mode B - Main Window + WebView2)
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $appFull = Start-Process -FilePath $DesktopExe -PassThru
    while (-not $appFull.MainWindowHandle -and $sw.ElapsedMilliseconds -lt 8000) {
        Start-Sleep -Milliseconds 40
        $appFull.Refresh()
    }
    $coldStartMs = $sw.ElapsedMilliseconds
    Start-Sleep -Seconds 5 # Allow WebView2 child tree to settle completely
    if ($appFull.HasExited) { throw "oncord-desktop.exe exited unexpectedly in Mode B!" }
    $mFull1 = Get-ProcessTreeMetrics -RootPid $appFull.Id
    Start-Sleep -Seconds 3
    $mFull2 = Get-ProcessTreeMetrics -RootPid $appFull.Id

    $report.scenarios += [ordered]@{
        id               = "scenario_1_2_mode_b_full_ui"
        name             = "Mode B — Giao diện chính mở đầy đủ (oncord-desktop + cây tiến trình WebView2)"
        cold_start_ms    = $coldStartMs
        settled_sample_1 = $mFull1
        settled_sample_2 = $mFull2
        target_ram_mb    = 200
        pass_target      = ($mFull2.total_private_ws_mb -lt 200.0)
    }
    Stop-OncordDesktopClean -RootPid $appFull.Id

    # Scenario 3: Background Minimal Mode (Mode A - Idle Tray, 0 WebView2 processes)
    $appMinIdle = Start-Process -FilePath $DesktopExe -ArgumentList "--minimal" -PassThru
    Start-Sleep -Seconds 3
    if ($appMinIdle.HasExited) { throw "oncord-desktop.exe exited unexpectedly in Mode A Idle!" }
    $mMinIdle = Get-ProcessTreeMetrics -RootPid $appMinIdle.Id
    $report.scenarios += [ordered]@{
        id            = "scenario_3_mode_a_background_idle"
        name          = "Mode A — Chạy nền khay hệ thống (0 tiến trình WebView2)"
        metrics       = $mMinIdle
        target_ram_mb = 100
        pass_target   = ($mMinIdle.total_private_ws_mb -lt 100.0)
    }
    Stop-OncordDesktopClean -RootPid $appMinIdle.Id

    # Scenario 4 & 6: Active Encrypted Voice Room + Neural RNNoise DSP in Mode A (< 100 MB target!)
    $appVoiceMin = Start-Process -FilePath $DesktopExe -ArgumentList "--minimal","--bench-voice-loop" -PassThru
    Start-Sleep -Seconds 5
    if ($appVoiceMin.HasExited) { throw "oncord-desktop.exe exited unexpectedly in Mode A Active Voice!" }
    $mVoiceMin1 = Get-ProcessTreeMetrics -RootPid $appVoiceMin.Id
    Start-Sleep -Seconds 4
    $mVoiceMin2 = Get-ProcessTreeMetrics -RootPid $appVoiceMin.Id
    $report.scenarios += [ordered]@{
        id               = "scenario_4_6_mode_a_active_voice_rnnoise"
        name             = "Mode A — Đang tham gia Voice Chat (Opus 32kbps + RNNoise + AEAD UDP) với UI ẩn"
        settled_sample_1 = $mVoiceMin1
        settled_sample_2 = $mVoiceMin2
        peak_private_mb  = [math]::Max($mVoiceMin1.total_private_ws_mb, $mVoiceMin2.total_private_ws_mb)
        target_ram_mb    = 100
        pass_target      = ($mVoiceMin2.total_private_ws_mb -lt 100.0)
    }
    Stop-OncordDesktopClean -RootPid $appVoiceMin.Id

    # Scenario 5: Active Encrypted Voice Room + Neural RNNoise DSP with Full UI Open (Mode B < 200 MB target!)
    $appVoiceFull = Start-Process -FilePath $DesktopExe -ArgumentList "--bench-voice-loop" -PassThru
    Start-Sleep -Seconds 6
    if ($appVoiceFull.HasExited) { throw "oncord-desktop.exe exited unexpectedly in Mode B Active Voice!" }
    $mVoiceFull = Get-ProcessTreeMetrics -RootPid $appVoiceFull.Id
    $report.scenarios += [ordered]@{
        id            = "scenario_5_mode_b_active_voice_with_full_ui"
        name          = "Mode B — Đang tham gia Voice Chat (Opus + RNNoise) với giao diện chính mở"
        metrics       = $mVoiceFull
        target_ram_mb = 200
        pass_target   = ($mVoiceFull.total_private_ws_mb -lt 200.0)
    }
    Stop-OncordDesktopClean -RootPid $appVoiceFull.Id

    if ($srvProc) {
        $mSrv = Get-ProcessTreeMetrics -RootPid $srvProc.Id
        $report.server_sfu_metrics = $mSrv
    }
} finally {
    if ($srvProc) {
        Stop-Process -Id $srvProc.Id -Force -ErrorAction SilentlyContinue
    }
}

$jsonOut = $report | ConvertTo-Json -Depth 6
[System.IO.File]::WriteAllText($OutputJson, $jsonOut, [System.Text.Encoding]::UTF8)
Write-Host "=== KẾT QUẢ BENCHMARK ONCORD ==="
Write-Host $jsonOut
