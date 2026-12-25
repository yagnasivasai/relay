param(
    [string]$Executable = (Join-Path $PSScriptRoot '../target/release/relay.exe')
)

$ErrorActionPreference = 'Stop'
$exe = (Resolve-Path -LiteralPath $Executable).Path
$checks = [ordered]@{
    '--smoke' = 'GPUI painted the ConPTY smoke marker'
    '--workspace-smoke' = 'GPUI workspace smoke completed'
}

foreach ($check in $checks.GetEnumerator()) {
    $start = [Diagnostics.ProcessStartInfo]::new($exe, $check.Key)
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $process = [Diagnostics.Process]::Start($start)
    try {
        $stdout = $process.StandardOutput.ReadToEndAsync()
        $stderr = $process.StandardError.ReadToEndAsync()
        $timeoutMs = if ($check.Key -eq '--workspace-smoke') { 100000 } else { 30000 }
        if (-not $process.WaitForExit($timeoutMs)) {
            $process.Kill()
            $process.WaitForExit()
            throw "$($check.Key) timed out"
        }
        Write-Output $stdout.Result
        if ($stderr.Result) { Write-Output $stderr.Result }
        if ($process.ExitCode -ne 0) {
            throw "$($check.Key) exited with code $($process.ExitCode)"
        }
        if (-not $stdout.Result.Contains($check.Value)) {
            throw "$($check.Key) exited before reporting success"
        }
    } finally {
        $process.Dispose()
    }
}
