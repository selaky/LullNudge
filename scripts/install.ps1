param(
    [string]$InstallDir = (Join-Path $env:LOCALAPPDATA 'Programs\LullNudge'),
    [switch]$SkipBuild,
    [switch]$NoLaunch
)

$ErrorActionPreference = 'Stop'
$repoRoot = Split-Path $PSScriptRoot -Parent
Set-Location $repoRoot

if (-not $SkipBuild) {
    & (Join-Path $PSScriptRoot 'build.ps1')
}

$sourceExe = Join-Path $repoRoot 'release\LullNudge.exe'
if (-not (Test-Path -LiteralPath $sourceExe)) {
    throw "Build output not found: $sourceExe"
}

$targetExe = Join-Path $InstallDir 'LullNudge.exe'

# Stop any running LullNudge instance so the target executable can be replaced cleanly.
$running = @(Get-Process -Name 'LullNudge' -ErrorAction SilentlyContinue)
if ($running.Count -gt 0) {
    Write-Host "Stopping running LullNudge ($($running.Count) process(es))..."
    foreach ($proc in $running) {
        try {
            $null = $proc.CloseMainWindow()
        } catch {
        }
    }
    $deadline = (Get-Date).AddSeconds(2)
    while ((Get-Date) -lt $deadline) {
        $alive = @(Get-Process -Name 'LullNudge' -ErrorAction SilentlyContinue)
        if ($alive.Count -eq 0) { break }
        Start-Sleep -Milliseconds 100
    }
    $stillAlive = @(Get-Process -Name 'LullNudge' -ErrorAction SilentlyContinue)
    if ($stillAlive.Count -gt 0) {
        $stillAlive | Stop-Process -Force -ErrorAction SilentlyContinue
        $deadline = (Get-Date).AddSeconds(5)
        while ((Get-Date) -lt $deadline) {
            $alive = @(Get-Process -Name 'LullNudge' -ErrorAction SilentlyContinue)
            if ($alive.Count -eq 0) { break }
            Start-Sleep -Milliseconds 100
        }
    }
}

New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null

# Clean up any leftover updater sidecar files from earlier in-app updates.
foreach ($suffix in @('.old', '.new')) {
    $stale = "$targetExe$suffix"
    if (Test-Path -LiteralPath $stale) {
        Remove-Item -LiteralPath $stale -Force -ErrorAction SilentlyContinue
    }
}

Copy-Item -LiteralPath $sourceExe -Destination $targetExe -Force

$version = 'unknown'
$cargo = Get-Content -Raw -LiteralPath (Join-Path $repoRoot 'Cargo.toml')
if ($cargo -match '(?m)^version\s*=\s*"([^"]+)"') {
    $version = $Matches[1]
}
$sizeKb = [Math]::Round((Get-Item -LiteralPath $targetExe).Length / 1KB, 1)
Write-Host "Installed LullNudge v$version ($sizeKb KB) -> $targetExe"

if (-not $NoLaunch) {
    Start-Process -FilePath $targetExe -WorkingDirectory $InstallDir
    Write-Host "Launched LullNudge."
}
