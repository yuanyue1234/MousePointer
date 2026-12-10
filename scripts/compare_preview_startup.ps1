param(
    [Parameter(Mandatory)][string]$LegacyPython,
    [Parameter(Mandatory)][string]$RustExe,
    [string]$Cursor = "$env:SystemRoot\Cursors\aero_busy.ani",
    [ValidateRange(1, 100)][int]$Runs = 7,
    [ValidateRange(1, 120)][int]$TimeoutSeconds = 20
)

$ErrorActionPreference = "Stop"
$root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$legacy = (Resolve-Path -LiteralPath $LegacyPython).Path
$native = (Resolve-Path -LiteralPath $RustExe).Path
$cursorPath = (Resolve-Path -LiteralPath $Cursor).Path

function Measure-Preview {
    param([string]$Executable, [string[]]$Arguments)

    $watch = [Diagnostics.Stopwatch]::StartNew()
    $process = Start-Process -FilePath $Executable -ArgumentList $Arguments -WorkingDirectory $root -PassThru
    try {
        while ($watch.Elapsed.TotalSeconds -lt $TimeoutSeconds) {
            $process.Refresh()
            if ($process.HasExited) {
                throw "Preview process exited before creating a visible window ($($process.ExitCode))."
            }
            if ($process.MainWindowHandle -ne [IntPtr]::Zero) {
                return $watch.Elapsed.TotalMilliseconds
            }
            Start-Sleep -Milliseconds 10
        }
        throw "Preview timed out after $TimeoutSeconds seconds."
    } finally {
        if (!$process.HasExited) {
            Stop-Process -Id $process.Id -ErrorAction SilentlyContinue
            $process.WaitForExit()
        }
        $process.Dispose()
    }
}

function Summarize {
    param([string]$Runtime, [double[]]$Samples)
    $sorted = @($Samples | Sort-Object)
    $middle = [int][Math]::Floor($sorted.Count / 2)
    $median = if ($sorted.Count % 2) {
        $sorted[$middle]
    } else {
        ($sorted[$middle - 1] + $sorted[$middle]) / 2
    }
    [pscustomobject]@{
        Runtime = $Runtime
        MedianMs = [Math]::Round($median, 1)
        MaxMs = [Math]::Round($sorted[-1], 1)
        SamplesMs = @($Samples | ForEach-Object { [Math]::Round($_, 1) })
    }
}

$entryPoint = Join-Path $root "main.py"
$quotedEntry = '"' + $entryPoint + '"'
$quotedCursor = '"' + $cursorPath + '"'
$pythonSamples = @()
$rustSamples = @()
for ($run = 0; $run -lt $Runs; $run++) {
    $pythonSamples += Measure-Preview $legacy @($quotedEntry, '--preview-cursor', $quotedCursor)
    $rustSamples += Measure-Preview $native @('--preview-cursor', $quotedCursor)
}
Summarize "Python source" $pythonSamples
Summarize "Rust" $rustSamples
