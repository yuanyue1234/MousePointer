param(
    [ValidateSet("OneFile", "OneDir", "Both")]
    [string]$PackageMode = "Both",

    [switch]$SkipTests,
    [switch]$DryRun,
    [switch]$NoPause
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

$root = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$logDir = Join-Path $root "build\package_logs"
$timestamp = Get-Date -Format "yyyyMMdd-HHmmss"
$logFile = Join-Path $logDir "package-$timestamp.log"

function Write-Step {
    param([string]$Message)
    Write-Host ""
    Write-Host "==> $Message" -ForegroundColor Cyan
}

function Write-Ok {
    param([string]$Message)
    Write-Host "OK  $Message" -ForegroundColor Green
}

function Write-WarnLine {
    param([string]$Message)
    Write-Host "WARN $Message" -ForegroundColor Yellow
}

function Invoke-Checked {
    param(
        [string]$Name,
        [string]$FilePath,
        [string[]]$Arguments
    )
    Write-Step $Name
    Write-Host ("> " + $FilePath + " " + ($Arguments -join " "))
    & $FilePath @Arguments
    if ($LASTEXITCODE -ne 0) {
        throw "$Name failed with exit code $LASTEXITCODE."
    }
}

function Show-Summary {
    param([string]$releaseDir)
    if (-not (Test-Path -LiteralPath $releaseDir)) {
        Write-WarnLine "No release-assets directory exists yet."
        return
    }
    Write-Step "Release outputs"
    Get-ChildItem -LiteralPath $releaseDir -File |
        Sort-Object Name |
        Select-Object Name, @{Name = "SizeMB"; Expression = { [math]::Round($_.Length / 1MB, 2) } } |
        Format-Table -AutoSize
}

function Pause-IfNeeded {
    if (-not $NoPause) {
        Write-Host ""
        Read-Host "Press Enter to close"
    }
}

Push-Location $root
try {
    New-Item -ItemType Directory -Force -Path $logDir | Out-Null
    Start-Transcript -LiteralPath $logFile -Force | Out-Null

    Write-Step "MousePointer one-click package"
    Write-Host "Root: $root"
    Write-Host "Mode: $PackageMode"
    Write-Host "Log:  $logFile"

    $venvPython = Join-Path $root ".venv\Scripts\python.exe"
    $python = if (Test-Path -LiteralPath $venvPython) { $venvPython } else { "python" }
    & $python --version
    if ($LASTEXITCODE -ne 0) {
        throw "Python is unavailable. Create .venv or install Python before packaging."
    }
    $version = (& $python -c "import main; print(main.APP_VERSION)").Trim()
    if ($LASTEXITCODE -ne 0 -or $version -notmatch '^[0-9]+\.[0-9]+\.[0-9]+$') {
        throw "Unable to read application version."
    }
    $releaseSubdirectory = "v$version"
    $releaseDir = Join-Path (Join-Path $root "release-assets") $releaseSubdirectory

    if (-not $SkipTests) {
        Invoke-Checked `
            -Name "Compile source files" `
            -FilePath $python `
            -Arguments @("-m", "compileall", "main.py", "fluent_ui.py", "cursor_preview_light.py", "cursor_core", "ui_pages", "tests")

        Invoke-Checked `
            -Name "Run unit tests" `
            -FilePath $python `
            -Arguments @("-m", "unittest", "discover", "-s", "tests")
    } else {
        Write-WarnLine "Tests skipped by -SkipTests."
    }

    if ($DryRun) {
        Write-Step "Dry run"
        Write-Host "Build command that would be executed:"
        Write-Host ".\scripts\build_portable.ps1 -PackageMode $PackageMode -ReleaseSubdirectory $releaseSubdirectory"
        Show-Summary $releaseDir
        Write-Ok "Dry run completed."
        exit 0
    }

    Invoke-Checked `
        -Name "Build release package" `
        -FilePath "powershell" `
        -Arguments @(
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
            (Join-Path $root "scripts\build_portable.ps1"),
            "-PackageMode",
            $PackageMode,
            "-ReleaseSubdirectory",
            $releaseSubdirectory
        )

    if ($PackageMode -eq "Both") {
        Invoke-Checked `
            -Name "Verify hashes, ZIP and bundled runtimes" `
            -FilePath $python `
            -Arguments @(
                (Join-Path $root "scripts\verify_release.py"),
                $releaseDir,
                "--version", $version,
                "--output", (Join-Path $releaseDir "verification.json")
            )
    }
    Show-Summary $releaseDir
    Write-Ok "Package finished. Files are in $releaseDir."
} catch {
    Write-Host ""
    Write-Host "PACKAGE FAILED" -ForegroundColor Red
    Write-Host $_.Exception.Message -ForegroundColor Red
    Write-Host "Log: $logFile" -ForegroundColor Yellow
    exit 1
} finally {
    try {
        Stop-Transcript | Out-Null
    } catch {
    }
    Pop-Location
    Pause-IfNeeded
}
