param(
    [switch]$SkipCargoBuild,
    [string]$TargetDir = ""
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
Set-Location $RepoRoot

function Test-FileLocked {
    param([string]$Path)
    if (-not (Test-Path $Path)) {
        return $false
    }
    try {
        $stream = [System.IO.File]::Open($Path, [System.IO.FileMode]::Open, [System.IO.FileAccess]::ReadWrite, [System.IO.FileShare]::None)
        $stream.Close()
        return $false
    } catch {
        return $true
    }
}

# Extract package version from Cargo.toml
$CargoToml = Get-Content (Join-Path $RepoRoot "Cargo.toml") -Raw
if ($CargoToml -notmatch '(?m)^version\s*=\s*"([^"]+)"') {
    throw "Could not determine version from Cargo.toml"
}
$Version = $Matches[1]
Write-Host "Building Dockline SQL $Version installer..." -ForegroundColor Cyan

$EffectiveTargetDir = if ($TargetDir) {
    if ([System.IO.Path]::IsPathRooted($TargetDir)) { $TargetDir } else { Join-Path $RepoRoot $TargetDir }
} else {
    Join-Path $RepoRoot "target"
}

$DefaultExePath = Join-Path $EffectiveTargetDir "release\dockline-sql.exe"
if (-not $SkipCargoBuild -and -not $TargetDir -and (Test-FileLocked $DefaultExePath)) {
    $EffectiveTargetDir = Join-Path $RepoRoot "target\installer-staging"
    Write-Warning "Detected locked binary at $DefaultExePath (app may be running). Building cleanly in $EffectiveTargetDir..."
}

$ExePath = Join-Path $EffectiveTargetDir "release\dockline-sql.exe"

if (-not $SkipCargoBuild) {
    $CargoArgs = @("build", "--release", "--locked", "--bin", "dockline-sql")
    if ($EffectiveTargetDir -ne (Join-Path $RepoRoot "target")) {
        $CargoArgs += @("--target-dir", $EffectiveTargetDir)
    }
    & cargo @CargoArgs
    if ($LASTEXITCODE -ne 0) {
        throw "cargo build failed with exit code $LASTEXITCODE"
    }
}

if (-not (Test-Path $ExePath)) {
    throw "Release binary not found at $ExePath"
}

# Locate Inno Setup compiler (ISCC.exe)
$Candidates = @(
    (Get-Command iscc -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source -ErrorAction SilentlyContinue),
    (Join-Path $env:LOCALAPPDATA "Programs\Inno Setup 6\ISCC.exe"),
    "C:\Program Files (x86)\Inno Setup 6\ISCC.exe",
    "C:\Program Files\Inno Setup 6\ISCC.exe"
) | Where-Object { $_ -and (Test-Path $_) }

$Iscc = $Candidates | Select-Object -First 1
if (-not $Iscc) {
    Write-Error @"
Inno Setup 6 (ISCC.exe) was not found.
Install it via winget:
    winget install --id JRSoftware.InnoSetup --scope user
Then re-run:
    .\scripts\build-installer.ps1
"@
    exit 1
}

$IssPath = Join-Path $RepoRoot "installer\dockline-sql.iss"
Write-Host "Compiling installer with $Iscc..." -ForegroundColor Cyan
& $Iscc "/DMyAppVersion=$Version" "/DMyAppExeSource=$ExePath" $IssPath
if ($LASTEXITCODE -ne 0) {
    throw "ISCC failed with exit code $LASTEXITCODE"
}

$OutputInstaller = Join-Path $RepoRoot "dist\Dockline-SQL-Setup-$Version.exe"
if (Test-Path $OutputInstaller) {
    $SizeMB = [Math]::Round((Get-Item $OutputInstaller).Length / 1MB, 2)
    Write-Host "Installer created: $OutputInstaller ($SizeMB MB)" -ForegroundColor Green
}
