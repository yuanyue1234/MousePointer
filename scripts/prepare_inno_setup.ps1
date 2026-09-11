param()

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

$root = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$toolRoot = Join-Path $root "build\tools"
$installRoot = Join-Path $toolRoot "Inno Setup 7"
$iscc = Join-Path $installRoot "ISCC.exe"
$setup = Join-Path $toolRoot "innosetup-7.1.0-x64.exe"
$downloadUrl = "https://github.com/jrsoftware/issrc/releases/download/is-7_1_0/innosetup-7.1.0-x64.exe"
$expectedSha256 = "0362A383ED217D4C4239B5933866DD96D3EB2102737DA92F80F6057A4B40DF2F"

if (Test-Path -LiteralPath $iscc) {
    $iscc
    exit 0
}

New-Item -ItemType Directory -Force -Path $toolRoot | Out-Null
if (-not (Test-Path -LiteralPath $setup)) {
    Invoke-WebRequest -Uri $downloadUrl -OutFile $setup
}

$actualHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $setup).Hash
if ($actualHash -ne $expectedSha256) {
    throw "Inno Setup SHA256 mismatch: $actualHash"
}
$signature = Get-AuthenticodeSignature -LiteralPath $setup
if ($signature.Status -ne [System.Management.Automation.SignatureStatus]::Valid -or
    $signature.SignerCertificate.Subject -notlike "CN=Pyrsys B.V.*") {
    throw "Inno Setup signature verification failed: $($signature.Status)"
}

$process = Start-Process -FilePath $setup -ArgumentList @(
    "/VERYSILENT",
    "/SUPPRESSMSGBOXES",
    "/NORESTART",
    "/CURRENTUSER",
    "/NOICONS",
    ('/DIR="' + $installRoot + '"')
) -PassThru -Wait
if ($process.ExitCode -ne 0 -or -not (Test-Path -LiteralPath $iscc)) {
    throw "Unable to prepare Inno Setup compiler (exit $($process.ExitCode))."
}

$iscc
