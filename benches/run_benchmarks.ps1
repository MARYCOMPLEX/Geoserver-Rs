<#
.SYNOPSIS
    Clean-Room End-to-End Performance Benchmark Orchestrator for GeoServer-RS.
.DESCRIPTION
    Measures all core performance targets specified in `docs/ARCHITECTURE.md` (§1.2)
    and `docs/MASTER_BACKLOG.md` (`PERF-02`, `PERF-04`, `PERF-05`):
      1. Cold-start latency (ms) across N runs (Target: < 150 ms)
      2. Idle RSS memory (MB) (Target: < 40 MB)
      3. 10,000-layer batch insert latency + post-10k RSS + 10k-layer restart cold-start ms
      4. Tile QPS, P99 latency, and L1 hit rate (auto-selects `k6` -> `oha` -> stdlib Python)
      5. Singleflight thundering-herd coalescing ratio (50 concurrent VUs -> 1 metatile render)
      6. WMS / WFS / WCS concurrent throughput (`bench_wms_wfs.js` when `k6` is present)

    Writes both structured JSON and Markdown reports under `benches/results/`.
    License: Apache-2.0 OR MIT (Clean-Room Decision D-11).
.EXAMPLE
    .\benches\run_benchmarks.ps1
.EXAMPLE
    .\benches\run_benchmarks.ps1 -Release -Build -LayerCount 10000 -ColdStartRuns 5
#>

