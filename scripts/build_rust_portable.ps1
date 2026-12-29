param(
    [string]$Cargo = "cargo",
    [string]$Target = "x86_64-pc-windows-msvc",
    [string]$TargetDirectory,
    [string]$OutputDirectory
)

$ErrorActionPreference = "Stop"
$root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
if (!$TargetDirectory) { $TargetDirectory = Join-Path $root "rust/target" }
if (!$OutputDirectory) { $OutputDirectory = Join-Path $root "release-assets" }

$targetDir = [IO.Path]::GetFullPath($TargetDirectory)
$outputDir = [IO.Path]::GetFullPath($OutputDirectory)
$previousFlags = $env:RUSTFLAGS
try {
    $env:RUSTFLAGS = ("$previousFlags -C target-feature=+crt-static").Trim()
    $version = (Get-Content "$root/rust/Cargo.toml" | Select-String '^version = "([0-9.]+)"').Matches[0].Groups[1].Value
    $numbers = $version.Replace('.', ',') + ',0'
    $rc = Get-ChildItem "${env:ProgramFiles(x86)}/Windows Kits/10/bin/*/x64/rc.exe" |
        Sort-Object { [version]$_.Directory.Parent.Name } -Descending | Select-Object -First 1
    if (!$rc) { throw "Windows SDK rc.exe not found." }
    New-Item -ItemType Directory -Force -Path $targetDir | Out-Null
    $resource = Join-Path $targetDir 'mousepointer.res'
    $source = Join-Path $targetDir 'mousepointer.rc'
    $icon = (Join-Path $root 'assets/app.ico').Replace('\','/')
    @"
1 ICON "$icon"
1 VERSIONINFO
 FILEVERSION $numbers
 PRODUCTVERSION $numbers
 FILETYPE 1
BEGIN
 BLOCK "StringFileInfo"
 BEGIN
  BLOCK "040904B0"
  BEGIN
   VALUE "ProductName", "MousePointer"
   VALUE "FileDescription", "MousePointer"
   VALUE "FileVersion", "$version"
   VALUE "ProductVersion", "$version"
  END
 END
 BLOCK "VarFileInfo"
 BEGIN
  VALUE "Translation", 0x409, 1200
 END
END
"@ | Set-Content $source -Encoding Unicode
    & $rc.FullName /nologo /fo $resource $source
    if ($LASTEXITCODE) { throw "Failed to compile Windows resources." }
    $argsForCargo = @(
        "rustc", "--bin", "mousepointer", "--locked", "--release", "--target", $Target, "--features", "desktop",
        "--manifest-path", (Join-Path $root "rust/Cargo.toml"), "--target-dir", $targetDir, "--", "-C", "link-arg=$resource"
    )
    & $Cargo @argsForCargo
    if ($LASTEXITCODE -ne 0) { throw "Rust portable build failed ($LASTEXITCODE)." }
} finally {
    $env:RUSTFLAGS = $previousFlags
}

$exe = Join-Path $targetDir "$Target/release/mousepointer.exe"
New-Item -ItemType Directory -Path $outputDir -Force | Out-Null
$destination = Join-Path $outputDir "MousePointer_Rust_Portable.exe"
Copy-Item -LiteralPath $exe -Destination $destination
$checksum = (Get-FileHash -LiteralPath $destination -Algorithm SHA256).Hash.ToLowerInvariant()
"$checksum *$([IO.Path]::GetFileName($destination))" |
    Set-Content -LiteralPath "$destination.sha256" -Encoding ascii
Get-Item -LiteralPath $destination, "$destination.sha256"

$versioned = Join-Path $outputDir "MousePointer_v${version}_Portable.exe"
Copy-Item -LiteralPath $destination -Destination $versioned
"$checksum *$([IO.Path]::GetFileName($versioned))" | Set-Content "$versioned.sha256" -Encoding ascii
