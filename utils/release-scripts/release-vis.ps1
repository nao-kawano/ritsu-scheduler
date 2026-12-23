# utils/release-scripts/release-vis.ps1
param (
    [string]$Version = ""
)

# Stop execution on any error
$ErrorActionPreference = "Stop"

# Locate the repository root directory
$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$RootDir = Resolve-Path (Join-Path $ScriptDir "..\..")
Set-Location $RootDir

# Prompt user for version if not provided as an argument
if ([string]::IsNullOrEmpty($Version)) {
    Write-Host "--------------------------------------------------" -ForegroundColor Cyan
    Write-Host " Ritsu Visualizer Release Builder (win-x64) " -ForegroundColor Cyan
    Write-Host "--------------------------------------------------" -ForegroundColor Cyan
    $InputVer = Read-Host "Enter ritsu-vis version [Default: 0.1.0]"
    if ([string]::IsNullOrEmpty($InputVer)) {
        $Version = "0.1.0"
    } else {
        $Version = $InputVer
    }
}

# Define output and package directory paths
$PkgName = "ritsu-vis-${Version}-win-x64"
$ReleaseDir = Join-Path $RootDir "utils\release-pkg"
$OutputDir = Join-Path $ReleaseDir $PkgName

# Step 1: Clean up the output directory
Write-Host "`n[1/3] Cleaning up output directory..." -ForegroundColor Yellow
if (Test-Path $OutputDir) {
    Remove-Item -Recurse -Force $OutputDir
}
New-Item -ItemType Directory -Force -Path $OutputDir | Out-Null

# Step 2: Build the Tauri visualizer app
Write-Host "[2/3] Building Tauri application..." -ForegroundColor Yellow
Push-Location "ritsu-vis-rs"
npm run tauri build
if ($LASTEXITCODE -ne 0) { 
    Pop-Location
    throw "Failed to build Tauri application." 
}
Pop-Location

# Step 3: Collect build artifacts into the output directory
Write-Host "[3/3] Collecting build artifacts..." -ForegroundColor Yellow
Copy-Item (Join-Path $RootDir "target\release\ritsu-vis.exe") (Join-Path $OutputDir "ritsu-vis.exe")
Copy-Item (Join-Path $RootDir "LICENSE") (Join-Path $OutputDir "LICENSE.txt")
Copy-Item (Join-Path $RootDir "ritsu-vis-rs\readme-release.txt") (Join-Path $OutputDir "README.txt")
$SamplesSrcDir = Join-Path $RootDir "ritsu-vis-rs\src-tauri\fixtures\logs"
$SamplesDstDir = Join-Path $OutputDir "samples"
New-Item -ItemType Directory -Force -Path $SamplesDstDir | Out-Null
Copy-Item (Join-Path $SamplesSrcDir "server_normal.log") (Join-Path $SamplesDstDir "server_normal.log")
Copy-Item (Join-Path $SamplesSrcDir "server_failsafe_consecutive_faults.log") (Join-Path $SamplesDstDir "server_failsafe_consecutive_faults.log")



Write-Host "`n✨ ritsu-vis packaging completed successfully. ✨" -ForegroundColor Green
Write-Host "Output path: $OutputDir" -ForegroundColor Green
