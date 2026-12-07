param(
    [Parameter(Mandatory = $true)]
    [string]$Tag,
    [string]$ChangelogPath,
    [string]$OutFile,
    [string]$RepoUrl
)

$ErrorActionPreference = 'Stop'
$repoRoot = Split-Path $PSScriptRoot -Parent
if (-not $ChangelogPath) {
    $ChangelogPath = Join-Path $repoRoot 'CHANGELOG.md'
}

$cleanVersion = $Tag.Trim().TrimStart('v', 'V')
$normalizedTag = "v$cleanVersion"

function Resolve-RepoUrl {
    param([string]$ExplicitUrl)
    if ($ExplicitUrl) {
        return $ExplicitUrl.TrimEnd('/')
    }
    if ($env:GITHUB_SERVER_URL -and $env:GITHUB_REPOSITORY) {
        return "$($env:GITHUB_SERVER_URL.TrimEnd('/'))/$($env:GITHUB_REPOSITORY)"
    }
    $remote = (git -C $repoRoot remote get-url origin 2>$null)
    if ($LASTEXITCODE -eq 0 -and $remote) {
        $url = $remote.Trim()
        if ($url -match '^git@github\.com:(.+?)(?:\.git)?$') {
            return "https://github.com/$($Matches[1])"
        }
        return ($url -replace '\.git$', '').TrimEnd('/')
    }
    return $null
}

function Get-PreviousVersionTag {
    param([string]$CurrentTag)
    $tags = @(git -C $repoRoot tag -l 'v*' --sort=v:refname 2>$null | Where-Object { $_ -and $_ -match '^v\d+\.\d+\.\d+$' })
    $idx = [Array]::IndexOf($tags, $CurrentTag)
    if ($idx -gt 0) {
        return $tags[$idx - 1]
    }
    if ($idx -lt 0 -and $tags.Count -gt 0) {
        return $tags[$tags.Count - 1]
    }
    return $null
}

function Extract-ChangelogSection {
    param(
        [string]$Path,
        [string]$Version
    )
    if (-not (Test-Path -LiteralPath $Path)) {
        return $null
    }
    $lines = [System.IO.File]::ReadAllLines($Path, [System.Text.Encoding]::UTF8)
    $escaped = [regex]::Escape($Version)
    $headerPattern = "^##\s+(?:v|V)?$escaped(?:\s|\(|$)"
    $capturing = $false
    $captured = New-Object System.Collections.Generic.List[string]

    foreach ($line in $lines) {
        if (-not $capturing) {
            if ($line -match $headerPattern) {
                $capturing = $true
            }
            continue
        }
        if ($line -match '^##\s+') {
            break
        }
        $captured.Add($line)
    }

    if (-not $capturing) {
        return $null
    }

    $text = ($captured -join "`n").Trim()
    if ([string]::IsNullOrWhiteSpace($text)) {
        return $null
    }
    return $text
}

$prevTag = Get-PreviousVersionTag -CurrentTag $normalizedTag
$body = Extract-ChangelogSection -Path $ChangelogPath -Version $cleanVersion

if (-not $body) {
    $targetRef = $normalizedTag
    git -C $repoRoot rev-parse -q --verify "refs/tags/$normalizedTag" *> $null
    if ($LASTEXITCODE -ne 0) {
        $targetRef = 'HEAD'
    }
    $range = if ($prevTag) { "$prevTag..$targetRef" } else { $targetRef }
    $commits = @(git -C $repoRoot log --no-merges --format='- %s' $range 2>$null | Where-Object { $_ -and $_ -notmatch '^- Release v\d+\.\d+\.\d+$' })
    if ($commits.Count -gt 0) {
        $body = "### 变更记录`n`n" + ($commits -join "`n")
    } else {
        $body = "LullNudge $normalizedTag"
    }
}

$resolvedRepoUrl = Resolve-RepoUrl -ExplicitUrl $RepoUrl
if ($resolvedRepoUrl) {
    $compareLine = if ($prevTag) {
        "**Full Changelog**: $resolvedRepoUrl/compare/$prevTag...$normalizedTag"
    } else {
        "**Full Changelog**: $resolvedRepoUrl/commits/$normalizedTag"
    }
    $body = "$body`n`n$compareLine"
}

if ($OutFile) {
    $parent = Split-Path -Parent $OutFile
    if ($parent) {
        New-Item -ItemType Directory -Force $parent | Out-Null
    }
    [System.IO.File]::WriteAllText($OutFile, "$body`n", (New-Object System.Text.UTF8Encoding($false)))
} else {
    Write-Output $body
}
