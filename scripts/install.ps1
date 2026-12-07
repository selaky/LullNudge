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

$InstallDir = [IO.Path]::GetFullPath($ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($InstallDir))
$targetExe = Join-Path $InstallDir 'LullNudge.exe'

$running = @(Get-Process -Name 'LullNudge' -ErrorAction SilentlyContinue | Where-Object {
    $path = try { $_.Path } catch { $null }
    $path -and [string]::Equals([IO.Path]::GetFullPath($path), $targetExe, [StringComparison]::OrdinalIgnoreCase)
})
if ($running.Count -gt 0) {
    Write-Host "Stopping running LullNudge ($($running.Count) process(es))..."
    foreach ($proc in $running) {
        if ($proc.HasExited) { continue }
        try {
            if ($proc.CloseMainWindow() -and $proc.WaitForExit(2000)) { continue }
        } catch {
            # Fall back to a forced stop if the window could not be closed.
        }
        try {
            if (-not $proc.HasExited) { $proc.Kill() }
        } catch {
            if (-not $proc.HasExited) { throw }
        }
        if (-not $proc.WaitForExit(5000)) {
            throw "LullNudge (PID $($proc.Id)) did not exit: $targetExe"
        }
    }
}

New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null

$stagingBase = "$targetExe.$([guid]::NewGuid())"
$newExe = "$stagingBase.new"
$oldExe = "$stagingBase.old"
try {
    [IO.File]::Copy($sourceExe, $newExe)
    if ([IO.File]::Exists($targetExe)) {
        [IO.File]::Replace($newExe, $targetExe, $oldExe)
    } else {
        [IO.File]::Move($newExe, $targetExe)
    }
} catch {
    $installError = $_
    if ([IO.File]::Exists($oldExe) -and -not [IO.File]::Exists($targetExe)) {
        try {
            [IO.File]::Move($oldExe, $targetExe)
        } catch {
            throw "Failed to install '$targetExe': $installError. Failed to restore '$oldExe': $_"
        }
    }
    throw $installError
} finally {
    Remove-Item -LiteralPath $newExe -Force -ErrorAction SilentlyContinue
}
if ([IO.File]::Exists($oldExe)) {
    try {
        Remove-Item -LiteralPath $oldExe -Force
    } catch {
        Write-Warning "Installed '$targetExe', but could not remove backup '$oldExe': $_"
    }
}
# Clean up any leftover in-app updater sidecars only after installation succeeds.
Remove-Item -LiteralPath @("$targetExe.old", "$targetExe.new") -Force -ErrorAction SilentlyContinue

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
