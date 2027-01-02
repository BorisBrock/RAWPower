# Starts the app from the .zip that package.ps1 has made, with Direct3D 12, and closes it again.
# Fails if it does not open its window, or ends with an error. Needs PowerShell 7.4 or newer.
$ErrorActionPreference = 'Stop'
Set-Location "$PSScriptRoot\..\.."

$folder = "$PWD\.build\windows\start-test"
$errors = "$folder\errors.txt"
if (Test-Path $folder) { Remove-Item $folder -Recurse -Force }
Expand-Archive .build\windows\packages\RawPower-*-windows-x64.zip $folder
$exe = (Get-Item "$folder\*\raw-power.exe").FullName

# Build servers have no graphics card, but Direct3D 12 also works without one.
$app = Start-Process $exe -PassThru -RedirectStandardError $errors -Environment @{ WGPU_BACKEND = 'dx12' }
$null = $app.Handle # Otherwise, there is no exit code later.
try {
    $end = (Get-Date).AddMinutes(2)
    while (-not $app.HasExited -and $app.MainWindowHandle -eq 0 -and (Get-Date) -lt $end) {
        Start-Sleep -Milliseconds 500
        $app.Refresh()
    }
    if (-not $app.HasExited) {
        if ($app.MainWindowHandle -eq 0) { throw 'The app did not open a window' }
        # Long enough to draw something.
        Start-Sleep -Seconds 5
        # This may also be the message about an error. The app then ends with an exit code.
        $null = $app.CloseMainWindow()
        if (-not $app.WaitForExit(60000)) { throw 'The app did not close' }
    }
    if ($app.ExitCode -ne 0) { throw "The app ended with exit code $($app.ExitCode)" }
    'The app starts'
} finally {
    if (-not $app.HasExited) {
        $app.Kill()
        $app.WaitForExit()
    }
    Get-Content $errors
}
Remove-Item $folder -Recurse -Force
