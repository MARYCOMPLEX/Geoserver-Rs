<#
.SYNOPSIS
    Clean-room OGC TeamEngine CITE Conformance Test Runner for GeoServer-RS (PowerShell).
.DESCRIPTION
    Orchestrates `tests/cite/docker-compose.cite.yml`, loads clean-room synthetic
    CITE datasets via `cite_dataset_loader.py` (`/api/v1`), executes one or all
    official OGC TeamEngine test suites (`wms11`, `wms13`, `wfs11`, `wfs20`,
    `wmts10`, `wcs20`, `ogcapi-features10`, `ogcapi-tiles10`), parses EARL
    RDF/XML conformance reports, and tears down containers cleanly.

    License: Apache-2.0 OR MIT (Clean-Room Decision D-11 / QA-06 / QA-07).
.EXAMPLE
    .\tests\cite\run-cite.ps1 -Suite wms13
.EXAMPLE
    .\tests\cite\run-cite.ps1 -Suite all -Build
#>

[CmdletBinding()]
param(
    [ValidateSet('all', 'wms11', 'wms13', 'wfs11', 'wfs20', 'wmts10', 'wcs20', 'ogcapi-features10', 'ogcapi-tiles10')]
    [string]$Suite = 'all',
    [switch]$Build,
    [switch]$KeepUp,
    [string]$ReportsDir = '',
    [int]$ReadyTimeoutSecs = 90
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

# Clear ambient proxy env vars to prevent localhost/Docker traffic hijacking
Remove-Item Env:HTTP_PROXY, Env:HTTPS_PROXY, Env:ALL_PROXY -ErrorAction SilentlyContinue

$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$ComposeFile = Join-Path $ScriptDir 'docker-compose.cite.yml'
if (-not $ReportsDir) {
    $ReportsDir = Join-Path $ScriptDir 'reports'
}
New-Item -ItemType Directory -Force -Path $ReportsDir | Out-Null

# Generate ephemeral 32-byte AES-256-GCM master key when not pre-supplied
if (-not $env:GS_MASTER_KEY) {
    $KeyBytes = New-Object byte[] 32
    [System.Security.Cryptography.RandomNumberGenerator]::Create().GetBytes($KeyBytes)
    $env:GS_MASTER_KEY = [Convert]::ToBase64String($KeyBytes)
}
if (-not $env:GS_CITE_ADMIN_PASSWORD) {
    $env:GS_CITE_ADMIN_PASSWORD = 'CiteTestAdmin!2026'
}
if (-not $env:GS_CITE_PORT) {
    $env:GS_CITE_PORT = '18080'
}

$SuiteCatalog = [ordered]@{
    'wms11' = @{
        Service = 'ets-wms11'
        Port    = 18101
        EtsPath = '/teamengine/rest/suites/wms11/run'
        Query   = 'capabilities-url=http://geoserver-rs:8080/geoserver/wms?SERVICE=WMS&VERSION=1.1.1&REQUEST=GetCapabilities'
    }
    'wms13' = @{
        Service = 'ets-wms13'
        Port    = 18102
        EtsPath = '/teamengine/rest/suites/wms13/run'
        Query   = 'capabilities-url=http://geoserver-rs:8080/geoserver/wms?SERVICE=WMS&VERSION=1.3.0&REQUEST=GetCapabilities'
    }
    'wfs11' = @{
        Service = 'ets-wfs11'
        Port    = 18103
        EtsPath = '/teamengine/rest/suites/wfs11/run'
        Query   = 'iut=http://geoserver-rs:8080/geoserver/wfs?SERVICE=WFS&VERSION=1.1.0&REQUEST=GetCapabilities'
    }
    'wfs20' = @{
        Service = 'ets-wfs20'
        Port    = 18104
        EtsPath = '/teamengine/rest/suites/wfs20/run'
        Query   = 'iut=http://geoserver-rs:8080/geoserver/wfs?SERVICE=WFS&VERSION=2.0.0&REQUEST=GetCapabilities'
    }
    'wmts10' = @{
        Service = 'ets-wmts10'
        Port    = 18105
        EtsPath = '/teamengine/rest/suites/wmts10/run'
        Query   = 'iut=http://geoserver-rs:8080/geoserver/gwc/service/wmts?SERVICE=WMTS&VERSION=1.0.0&REQUEST=GetCapabilities'
    }
    'wcs20' = @{
        Service = 'ets-wcs20'
        Port    = 18106
        EtsPath = '/teamengine/rest/suites/wcs20/run'
        Query   = 'iut=http://geoserver-rs:8080/geoserver/wcs?SERVICE=WCS&VERSION=2.0.1&REQUEST=GetCapabilities'
    }
    'ogcapi-features10' = @{
        Service = 'ets-ogcapi-features10'
        Port    = 18107
        EtsPath = '/teamengine/rest/suites/ogcapi-features-1.0/run'
        Query   = 'iut=http://geoserver-rs:8080/geoserver/ogc/features/v1'
    }
    'ogcapi-tiles10' = @{
        Service = 'ets-ogcapi-tiles10'
        Port    = 18108
        EtsPath = '/teamengine/rest/suites/ogcapi-tiles-1.0/run'
        Query   = 'iut=http://geoserver-rs:8080/geoserver/ogc/tiles/v1'
    }
}

$SelectedSuites = if ($Suite -eq 'all') { @($SuiteCatalog.Keys) } else { @($Suite) }

function Wait-HttpOk {
    param(
        [string]$Url,
        [int]$TimeoutSecs
    )
    $Deadline = (Get-Date).AddSeconds($TimeoutSecs)
    while ((Get-Date) -lt $Deadline) {
        try {
            $Resp = Invoke-WebRequest -Uri $Url -UseBasicParsing -TimeoutSec 5
            if ($Resp.StatusCode -ge 200 -and $Resp.StatusCode -lt 400) {
                return
            }
        } catch {
            Start-Sleep -Seconds 2
        }
    }
    throw "Timed out after ${TimeoutSecs}s waiting for $Url"
}

function Parse-EarlSummary {
    param([string]$ReportPath)
    $XmlText = Get-Content -Path $ReportPath -Raw -Encoding UTF8
    $Passed  = ([regex]::Matches($XmlText, 'earl#passed')).Count
    $Failed  = ([regex]::Matches($XmlText, 'earl#failed')).Count
    $Skipped = ([regex]::Matches($XmlText, 'earl#untested|earl#inapplicable')).Count
    return [PSCustomObject]@{
        Passed  = $Passed
        Failed  = $Failed
        Skipped = $Skipped
    }
}

$Results = New-Object System.Collections.Generic.List[object]
$ExitCode = 0

try {
    if ($Build) {
        Write-Host '[cite] Building geoserver-rs:cite Docker image...' -ForegroundColor Cyan
        & docker compose -f $ComposeFile build geoserver-rs
        if ($LASTEXITCODE -ne 0) { throw 'Docker build failed for geoserver-rs' }
    }

    Write-Host '[cite] Starting GeoServer-RS SUT container (CITE strict mode)...' -ForegroundColor Cyan
    & docker compose -f $ComposeFile up -d geoserver-rs
    if ($LASTEXITCODE -ne 0) { throw 'Failed to start geoserver-rs container' }

    $SutUrl = "http://127.0.0.1:$($env:GS_CITE_PORT)"
    Write-Host "[cite] Waiting for $SutUrl/readyz ..." -ForegroundColor Cyan
    Wait-HttpOk -Url "$SutUrl/readyz" -TimeoutSecs $ReadyTimeoutSecs

    Write-Host '[cite] Loading clean-room synthetic CITE datasets via /api/v1...' -ForegroundColor Cyan
    & docker compose -f $ComposeFile --profile loader run --rm cite-loader
    if ($LASTEXITCODE -ne 0) { throw 'CITE fixture loading failed' }

    foreach ($SuiteName in $SelectedSuites) {
        $Cfg = $SuiteCatalog[$SuiteName]
        Write-Host "`n[cite] === Running OGC TeamEngine Suite: $SuiteName ===" -ForegroundColor Yellow

        & docker compose -f $ComposeFile --profile $SuiteName up -d $Cfg.Service
        if ($LASTEXITCODE -ne 0) {
            throw "Failed starting TeamEngine container $($Cfg.Service)"
        }

        $TeBase = "http://127.0.0.1:$($Cfg.Port)"
        Wait-HttpOk -Url "$TeBase/teamengine/" -TimeoutSecs $ReadyTimeoutSecs

        $ParamPair = $Cfg.Query -split '=', 2
        $EncodedVal = [System.Uri]::EscapeDataString($ParamPair[1])
        $RunUrl = "${TeBase}$($Cfg.EtsPath)?$($ParamPair[0])=$EncodedVal"
        $ReportPath = Join-Path $ReportsDir "${SuiteName}-earl.xml"

        try {
            Invoke-WebRequest `
                -Uri $RunUrl `
                -Headers @{ Accept = 'application/rdf+xml' } `
                -OutFile $ReportPath `
                -UseBasicParsing `
                -TimeoutSec 600

            $Summary = Parse-EarlSummary -ReportPath $ReportPath
            $StatusLabel = if ($Summary.Failed -eq 0) { 'PASS' } else { 'FAIL' }
            if ($Summary.Failed -gt 0) { $ExitCode = 1 }

            $Results.Add([PSCustomObject]@{
                Suite   = $SuiteName
                Status  = $StatusLabel
                Passed  = $Summary.Passed
                Failed  = $Summary.Failed
                Skipped = $Summary.Skipped
                Report  = $ReportPath
            }) | Out-Null
            Write-Host "[cite] $SuiteName => $StatusLabel (passed=$($Summary.Passed), failed=$($Summary.Failed), skipped=$($Summary.Skipped))"
        } catch {
            $ExitCode = 1
            $Results.Add([PSCustomObject]@{
                Suite   = $SuiteName
                Status  = 'ERROR'
                Passed  = 0
                Failed  = 1
                Skipped = 0
                Report  = $_.Exception.Message
            }) | Out-Null
            Write-Warning "[cite] Suite $SuiteName errored: $($_.Exception.Message)"
        } finally {
            if (-not $KeepUp) {
                & docker compose -f $ComposeFile --profile $SuiteName stop $Cfg.Service | Out-Null
            }
        }
    }

    Write-Host "`n[cite] === OGC CITE Conformance Summary ===" -ForegroundColor Cyan
    $Results | Format-Table -AutoSize
    $SummaryJson = Join-Path $ReportsDir 'cite-summary.json'
    $Results | ConvertTo-Json -Depth 4 | Set-Content -Path $SummaryJson -Encoding UTF8
    Write-Host "[cite] Summary written to $SummaryJson"
} finally {
    if ($ExitCode -ne 0) {
        $SutLog = Join-Path $ReportsDir 'geoserver-rs.log'
        & docker logs gs-cite-sut > $SutLog 2>&1
    }
    if (-not $KeepUp) {
        Write-Host '[cite] Tearing down CITE Docker stack...' -ForegroundColor DarkGray
        & docker compose -f $ComposeFile --profile all --profile loader down -v --remove-orphans | Out-Null
    }
}

exit $ExitCode
