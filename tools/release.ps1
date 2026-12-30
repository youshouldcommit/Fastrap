# Builds the Windows download in dist\v<version>, with the licenses beside it.
# Paths of this PC, which hold the builder's user name, are taken out of it.
# The C runtime is built in: VCRUNTIME140.dll is not part of Windows.
param([string]$Out)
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

$built = Get-Item -LiteralPath (Join-Path $target 'release\fastrap.exe')
$version = $built.VersionInfo.ProductVersion
if ($version -notmatch '^[0-9]+\.[0-9]+\.[0-9]+$') { throw 'The Windows program is missing its release version' }
if (-not $Out) { $Out = Join-Path $root "dist\v$version" }
New-Item -ItemType Directory -Force $Out | Out-Null
# Through 1.3.0, a GitHub asset named exactly Fastrap.exe is installed automatically.
$download = Join-Path $Out "Fastrap-$version.exe"
Copy-Item -LiteralPath $built.FullName -Destination $download -Force
Copy-Item (Join-Path $root 'LICENSE'), (Join-Path $root 'THIRD-PARTY.md') $Out -Force

$text = [Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes((Get-Item -LiteralPath $download).FullName))
if ($text.IndexOf($env:USERPROFILE.Replace('\', '/'), [StringComparison]::OrdinalIgnoreCase) -ge 0 -or
    $text.IndexOf($env:USERPROFILE, [StringComparison]::OrdinalIgnoreCase) -ge 0) { throw 'The program still holds a path of this PC' }
Get-Item -LiteralPath $download | Select-Object FullName, Length
