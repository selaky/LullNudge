$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot -Parent)
$env:RUSTUP_HOME = Join-Path $PWD '.tools\rustup'
$env:CARGO_HOME = Join-Path $PWD '.tools\cargo'
$env:PATH = (Join-Path $env:RUSTUP_HOME 'toolchains\stable-x86_64-pc-windows-gnu\lib\rustlib\x86_64-pc-windows-gnu\bin') + ';' + $env:PATH
& '.\.tools\cargo\bin\cargo.exe' build --release --locked
if ($LASTEXITCODE -ne 0) { throw 'Rust build failed.' }
New-Item -ItemType Directory -Force 'release' | Out-Null
Copy-Item -LiteralPath 'target\release\lull-nudge.exe' -Destination 'release\LullNudge.exe' -Force
