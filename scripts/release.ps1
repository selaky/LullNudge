param(
    [Parameter(Mandatory = $true)]
    [string]$Version,
    [switch]$NoPush
)

$ErrorActionPreference = 'Stop'
$repoRoot = Split-Path $PSScriptRoot -Parent
Set-Location $repoRoot

$cleanVersion = $Version.Trim().TrimStart('v', 'V')
$semVerPattern = '^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$'
if ($cleanVersion -notmatch $semVerPattern) {
    throw "Invalid version '$Version'. Expected semantic version such as 1.0.1 or v1.0.1."
}
$tag = "v$cleanVersion"

$branch = (git rev-parse --abbrev-ref HEAD).Trim()
if ($branch -ne 'main') {
    throw "Please release from the 'main' branch (current branch: '$branch')."
}

$status = git status --porcelain
if ($status) {
    throw "Working tree has uncommitted changes. Commit or stash them before releasing."
}

$existingLocal = git tag -l $tag
if ($existingLocal) {
    throw "Git tag '$tag' already exists locally."
}

$changelogPath = Join-Path $repoRoot 'CHANGELOG.md'
$escapedVersion = [regex]::Escape($cleanVersion)
$hasChangelogEntry = (Test-Path -LiteralPath $changelogPath) -and (
    [System.IO.File]::ReadAllText($changelogPath, [System.Text.Encoding]::UTF8) -match "(?m)^##\s+(?:v|V)?$escapedVersion(?:\s|\(|$)"
)
if (-not $hasChangelogEntry) {
    Write-Warning "No '## $tag' entry found in CHANGELOG.md; GitHub Release will fall back to commit history."
}

$cargoPath = Join-Path $repoRoot 'Cargo.toml'
$cargoContent = [System.IO.File]::ReadAllText($cargoPath)
$versionField = [regex]'(?m)^(version\s*=\s*")([^"]+)(")'
$currentVersion = $versionField.Match($cargoContent).Groups[2].Value
if ($currentVersion -notmatch $semVerPattern) {
    throw "Could not read an X.Y.Z version from Cargo.toml (found '$currentVersion')."
}

$newParts = [uint64[]]($cleanVersion.Split('.'))
$currentParts = [uint64[]]($currentVersion.Split('.'))
for ($i = 0; $i -lt $newParts.Length; $i++) {
    $comparison = $newParts[$i].CompareTo($currentParts[$i])
    if ($comparison -ne 0) { break }
}
if ($comparison -le 0) {
    throw "Release version '$cleanVersion' must be greater than current version '$currentVersion'."
}

$updatedCargo = $versionField.Replace($cargoContent, "`${1}$cleanVersion`${3}", 1)
[System.IO.File]::WriteAllText($cargoPath, $updatedCargo, (New-Object System.Text.UTF8Encoding($false)))

$env:RUSTUP_HOME = Join-Path $repoRoot '.tools\rustup'
$env:CARGO_HOME = Join-Path $repoRoot '.tools\cargo'
$env:PATH = (Join-Path $env:RUSTUP_HOME 'toolchains\stable-x86_64-pc-windows-gnu\lib\rustlib\x86_64-pc-windows-gnu\bin') + ';' + $env:PATH

& '.\.tools\cargo\bin\cargo.exe' check --offline
if ($LASTEXITCODE -ne 0) { throw 'cargo check failed while updating Cargo.lock.' }

& '.\.tools\cargo\bin\cargo.exe' test --locked
if ($LASTEXITCODE -ne 0) { throw 'Unit tests failed; release aborted.' }

git add Cargo.toml Cargo.lock
git commit -m "Release $tag"
if ($LASTEXITCODE -ne 0) { throw 'git commit failed.' }

git tag -a $tag -m "LullNudge $tag"
if ($LASTEXITCODE -ne 0) { throw 'git tag failed.' }

if ($NoPush) {
    Write-Host "Prepared release commit and tag $tag locally (skipped push due to -NoPush)."
} else {
    git push --atomic origin main $tag
    if ($LASTEXITCODE -ne 0) { throw 'git push failed.' }
    Write-Host "Pushed main and $tag. GitHub Actions will build and publish the release shortly."
}
