param(
    [string] $Wix = ''
)
$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot
$manifest = Get-Content -LiteralPath (Join-Path $root 'Cargo.toml') -Raw
if ($manifest -notmatch '(?m)^version\s*=\s*"(\d+\.\d+\.\d+)"\s*$') {
    throw 'Could not determine the package version from Cargo.toml.'
}
$version = $Matches[1]
if (-not $Wix) {
    $command = Get-Command wix -ErrorAction SilentlyContinue
    if ($command) { $Wix = $command.Source }
    else { throw 'WiX 5 is required. Add wix to PATH or pass its executable with -Wix.' }
}
$previousTarget = $env:CARGO_TARGET_DIR
$cargo = Get-Command cargo -ErrorAction SilentlyContinue
if ($cargo) { $cargo = $cargo.Source }
else {
    $cargo = Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe'
    if (-not (Test-Path -LiteralPath $cargo -PathType Leaf)) { throw 'The Rust toolchain is required.' }
}
Push-Location -LiteralPath $root
try {
    $env:CARGO_TARGET_DIR = Join-Path $root 'target\msi-build'
    & $cargo build --release --locked
    if ($LASTEXITCODE -ne 0) { throw 'Release build failed.' }
    $output = Join-Path $root 'target\installer'
    [void](New-Item -ItemType Directory -Path $output -Force)
    $exe = Join-Path $env:CARGO_TARGET_DIR 'release\codex-session-tray.exe'
    $msi = Join-Path $output "CodexSessionTray-$version-x64.msi"
    & $Wix build (Join-Path $root 'installer\codex-session-tray.wxs') -arch x64 `
        -d "Version=$version" -d "ExePath=$exe" -d "SourceRoot=$root" -o $msi
    if ($LASTEXITCODE -ne 0) { throw 'MSI build failed.' }
    Write-Output "Created $msi"
} finally {
    $env:CARGO_TARGET_DIR = $previousTarget
    Pop-Location
}
