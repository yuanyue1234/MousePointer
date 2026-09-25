param(
    [ValidateSet("OneFile", "OneDir", "Both")]
    [string]$PackageMode = "Both",
    [ValidatePattern('^(v[0-9]+\.[0-9]+\.[0-9]+)?$')]
    [string]$ReleaseSubdirectory = ""
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

function Join-Chars {
    param([int[]]$Codes)
    return -join ($Codes | ForEach-Object { [char]$_ })
}

$root = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$venvPython = Join-Path $root ".venv\Scripts\python.exe"
$python = if (Test-Path -LiteralPath $venvPython) { $venvPython } else { "python" }
$exeName = Join-Chars @(0x9F20, 0x6807, 0x6307, 0x9488, 0x914D, 0x7F6E, 0x751F, 0x6210, 0x5668, 0x005F, 0x7EFF, 0x8272, 0x7A0B, 0x5E8F)
$exeFile = "$exeName.exe"
$installerFile = (Join-Chars @(0x9F20, 0x6807, 0x6307, 0x9488, 0x914D, 0x7F6E, 0x751F, 0x6210, 0x5668, 0x005F, 0x5B89, 0x88C5, 0x7A0B, 0x5E8F)) + ".exe"
$installerBase = [System.IO.Path]::GetFileNameWithoutExtension($installerFile)
$fastFolderName = $exeName + (Join-Chars @(0x005F, 0x5FEB, 0x901F, 0x542F, 0x52A8, 0x7248))
$fastZipFile = "$fastFolderName.zip"
$distDir = Join-Path $root "dist"
$releaseDir = Join-Path $root "release-assets"
if ($ReleaseSubdirectory) {
    $releaseDir = Join-Path $releaseDir $ReleaseSubdirectory
}
$sumFile = Join-Path $releaseDir "SHA256SUMS.txt"
$localSumFile = Join-Path $releaseDir "SHA256SUMS.local.txt"
$payloadRoot = Join-Path $root "build\package_payload"
$payloadAssets = Join-Path $payloadRoot "assets"
$runtimeBundles = Join-Path $root "runtime-bundles"
$iconFinalName = "icon" + (Join-Chars @(0x7EC8)) + ".png"

& $python --version | Out-Host
if ($LASTEXITCODE -ne 0) {
    throw "Unable to run Python: $python"
}
$appVersion = (& $python -c "import main; print(main.APP_VERSION)").Trim()
if (-not $appVersion) {
    throw "Unable to read application version."
}

function Remove-InWorkspace {
    param([string]$Path)
    $fullRoot = [System.IO.Path]::GetFullPath($root).TrimEnd([System.IO.Path]::DirectorySeparatorChar)
    $fullPath = [System.IO.Path]::GetFullPath($Path)
    if (-not $fullPath.StartsWith($fullRoot + [System.IO.Path]::DirectorySeparatorChar, [System.StringComparison]::OrdinalIgnoreCase)) {
        throw "Refusing to remove outside workspace: $fullPath"
    }
    if (Test-Path -LiteralPath $fullPath) {
        Remove-Item -LiteralPath $fullPath -Recurse -Force
    }
}

function New-PackagePayload {
    Remove-InWorkspace $payloadRoot
    New-Item -ItemType Directory -Force -Path $payloadAssets | Out-Null

    $assets = Join-Path $root "assets"
    if (Test-Path -LiteralPath $assets) {
        Copy-Item -Path (Join-Path $assets "*") -Destination $payloadAssets -Recurse -Force -ErrorAction SilentlyContinue
    }

    $roleIconsDir = Join-Path $root "assets\role_icons"
    if (-not (Test-Path -LiteralPath $roleIconsDir)) {
        throw "No role icons directory found for package payload."
    }
    $roleIconFiles = Get-ChildItem -LiteralPath $roleIconsDir -Filter "*.png" -File
    if (-not $roleIconFiles -or $roleIconFiles.Count -eq 0) {
        throw "No role icon PNG files found for package payload."
    }

    $packageCore = Join-Path $payloadAssets "package_core\cursor_core"
    New-Item -ItemType Directory -Force -Path $packageCore | Out-Null
    $coreFiles = @(
        "__init__.py",
        "cursors.py",
        "exporter.py",
        "package_installer.py",
        "schemes.py",
        "storage.py",
        "windows.py"
    )
    foreach ($file in $coreFiles) {
        $source = Join-Path $root "cursor_core\$file"
        if (-not (Test-Path -LiteralPath $source)) {
            throw "Missing theme installer core source: $source"
        }
        Copy-Item -LiteralPath $source -Destination (Join-Path $packageCore $file) -Force
    }
}

function Clear-ManagedReleaseOutputs {
    Remove-InWorkspace (Join-Path $distDir $exeFile)
    Remove-InWorkspace (Join-Path $distDir $exeName)
    Remove-InWorkspace (Join-Path $releaseDir $exeFile)
    Remove-InWorkspace (Join-Path $releaseDir $installerFile)
    Remove-InWorkspace (Join-Path $releaseDir $fastFolderName)
    Remove-InWorkspace (Join-Path $releaseDir $fastZipFile)
    Remove-InWorkspace $sumFile
    Remove-InWorkspace $localSumFile
    Remove-InWorkspace (Join-Path $distDir "_build")
    Remove-InWorkspace (Join-Path $distDir "错误记录.txt")
    Remove-InWorkspace (Join-Path $releaseDir "_build")
    Remove-InWorkspace (Join-Path $releaseDir "错误记录.txt")
}

function Invoke-PyInstaller {
    param(
        [ValidateSet("OneFile", "OneDir")]
        [string]$Mode
    )
    $suffix = if ($Mode -eq "OneFile") { "onefile" } else { "onedir" }
    $work = Join-Path $root "build\pyinstaller_$suffix"
    $spec = Join-Path $root "build\spec_$suffix"
    $args = @(
        "-m", "PyInstaller",
        "--noconsole",
        "--windowed",
        "--clean",
        "--name", $exeName,
        "--icon", (Join-Path $root "assets\app.ico"),
        "--distpath", $distDir,
        "--workpath", $work,
        "--specpath", $spec,
        "--add-data", "$payloadAssets;assets",
        "--add-data", "$(Join-Path $root 'icon.png');.",
        "--add-data", "$(Join-Path $root $iconFinalName);.",
        "--add-data", "$runtimeBundles;runtime-bundles",
        "--runtime-hook", (Join-Path $root "scripts\pyi_rth_windows_icu.py"),
        "--exclude-module", "tkinter",
        "--exclude-module", "_tkinter",
        "--exclude-module", "tkinterdnd2"
    )
    $args += if ($Mode -eq "OneFile") { "--onefile" } else { "--onedir" }
    $args += (Join-Path $root "main.py")
    & $python @args
    if ($LASTEXITCODE -ne 0) {
        throw "PyInstaller build failed."
    }
}

# Do not terminate an installed manager (or lose an unsaved editor) just because
# its process name matches the build. Locked outputs should fail visibly.
New-Item -ItemType Directory -Force -Path $distDir, $releaseDir | Out-Null
Clear-ManagedReleaseOutputs
New-PackagePayload

& (Join-Path $PSScriptRoot "prepare_runtime_bundles.ps1") -Python $python | Out-Host
if ($LASTEXITCODE -ne 0) {
    throw "Runtime bundle preparation failed."
}
foreach ($bundle in @("python-pyinstaller-win-x64.zip", "7zip-win-x64.zip")) {
    $path = Join-Path $runtimeBundles $bundle
    if (-not (Test-Path -LiteralPath $path)) {
        throw "Missing required runtime bundle: $path"
    }
}

$results = @()

if ($PackageMode -in @("OneFile", "Both")) {
    Invoke-PyInstaller -Mode "OneFile"
    $distExe = Join-Path $distDir $exeFile
    $releaseExe = Join-Path $releaseDir $exeFile
    Copy-Item -LiteralPath $distExe -Destination $releaseExe -Force
    $hash = Get-FileHash -Algorithm SHA256 -LiteralPath $releaseExe
    $results += [PSCustomObject]@{
        Kind = "onefile"
        Path = $releaseExe
        ReleaseName = $exeFile
        PublicName = "MousePointer_Portable.exe"
        SizeMB = [math]::Round((Get-Item -LiteralPath $releaseExe).Length / 1MB, 2)
        SHA256 = $hash.Hash
    }
}

if ($PackageMode -in @("OneDir", "Both")) {
    Invoke-PyInstaller -Mode "OneDir"
    $distFastDir = Join-Path $distDir $exeName
    foreach ($conflictingIcu in @("icuuc.dll", "icudt78.dll")) {
        Remove-Item -LiteralPath (Join-Path $distFastDir "_internal\$conflictingIcu") -Force -ErrorAction SilentlyContinue
    }
    $releaseFastDir = Join-Path $releaseDir $fastFolderName
    Copy-Item -LiteralPath $distFastDir -Destination $releaseFastDir -Recurse -Force
    $releaseFastExe = Join-Path $releaseFastDir $exeFile
    if (-not (Test-Path -LiteralPath $releaseFastExe)) {
        throw "Missing onedir executable: $releaseFastExe"
    }
    $releaseFastZip = Join-Path $releaseDir $fastZipFile
    Compress-Archive -Path (Join-Path $releaseFastDir "*") -DestinationPath $releaseFastZip -CompressionLevel Optimal -Force
    $hash = Get-FileHash -Algorithm SHA256 -LiteralPath $releaseFastZip
    $results += [PSCustomObject]@{
        Kind = "onedir-zip"
        Path = $releaseFastZip
        ReleaseName = $fastZipFile
        PublicName = $null
        SizeMB = [math]::Round((Get-Item -LiteralPath $releaseFastZip).Length / 1MB, 2)
        SHA256 = $hash.Hash
    }

    $prepareOutput = @(& (Join-Path $PSScriptRoot "prepare_inno_setup.ps1"))
    $iscc = [string]$prepareOutput[-1]
    if (-not (Test-Path -LiteralPath $iscc)) {
        throw "Inno Setup compiler was not found: $iscc"
    }
    $installerScript = Join-Path $PSScriptRoot "installer.iss"
    & $iscc "/Qp" "/DAppVersion=$appVersion" "/DSourceDir=$releaseFastDir" "/DOutputDir=$releaseDir" "/DOutputBase=$installerBase" $installerScript
    if ($LASTEXITCODE -ne 0) {
        throw "Inno Setup build failed."
    }
    $releaseInstaller = Join-Path $releaseDir $installerFile
    if (-not (Test-Path -LiteralPath $releaseInstaller)) {
        throw "Missing installer executable: $releaseInstaller"
    }
    $installerHash = Get-FileHash -Algorithm SHA256 -LiteralPath $releaseInstaller
    $results += [PSCustomObject]@{
        Kind = "installer"
        Path = $releaseInstaller
        ReleaseName = $installerFile
        PublicName = "MousePointer_Installer.exe"
        SizeMB = [math]::Round((Get-Item -LiteralPath $releaseInstaller).Length / 1MB, 2)
        SHA256 = $installerHash.Hash
    }
}

$sumLines = $results | Where-Object { $_.PublicName } | ForEach-Object {
    $name = $_.PublicName
    "{0}  {1}" -f $_.SHA256, $name
}
[System.IO.File]::WriteAllLines($sumFile, [string[]]$sumLines, [System.Text.UTF8Encoding]::new($false))
$localSumLines = $results | ForEach-Object {
    "{0}  {1}" -f $_.SHA256, $_.ReleaseName
}
[System.IO.File]::WriteAllLines($localSumFile, [string[]]$localSumLines, [System.Text.UTF8Encoding]::new($false))

$results | Format-Table -AutoSize
