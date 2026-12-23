# Runs the built GUI with a throwaway settings folder. Never starts a deployment.
param([Parameter(Mandatory=$true)][string]$Executable)
$ErrorActionPreference = 'Stop'
$exe = Get-Item -LiteralPath $Executable
$work = Join-Path ([IO.Path]::GetTempPath()) ('installer-ui-' + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $work
$profile = Join-Path $work 'com.github.chatgpt-installer'
$null = New-Item -ItemType Directory -Path $profile
$log = Join-Path $profile 'installer.log'
$settings = Join-Path $profile 'settings.json'
# Exercise loading existing user preferences and a harmless legacy field.
[IO.File]::WriteAllText($settings, '{"language":"en","auto_update":"off","check_self_update":false,"keep_msix":true,"legacy":1}')
$clock = [Diagnostics.Stopwatch]::StartNew()
$token = [guid]::NewGuid().ToString('N')
$signal = [Threading.EventWaitHandle]::new($false, 'ManualReset', ('Local\ChatGPT-Installer-' + $token))
$app = $null
try {
    $start = [Diagnostics.ProcessStartInfo]::new($exe.FullName)
    $start.UseShellExecute = $false
    $start.EnvironmentVariables['CG_INSTALLER_READY'] = $token
    $start.Arguments = '--no-update-check "--data-dir=' + $work + '" "--pkg-dir=' + $work + '"'
    $app = [Diagnostics.Process]::Start($start)
    $ready = $false
    do {
        Start-Sleep -Milliseconds 200
        $app.Refresh()
        if ($app.HasExited) { throw 'Installer exited before rendering' }
        if ((Test-Path $log) -and $app.MainWindowHandle -ne [IntPtr]::Zero) {
            $ready = (Get-Content -LiteralPath $log -Raw -Encoding UTF8) -match '\[ui\] ready styled=true'
        }
    } until ($ready -or $clock.Elapsed.TotalSeconds -gt 35)
    if (!$ready) {
        # Report only readiness flags. Do not dump diagnostic logs or paths.
        $events = if (Test-Path $log) { Get-Content -LiteralPath $log -Raw -Encoding UTF8 } else { '' }
        $started = $events -match '\[app\] start'
        $rendered = $events -match '\[ui\] ready'
        $styled = $events -match '\[ui\] ready styled=true'
        $visible = $app.MainWindowHandle -ne [IntPtr]::Zero
        throw "WebView2 readiness failed after $($clock.ElapsedMilliseconds) ms (started=$started rendered=$rendered styled=$styled visible=$visible signal=$($signal.WaitOne(0)))"
    }
    if (!$signal.WaitOne(3000)) { throw 'Portable update readiness signal missing' }
    $clock.Stop()
    $app.Refresh()
    $memory = $app.WorkingSet64
    # Use an unsupported architecture as a second guard against real downloads.
    $output = Join-Path $work 'busy.json'
    $busy = Start-Process -FilePath $exe.FullName -Wait -PassThru -RedirectStandardOutput $output -ArgumentList @('--download-only','--arch=invalid','--json', ('"--data-dir=' + $work + '"'))
    if ($busy.ExitCode -ne 2 -or (Get-Content -LiteralPath $output -Raw -Encoding UTF8 | ConvertFrom-Json).error.code -ne 'BUSY') { throw 'Unexpected second-instance response' }
    # Exercise the full wrapper with a throwaway bundle while the GUI holds the lock.
    # Even if the lock regresses, neither fixture can pass package verification.
    $bundle = Join-Path $work 'offline test'
    $null = New-Item -ItemType Directory -Path $bundle
    $sums = foreach ($name in @('ChatGPT-x64.msix','ChatGPT-License.xml')) {
        $file = Join-Path $bundle $name
        [IO.File]::WriteAllText($file, 'fixture')
        (Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash + '  ' + $name
    }
    $sums | Set-Content -LiteralPath (Join-Path $bundle 'SHA256SUMS.txt') -Encoding ASCII
    $audit = Join-Path $bundle 'audit record.jsonl'
    $wrapped = & powershell.exe -NonInteractive -NoProfile -File (Join-Path $PSScriptRoot 'deploy.ps1') -Installer $exe.FullName -Bundle $bundle -Arch x64 -Scope user -Log $audit
    if ($LASTEXITCODE -ne 2 -or ($wrapped | ConvertFrom-Json).error.code -ne 'BUSY') { throw 'Wrapper did not forward the CLI response' }
    if ((Get-Content -LiteralPath $audit -Raw -Encoding UTF8 | ConvertFrom-Json).exit_code -ne 2) { throw 'Audit log missing BUSY result' }
    $global:LASTEXITCODE = 0
    $prefs = Get-Content -LiteralPath $settings -Raw -Encoding UTF8 | ConvertFrom-Json
    if (!$prefs.keep_msix -or $prefs.legacy -ne 1) { throw 'User settings changed unexpectedly' }
    $metrics = "WebView2 ready in $($clock.ElapsedMilliseconds) ms. Process working set $([math]::Round($memory / 1MB,1)) MiB. Portable EXE $($exe.Length) bytes."
    Write-Host $metrics
    if ($env:GITHUB_STEP_SUMMARY) { Add-Content -Path $env:GITHUB_STEP_SUMMARY -Value $metrics }
} finally {
    $signal.Dispose()
    if ($app -and !$app.HasExited) {
        $null = $app.CloseMainWindow()
        if (!$app.WaitForExit(5000)) { $app.Kill(); $app.WaitForExit() }
    }
    Remove-Item -LiteralPath $work -Recurse -ErrorAction SilentlyContinue
}
