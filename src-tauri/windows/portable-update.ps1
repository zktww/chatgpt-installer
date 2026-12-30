# Embedded at build time. The caller invokes Invoke-PortableUpdate after loading these functions.
function Assert-Signed([string]$path) {
    $signature = Get-AuthenticodeSignature -LiteralPath $path
    if ($signature.Status -ne 'Valid' -or !$signature.SignerCertificate) { throw 'Invalid signature' }
    return $signature.SignerCertificate.Thumbprint
}

function Assert-FileDigest([string]$path, [string]$expected) {
    if (!$expected -or (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash -ne $expected) {
        throw 'Hash mismatch'
    }
}

function Assert-Update([string]$old, [string]$new) {
    Assert-FileDigest $old $env:CG_UPDATE_ORIGINAL_HASH
    if ($env:CG_UPDATE_REQUIRE_SIGNED -ne 'no') {
        if ((Assert-Signed $old) -ne (Assert-Signed $new)) { throw 'Signer mismatch' }
    }
    Assert-FileDigest $new $env:CG_UPDATE_HASH
    $info = (Get-Item -LiteralPath $new).VersionInfo
    $current = (Get-Item -LiteralPath $old).VersionInfo
    if (!$current.ProductName -or $info.ProductName -ne $current.ProductName) { throw 'Product mismatch' }
    if ($info.FileVersion -notin @($env:CG_UPDATE_VERSION, ($env:CG_UPDATE_VERSION + '.0'))) { throw 'Version mismatch' }
}

function Start-UpdatedInstaller([string]$path) {
    $token = [guid]::NewGuid().ToString('N')
    $signal = [Threading.EventWaitHandle]::new($false, 'ManualReset', ('Local\ChatGPT-Installer-' + $token))
    try {
        $start = [Diagnostics.ProcessStartInfo]::new($path)
        $start.UseShellExecute = $false
        $start.EnvironmentVariables['CG_INSTALLER_READY'] = $token
        $next = [Diagnostics.Process]::Start($start)
        $clock = [Diagnostics.Stopwatch]::StartNew()
        while (!$signal.WaitOne(200)) {
            if ($next.HasExited) {
                if (!$signal.WaitOne(0)) { throw 'Installer exited before the UI was ready' }
                return
            }
            # Never kill or replace a live process. Leave the verified backup for manual recovery.
            if ($clock.Elapsed.TotalSeconds -ge 45) { return 'unconfirmed' }
        }
    } finally {
        $signal.Dispose()
    }
}

function Install-Replacement([string]$old, [string]$new) {
    $previous = Join-Path (Split-Path -Parent $new) 'previous.exe'
    if (Test-Path -LiteralPath $previous) { throw 'Backup already exists' }
    Assert-Update $old $new
    [IO.File]::Replace($new, $old, $previous)
    try {
        Assert-FileDigest $old $env:CG_UPDATE_HASH
        $status = Start-UpdatedInstaller $old
    } catch {
        # A backup in a writable folder must still be the original verified binary.
        Assert-FileDigest $previous $env:CG_UPDATE_ORIGINAL_HASH
        if ($env:CG_UPDATE_REQUIRE_SIGNED -ne 'no') {
            Assert-Signed $previous | Out-Null
        }
        [IO.File]::Replace($previous, $old, $new)
        Assert-FileDigest $old $env:CG_UPDATE_ORIGINAL_HASH
        Start-Process -FilePath $old -ArgumentList '--update-rolled-back'
        throw
    }
    if ($status -eq 'unconfirmed') { throw 'Startup unconfirmed. Backup retained.' }
}

function Invoke-PortableUpdate {
    $ErrorActionPreference = 'Stop'
    $old = $env:CG_UPDATE_OLD
    $new = $env:CG_UPDATE_NEW
    if (!$new) {
        Assert-FileDigest $old $env:CG_UPDATE_ORIGINAL_HASH
        if ($env:CG_UPDATE_REQUIRE_SIGNED -ne 'no') {
            Assert-Signed $old | Out-Null
        }
        return
    }
    Assert-Update $old $new
    if ($env:CG_UPDATE_APPLY -ne 'yes') { return }
    $pidNum = [int]$env:CG_UPDATE_PID
    $parentApp = if ($pidNum -gt 4) { Get-Process -Id $pidNum -ErrorAction SilentlyContinue } else { $null }
    if ($parentApp -and !$parentApp.WaitForExit(30000)) { throw 'Installer is still running' }
    Install-Replacement $old $new
    $backupDir = Split-Path -Parent $new
    if ($backupDir -and (Split-Path -Leaf $backupDir) -like 'ChatGPT-Installer-backup-*') {
        Remove-Item -LiteralPath $backupDir -Recurse -Force -ErrorAction SilentlyContinue
    }
}
