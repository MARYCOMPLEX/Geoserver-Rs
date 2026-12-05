<#
.SYNOPSIS
    Clean-Room PowerShell Wrapper for GeoServer-RS Automated E2E Verification.
.DESCRIPTION
    Clears proxy environment variables (`HTTP_PROXY`, `HTTPS_PROXY`, `ALL_PROXY`),
    optionally builds `gs-server`, and runs `tests/e2e/verify_e2e.py` against a
    real `gs-server` binary with an isolated temporary data directory.

    License: Apache-2.0 OR MIT (Clean-Room Decision D-11).
.EXAMPLE
    .\tests\e2e\verify_e2e.ps1
.EXAMPLE
    .\tests\e2e\verify_e2e.ps1 -Build -Release -JsonReport tests\e2e\e2e-report.json
#>

[CmdletBinding()]
param(
    [string]$Binary = '',
    [string]$BaseUrl = '',
    [string]$Suites = 'all',
    [string]$JsonReport = '',
    [switch]$Build,
    [switch]$Release,
    [switch]$KeepTemp,
    [switch]$FailFast
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

# Mandatory proxy hygiene before cargo / localhost HTTP traffic
Remove-Item Env:HTTP_PROXY, Env:HTTPS_PROXY, Env:ALL_PROXY -ErrorAction SilentlyContinue

$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$RepoRoot  = (Resolve-Path (Join-Path $ScriptDir '..\..')).Path
$PyScript  = Join-Path $ScriptDir 'verify_e2e.py'

if ($Build) {
    Write-Host '[e2e] Building gs-server via cargo...' -ForegroundColor Cyan
    Push-Location $RepoRoot
    try {
        $CargoArgs = @('build', '-p', 'gs-server')
        if ($Release) { $CargoArgs += '--release' }
        & cargo @CargoArgs
        if ($LASTEXITCODE -ne 0) {
            throw "cargo build -p gs-server failed with exit code $LASTEXITCODE"
        }
    } finally {
        Pop-Location
    }
}

if (-not $Binary -and -not $BaseUrl) {
    $ProfileDir = if ($Release) { 'release' } else { 'debug' }
    $Candidates = @(
        (Join-Path $RepoRoot "target\$ProfileDir\gs-server.exe"),
        (Join-Path $RepoRoot 'target\release\gs-server.exe'),
        (Join-Path $RepoRoot 'target\debug\gs-server.exe')
    )
    foreach ($Cand in $Candidates) {
        if (Test-Path $Cand) {
            $Binary = $Cand
            break
        }
    }
}

$PythonExe = Get-Command python -ErrorAction SilentlyContinue
if (-not $PythonExe) {
    $PythonExe = Get-Command python3 -ErrorAction SilentlyContinue
}
if (-not $PythonExe) {
    throw 'Python 3.10+ not found on PATH.'
}

$PyArgs = @($PyScript, '--suites', $Suites)
if ($Binary)     { $PyArgs += @('--binary', $Binary) }
if ($BaseUrl)    { $PyArgs += @('--base-url', $BaseUrl) }
if ($JsonReport) { $PyArgs += @('--json-report', $JsonReport) }
if ($KeepTemp)   { $PyArgs += '--keep-temp' }
if ($FailFast)   { $PyArgs += '--fail-fast' }

Write-Host "[e2e] Launching: $($PythonExe.Source) $($PyArgs -join ' ')" -ForegroundColor Cyan
& $PythonExe.Source @PyArgs
exit $LASTEXITCODE
