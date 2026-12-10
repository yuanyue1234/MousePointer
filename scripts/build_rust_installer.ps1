param(
    [Parameter(Mandatory)][string]$PortableExe,
    [Parameter(Mandatory)][string]$Iscc,
    [Parameter(Mandatory)][ValidatePattern('^\d+\.\d+\.\d+(\.\d+)?$')][string]$Version,
    [Parameter(Mandatory)][string]$OutputDirectory
)

$ErrorActionPreference = 'Stop'
$compiler = (Resolve-Path -LiteralPath $Iscc).Path
$source = (Resolve-Path -LiteralPath $PortableExe).Path
$definition = Join-Path $PSScriptRoot 'installer.iss'
$output = [IO.Path]::GetFullPath($OutputDirectory)
New-Item -ItemType Directory -Path $output -Force | Out-Null
$stage = New-Item -ItemType Directory -Path (Join-Path $env:TEMP ("MousePointer-Inno-" + [guid]::NewGuid()))
$stagedExe = Join-Path $stage.FullName 'mousepointer.exe'
try {
    Copy-Item -LiteralPath $source -Destination $stagedExe
    & $compiler "/DAppVersion=$Version" "/DSourceDir=$($stage.FullName)" "/DSourceExeName=mousepointer.exe" "/DOutputDir=$output" "/DOutputBase=MousePointer_Rust_Installer" $definition
    if ($LASTEXITCODE -ne 0) { throw "Inno Setup exited with code $LASTEXITCODE." }
    $installer = Join-Path $output 'MousePointer_Rust_Installer.exe'
    $checksum = (Get-FileHash -LiteralPath $installer -Algorithm SHA256).Hash.ToLowerInvariant()
    "$checksum *$([IO.Path]::GetFileName($installer))" |
        Set-Content -LiteralPath "$installer.sha256" -Encoding ascii
    Get-Item -LiteralPath $installer, "$installer.sha256"
} finally {
    if (Test-Path -LiteralPath $stagedExe) { [IO.File]::Delete($stagedExe) }
    [IO.Directory]::Delete($stage.FullName)
}