[CmdletBinding()]
param(
    [string]$Binary = '',
    [switch]$Build,
    [switch]$Release,
    [int]$ColdStartRuns = 5,
    [int]$LayerCount = 10000,
    [int]$BatchSize = 500,
    [int]$StampedeConcurrency = 50,
    [int]$LoadDurationSecs = 15,
    [string]$OutputDir = '',
    [switch]$Skip10kLayers
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

# Mandatory proxy hygiene before cargo / localhost traffic
Remove-Item Env:HTTP_PROXY, Env:HTTPS_PROXY, Env:ALL_PROXY -ErrorAction SilentlyContinue

$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$RepoRoot  = (Resolve-Path (Join-Path $ScriptDir '..')).Path
if (-not $OutputDir) {
    $OutputDir = Join-Path $ScriptDir 'results'
}
New-Item -ItemType Directory -Force -Path $OutputDir | Out-Null

$PyHelper   = Join-Path $ScriptDir 'bench_http_fallback.py'
$K6Tiles    = Join-Path $ScriptDir 'bench_tiles.js'
$K6WmsWfs   = Join-Path $ScriptDir 'bench_wms_wfs.js'
$SampleData = Join-Path $RepoRoot 'assets\sample_data'

if ($Build) {
    Write-Host '[bench] Building gs-server via cargo...' -ForegroundColor Cyan
    Push-Location $RepoRoot
    try {
        $CargoArgs = @('build', '-p', 'gs-server')
        if ($Release) { $CargoArgs += '--release' }
        & cargo @CargoArgs
        if ($LASTEXITCODE -ne 0) { throw "cargo build failed with exit code $LASTEXITCODE" }
    } finally {
        Pop-Location
    }
}

if (-not $Binary) {
    $Candidates = @(
        (Join-Path $RepoRoot 'target\release\gs-server.exe'),
        (Join-Path $RepoRoot 'target\debug\gs-server.exe')
    )
    foreach ($c in $Candidates) {
        if (Test-Path $c) { $Binary = $c; break }
    }
}
if (-not $Binary -or -not (Test-Path $Binary)) {
    throw 'gs-server binary not found. Pass -Build or -Binary <path>.'
}

$PythonCmd = Get-Command python -ErrorAction SilentlyContinue
if (-not $PythonCmd) { $PythonCmd = Get-Command python3 -ErrorAction SilentlyContinue }
if (-not $PythonCmd) { throw 'Python 3.10+ required for benchmark orchestration.' }

$K6Cmd  = Get-Command k6 -ErrorAction SilentlyContinue
$OhaCmd = Get-Command oha -ErrorAction SilentlyContinue

function Get-FreeTcpPort {
    $Listener = [System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Loopback, 0)
    $Listener.Start()
    $Port = ($Listener.LocalEndpoint).Port
    $Listener.Stop()
    return [int]$Port
}

function New-MasterKeyBase64 {
    $Bytes = New-Object byte[] 32
    [System.Security.Cryptography.RandomNumberGenerator]::Create().GetBytes($Bytes)
    return [Convert]::ToBase64String($Bytes)
}

function Start-BenchServer {
    param(
        [string]$BinPath,
        [string]$DataDir,
        [int]$Port,
        [string]$MasterKey,
        [string]$AdminPass,
        [string]$AllowedPath
    )
    $TomlAllowed = $AllowedPath.Replace('\', '\\')
    $TomlDataDir = $DataDir.Replace('\', '\\')
    $CfgPath = Join-Path $DataDir 'geoserver.toml'
    @(
        "bind_addr = `"127.0.0.1:$Port`"",
        "data_dir = `"$TomlDataDir`"",
        '',
        '[security]',
        'allowed_hosts = ["127.0.0.1", "localhost"]',
        "local_path_whitelist = [`"$TomlAllowed`"]",
        'allow_anonymous_ogc_read = true',
        'bootstrap_sample_data = false'
    ) -join "`n" | Set-Content -Path $CfgPath -Encoding UTF8

    $Psi = New-Object System.Diagnostics.ProcessStartInfo
    $Psi.FileName = $BinPath
    $Psi.Arguments = "--config `"$CfgPath`" serve --bind 127.0.0.1:$Port --data-dir `"$DataDir`""
    $Psi.UseShellExecute = $false
    $Psi.RedirectStandardOutput = $true
    $Psi.RedirectStandardError = $true
    $Psi.CreateNoWindow = $true
    $Psi.EnvironmentVariables['GS_MODE'] = 'server_headless'
    $Psi.EnvironmentVariables['GS_DATA_DIR'] = $DataDir
    $Psi.EnvironmentVariables['GEOSERVER_RS_DATA_DIR'] = $DataDir
    $Psi.EnvironmentVariables['GEOSERVER_RS_CONFIG'] = $CfgPath
    $Psi.EnvironmentVariables['GS_BIND_ADDR'] = "127.0.0.1:$Port"
    $Psi.EnvironmentVariables['GEOSERVER_RS_BIND'] = "127.0.0.1:$Port"
    $Psi.EnvironmentVariables['GS_MASTER_KEY'] = $MasterKey
    $Psi.EnvironmentVariables['GS_ADMIN_PASSWORD'] = $AdminPass
    $Psi.EnvironmentVariables['GEOSERVER_RS_ADMIN_PASSWORD'] = $AdminPass
    $Psi.EnvironmentVariables['GS_RUNTIME__ALLOWED_LOCAL_PATHS'] = $AllowedPath
    $Psi.EnvironmentVariables['GS_SECURITY__DEFAULT_ACL_POLICY'] = 'allow_read'
    $Psi.EnvironmentVariables['GS_LOG_LEVEL'] = 'warn'

    $Sw = [System.Diagnostics.Stopwatch]::StartNew()
    $Proc = [System.Diagnostics.Process]::Start($Psi)
    $ReadyUrl = "http://127.0.0.1:$Port/readyz"
    $Deadline = (Get-Date).AddSeconds(30)
    $Ready = $false

    while ((Get-Date) -lt $Deadline) {
        if ($Proc.HasExited) {
            $ErrOut = $Proc.StandardError.ReadToEnd()
            throw "gs-server exited prematurely (code=$($Proc.ExitCode)): $ErrOut"
        }
        try {
            $Resp = Invoke-WebRequest -Uri $ReadyUrl -UseBasicParsing -TimeoutSec 2
            if ($Resp.StatusCode -eq 200) {
                $Sw.Stop()
                $Ready = $true
                break
            }
        } catch {
            Start-Sleep -Milliseconds 15
        }
    }
    if (-not $Ready) {
        try { $Proc.Kill() } catch {}
        throw "Timed out waiting for $ReadyUrl"
    }

    Start-Sleep -Milliseconds 250
    $Proc.Refresh()
    $RssMb = [Math]::Round($Proc.WorkingSet64 / 1MB, 2)
    return [PSCustomObject]@{
        Process     = $Proc
        Port        = $Port
        ColdStartMs = [Math]::Round($Sw.Elapsed.TotalMilliseconds, 2)
        RssMb       = $RssMb
    }
}

function Stop-BenchServer {
    param($Handle)
    if ($null -ne $Handle -and $null -ne $Handle.Process -and -not $Handle.Process.HasExited) {
        try {
            $Handle.Process.Kill()
            $Handle.Process.WaitForExit(5000) | Out-Null
        } catch {}
    }
}

$AdminPass = 'BenchAdmin!2026'
$MasterKey = New-MasterKeyBase64
$TempRoot  = Join-Path ([System.IO.Path]::GetTempPath()) ("gs_bench_" + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force -Path $TempRoot | Out-Null

$Report = [ordered]@{
    timestamp_utc = (Get-Date).ToUniversalTime().ToString('o')
    binary        = $Binary
    binary_mb     = [Math]::Round((Get-Item $Binary).Length / 1MB, 2)
    targets       = @{
        cold_start_ms_target = 150
        idle_rss_mb_target   = 40
    }
    cold_start    = $null
    batch_10k     = $null
    restart_10k   = $null
    singleflight  = $null
    tile_load     = $null
    wms_wfs_load  = $null
}

$ActiveSrv = $null
try {
    # ------------------------------------------------------------------------
    # 1. Cold-Start Latency (ms) & Idle RSS (MB)
    # ------------------------------------------------------------------------
    Write-Host "`n[bench] 1/5 Measuring Cold-Start & Idle RSS ($ColdStartRuns runs)..." -ForegroundColor Cyan
    $ColdSamples = New-Object System.Collections.Generic.List[double]
    $RssSamples  = New-Object System.Collections.Generic.List[double]

    for ($i = 1; $i -le $ColdStartRuns; $i++) {
        $RunDir = Join-Path $TempRoot "cold_$i"
        New-Item -ItemType Directory -Force -Path $RunDir | Out-Null
        $Port = Get-FreeTcpPort
        $Srv = Start-BenchServer -BinPath $Binary -DataDir $RunDir -Port $Port -MasterKey $MasterKey -AdminPass $AdminPass -AllowedPath $SampleData
        $ColdSamples.Add($Srv.ColdStartMs)
        $RssSamples.Add($Srv.RssMb)
        Write-Host ("  Run {0}/{1}: cold_start={2} ms, idle_rss={3} MB" -f $i, $ColdStartRuns, $Srv.ColdStartMs, $Srv.RssMb)
        Stop-BenchServer $Srv
    }

    $SortedCold = @($ColdSamples | Sort-Object)
    $SortedRss  = @($RssSamples  | Sort-Object)
    $MedIdx = [Math]::Floor($SortedCold.Count / 2)
    $Report.cold_start = @{
        runs         = $ColdStartRuns
        min_ms       = $SortedCold[0]
        median_ms    = $SortedCold[$MedIdx]
        max_ms       = $SortedCold[$SortedCold.Count - 1]
        idle_rss_mb  = $SortedRss[$MedIdx]
        meets_target = ($SortedCold[$MedIdx] -lt 150.0) -and ($SortedRss[$MedIdx] -lt 40.0)
    }

    # ------------------------------------------------------------------------
    # 2. Boot Persistent Server for Layer/Tile/Protocol Benchmarks
    # ------------------------------------------------------------------------
    $MainDir = Join-Path $TempRoot 'main_data'
    New-Item -ItemType Directory -Force -Path $MainDir | Out-Null
    $MainPort = Get-FreeTcpPort
    $BaseUrl = "http://127.0.0.1:$MainPort"
    $ActiveSrv = Start-BenchServer -BinPath $Binary -DataDir $MainDir -Port $MainPort -MasterKey $MasterKey -AdminPass $AdminPass -AllowedPath $SampleData

    # Seed sample provinces & cities layers via verify_e2e.py catalog suite
    Write-Host "`n[bench] 2/5 Seeding sample layers for tile & OGC load benchmarks..." -ForegroundColor Cyan
    $E2eScript = Join-Path $RepoRoot 'tests\e2e\verify_e2e.py'
    & $PythonCmd.Source $E2eScript --base-url $BaseUrl --admin-password $AdminPass --suites security,catalog | Out-Null

    # ------------------------------------------------------------------------
    # 3. Singleflight Coalescing Ratio (50 Concurrent VUs -> 1 Cold Tile)
    # ------------------------------------------------------------------------
    Write-Host "`n[bench] 3/5 Measuring Singleflight Coalescing Ratio ($StampedeConcurrency concurrent VUs)..." -ForegroundColor Cyan
    $SfJson = Join-Path $OutputDir 'singleflight.json'
    & $PythonCmd.Source $PyHelper singleflight `
        --base-url $BaseUrl `
        --layer 'e2e:provinces' `
        --z 7 --x 104 --y 50 --ext png `
        --concurrency $StampedeConcurrency `
        --out $SfJson | Out-Null
    $Report.singleflight = Get-Content $SfJson -Raw | ConvertFrom-Json

    # ------------------------------------------------------------------------
    # 4. Tile QPS & P99 + WMS/WFS/WCS Load (`k6` -> `oha` -> Python fallback)
    # ------------------------------------------------------------------------
    Write-Host "`n[bench] 4/5 Measuring Tile QPS, P99 Latency & OGC Protocol Throughput..." -ForegroundColor Cyan
    $TileJson = Join-Path $OutputDir 'tiles_summary.json'
    if ($K6Cmd) {
        Write-Host "  Using k6 ($($K6Cmd.Source))" -ForegroundColor Green
        & $K6Cmd.Source run `
            -e "GS_BASE_URL=$BaseUrl" `
            -e 'GS_LAYER=e2e:provinces' `
            -e "GS_DURATION=${LoadDurationSecs}s" `
            -e "GS_SUMMARY_OUT=$TileJson" `
            $K6Tiles
        if (Test-Path $TileJson) {
            $Report.tile_load = Get-Content $TileJson -Raw | ConvertFrom-Json
        }
        $WmsJson = Join-Path $OutputDir 'wms_wfs_summary.json'
        & $K6Cmd.Source run `
            -e "GS_BASE_URL=$BaseUrl" `
            -e "GS_DURATION=${LoadDurationSecs}s" `
            -e "GS_SUMMARY_OUT=$WmsJson" `
            $K6WmsWfs
        if (Test-Path $WmsJson) {
            $Report.wms_wfs_load = Get-Content $WmsJson -Raw | ConvertFrom-Json
        }
    } elseif ($OhaCmd) {
        Write-Host "  Using oha ($($OhaCmd.Source))" -ForegroundColor Green
        $OhaOut = & $OhaCmd.Source -z "${LoadDurationSecs}s" -c 32 --json "$BaseUrl/geoserver/tiles/e2e:provinces/4/13/6.png"
        $OhaOut | Set-Content -Path $TileJson -Encoding UTF8
        $Report.tile_load = $OhaOut | ConvertFrom-Json
    } else {
        Write-Host '  k6/oha not found; using built-in offline Python load runner' -ForegroundColor Yellow
        & $PythonCmd.Source $PyHelper tile-load `
            --base-url $BaseUrl `
            --layer 'e2e:provinces' `
            --ext png `
            --concurrency 16 `
            --duration $LoadDurationSecs `
            --out $TileJson | Out-Null
        $Report.tile_load = Get-Content $TileJson -Raw | ConvertFrom-Json
    }

    # ------------------------------------------------------------------------
    # 5. 10,000-Layer Batch Insert Latency (`PERF-05`) + Restart Cold Start (`PERF-04`)
    # ------------------------------------------------------------------------
    if (-not $Skip10kLayers) {
        Write-Host "`n[bench] 5/5 Measuring $LayerCount-Layer Batch Insert & Post-10k Restart Latency..." -ForegroundColor Cyan
        $BatchJson = Join-Path $OutputDir 'batch_10k.json'
        & $PythonCmd.Source $PyHelper batch-layers `
            --base-url $BaseUrl `
            --sample-file (Join-Path $SampleData 'cities.geojson') `
            --count $LayerCount `
            --batch-size $BatchSize `
            --password $AdminPass `
            --out $BatchJson | Out-Null
        $Report.batch_10k = Get-Content $BatchJson -Raw | ConvertFrom-Json

        $ActiveSrv.Process.Refresh()
        $RssAfter10k = [Math]::Round($ActiveSrv.Process.WorkingSet64 / 1MB, 2)
        Stop-BenchServer $ActiveSrv
        $ActiveSrv = $null

        $RestartPort = Get-FreeTcpPort
        $RestartSrv = Start-BenchServer -BinPath $Binary -DataDir $MainDir -Port $RestartPort -MasterKey $MasterKey -AdminPass $AdminPass -AllowedPath $SampleData
        $Report.restart_10k = @{
            layers_loaded     = $LayerCount
            restart_cold_ms   = $RestartSrv.ColdStartMs
            rss_after_10k_mb  = $RssAfter10k
            rss_on_restart_mb = $RestartSrv.RssMb
        }
        Stop-BenchServer $RestartSrv
    }

    # ------------------------------------------------------------------------
    # Emit JSON + Markdown Summary Report
    # ------------------------------------------------------------------------
    $ReportJson = Join-Path $OutputDir 'benchmark_report.json'
    $Report | ConvertTo-Json -Depth 8 | Set-Content -Path $ReportJson -Encoding UTF8

    $MdLines = @(
        '# GeoServer-RS Benchmark Report',
        '',
        "- Timestamp (UTC): ``$($Report.timestamp_utc)``",
        "- Binary: ``$($Report.binary)`` ($($Report.binary_mb) MB)",
        '',
        '| Metric | Measured | Target |',
        '| :--- | ---: | ---: |',
        "| Cold-Start Median (empty) | $($Report.cold_start.median_ms) ms | < 150 ms |",
        "| Idle RSS Memory | $($Report.cold_start.idle_rss_mb) MB | < 40 MB |",
        "| Singleflight Coalescing Ratio | $($Report.singleflight.coalescing_ratio)x ($($Report.singleflight.concurrent_requests) VUs -> $($Report.singleflight.effective_backend_renders) render) | >= 25x |"
    )
    if ($Report.tile_load -and $Report.tile_load.tile_qps) {
        $P99Val = if ($Report.tile_load.png_p99_ms) { $Report.tile_load.png_p99_ms } else { $Report.tile_load.p99_ms }
        $MdLines += "| Warm Tile Throughput / P99 | $($Report.tile_load.tile_qps) req/s / $P99Val ms | P99 < 100 ms |"
    }
    if ($Report.batch_10k) {
        $MdLines += "| $LayerCount-Layer Batch Insert | $($Report.batch_10k.total_elapsed_secs) s ($($Report.batch_10k.layers_per_sec) layers/s) | O(log n) imbl |"
        $MdLines += "| Restart Cold-Start ($LayerCount layers) | $($Report.restart_10k.restart_cold_ms) ms ($($Report.restart_10k.rss_on_restart_mb) MB RSS) | Fast SQLite WAL |"
    }
    $ReportMd = Join-Path $OutputDir 'benchmark_report.md'
    $MdLines -join "`n" | Set-Content -Path $ReportMd -Encoding UTF8

    Write-Host "`n[bench] === Reports Written ===" -ForegroundColor Green
    Write-Host "  JSON    : $ReportJson"
    Write-Host "  Markdown: $ReportMd"
} finally {
    Stop-BenchServer $ActiveSrv
    Remove-Item -Recurse -Force -Path $TempRoot -ErrorAction SilentlyContinue
}
