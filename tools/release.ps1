# Builds the program people download: dist\Fastrap.exe, with the licenses beside it.
# Paths of this PC, which hold the builder's user name, are taken out of it.
# The C runtime is built in: VCRUNTIME140.dll is not part of Windows.
param([string]$Out = (Join-Path (Split-Path $PSScriptRoot) 'dist'))
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }
$cargo = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }

$flags = foreach ($pair in @($cargo, 'cargo'), @($root, 'fastrap'), @($target, 'target')) {
    $slashed = $pair[0].Replace('\', '/')
    "--remap-path-prefix=$slashed=$($pair[1])"
    "--remap-path-prefix=$($slashed.Replace('/', '\'))=$($pair[1])"
}
$flags += '-Ctarget-feature=+crt-static'
$env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]0x1f
try { cargo build --release --locked -p fastrap --manifest-path (Join-Path $root 'Cargo.toml') } finally { $env:CARGO_ENCODED_RUSTFLAGS = $null }
if ($LASTEXITCODE) { throw 'The build failed' }

New-Item -ItemType Directory -Force $Out | Out-Null
Copy-Item (Join-Path $target 'release\fastrap.exe') (Join-Path $Out 'Fastrap.exe') -Force
Copy-Item (Join-Path $root 'LICENSE'), (Join-Path $root 'THIRD-PARTY.md') $Out -Force

$text = [Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes((Join-Path $Out 'Fastrap.exe')))
if ($text.IndexOf($env:USERPROFILE.Replace('\', '/'), [StringComparison]::OrdinalIgnoreCase) -ge 0 -or
    $text.IndexOf($env:USERPROFILE, [StringComparison]::OrdinalIgnoreCase) -ge 0) { throw 'The program still holds a path of this PC' }
Get-Item (Join-Path $Out 'Fastrap.exe') | Select-Object Name, Length
