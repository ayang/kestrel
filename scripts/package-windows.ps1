[CmdletBinding()]
param(
    [string]$Version = "",
    [string]$Binary = "target/release/kestrel.exe",
    [string]$OutDir = "dist"
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

$repoRoot = Split-Path -Parent $PSScriptRoot
$work = $null
Push-Location $repoRoot
try {
    if (-not $Version) {
        $cargo = Get-Content -Raw -LiteralPath "Cargo.toml"
        $match = [regex]::Match($cargo, '(?m)^version\s*=\s*"([^"]+)"')
        if (-not $match.Success) {
            throw "could not determine version from Cargo.toml"
        }
        $Version = $match.Groups[1].Value
    }
    if (-not (Test-Path -LiteralPath $Binary -PathType Leaf)) {
        throw "binary not found: $Binary (run cargo build --release --locked first)"
    }

    $arch = if ($env:PROCESSOR_ARCHITECTURE -in @('ARM64', 'aarch64')) { 'arm64' } else { 'x86_64' }
    $packageName = "kestrel-$Version-windows-$arch"
    New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
    $work = Join-Path ([System.IO.Path]::GetTempPath()) ("kestrel-package-" + [Guid]::NewGuid().ToString("N"))
    $stage = Join-Path $work $packageName
    New-Item -ItemType Directory -Force -Path $stage | Out-Null

    Copy-Item -LiteralPath $Binary -Destination (Join-Path $stage "kestrel.exe")
    Copy-Item -LiteralPath "LICENSE" -Destination $stage
    Copy-Item -LiteralPath "README.md" -Destination $stage

    $installScript = @'
param(
    [string]$InstallDir = "$env:LOCALAPPDATA\Programs\Kestrel"
)
$ErrorActionPreference = "Stop"
$source = Join-Path $PSScriptRoot "kestrel.exe"
$startMenu = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs"
$target = Join-Path $InstallDir "kestrel.exe"

New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
New-Item -ItemType Directory -Force -Path $startMenu | Out-Null
Copy-Item -LiteralPath $source -Destination $target -Force

$shortcutPath = Join-Path $startMenu "Kestrel.lnk"
$shell = New-Object -ComObject WScript.Shell
$shortcut = $shell.CreateShortcut($shortcutPath)
$shortcut.TargetPath = $target
$shortcut.WorkingDirectory = $InstallDir
$shortcut.Description = "Kestrel launcher"
$shortcut.Save()

Write-Host "Installed Kestrel to $InstallDir and created $shortcutPath"
'@
    Set-Content -LiteralPath (Join-Path $stage "install.ps1") -Value $installScript -Encoding UTF8

    $zip = Join-Path $OutDir "$packageName.zip"
    if (Test-Path -LiteralPath $zip) {
        Remove-Item -LiteralPath $zip -Force
    }
    Compress-Archive -Path (Join-Path $stage "*") -DestinationPath $zip -CompressionLevel Optimal
    Write-Host "Created $zip"
} finally {
    if ($work -and (Test-Path -LiteralPath $work)) {
        Remove-Item -LiteralPath $work -Recurse -Force
    }
    Pop-Location
}