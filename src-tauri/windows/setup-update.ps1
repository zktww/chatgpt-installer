# Embedded at build time. The caller invokes Invoke-SetupUpdate after loading these functions.
function Write-SetupUpdateLog([string]$message) {
    if (!$env:CG_UPDATE_LOG) { return }
    try {
        $line = "[setup-update] $([DateTime]::UtcNow.ToString('o')) $message`r`n"
        [IO.File]::AppendAllText($env:CG_UPDATE_LOG, $line, [Text.UTF8Encoding]::new($false))
    } catch {}
}

function Assert-SetupSigned([string]$path) {
    $signature = Get-AuthenticodeSignature -LiteralPath $path
    if ($signature.Status -ne 'Valid' -or !$signature.SignerCertificate) { throw 'Invalid signature' }
    return $signature.SignerCertificate.Thumbprint
}

function Assert-SetupFileDigest([string]$path, [string]$expected) {
    if (!$expected -or (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash -ne $expected) {
        throw 'Hash mismatch'
    }
}

function Invoke-SetupProcess([string]$setupPath, [string]$installDir) {
    # NSIS requires /D= as the final unquoted parameter; /UPDATE activates Tauri's update hook mode.
    $proc = Start-Process -FilePath $setupPath -ArgumentList ('/UPDATE /S /D=' + $installDir) -Wait -PassThru
    return $proc.ExitCode
}

function Start-UpgradedSetupApp([string]$path) {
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
                if (!$signal.WaitOne(0)) { throw 'Upgraded installer exited before the UI was ready' }
                return
            }
            if ($clock.Elapsed.TotalSeconds -ge 45) { return 'unconfirmed' }
        }
    } finally {
        $signal.Dispose()
    }
}

function Restore-SetupRegistryVersion([string]$installDir, [string]$uninstaller, [string]$oldVersion) {
    if (!$oldVersion) { return }
    try {
        $roots = @('HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*')
        foreach ($entry in (Get-ItemProperty -Path $roots -ErrorAction SilentlyContinue)) {
            $locMatch = $entry.InstallLocation -and ($entry.InstallLocation.TrimEnd('\') -ieq $installDir.TrimEnd('\'))
            $uninstMatch = $entry.UninstallString -and $entry.UninstallString.Contains($uninstaller)
            if ($locMatch -or $uninstMatch) {
                Set-ItemProperty -LiteralPath $entry.PSPath -Name 'DisplayVersion' -Value $oldVersion -ErrorAction SilentlyContinue
            }
        }
    } catch {}
}

function Install-SetupUpgrade([string]$old, [string]$setup, [string]$installDir, [string]$stageDir) {
    $backup = Join-Path $stageDir 'previous.exe'
    $uninstaller = Join-Path $installDir 'uninstall.exe'
    $backupUninstaller = Join-Path $stageDir 'previous-uninstall.exe'
    $uninstallerHash = $null
    $ranInstaller = $false
    $keepStage = $false
    try {
        Assert-SetupFileDigest $old $env:CG_UPDATE_ORIGINAL_HASH
        $expectedSigner = $null
        if ($env:CG_UPDATE_REQUIRE_SIGNED -ne 'no') {
            $expectedSigner = Assert-SetupSigned $old
            if ((Assert-SetupSigned $setup) -ne $expectedSigner) { throw 'Signer mismatch' }
        }
        Assert-SetupFileDigest $setup $env:CG_UPDATE_HASH
        Copy-Item -LiteralPath $old -Destination $backup -Force
        Assert-SetupFileDigest $backup $env:CG_UPDATE_ORIGINAL_HASH
        if (Test-Path -LiteralPath $uninstaller -PathType Leaf) {
            $uninstallerHash = (Get-FileHash -LiteralPath $uninstaller -Algorithm SHA256).Hash
            Copy-Item -LiteralPath $uninstaller -Destination $backupUninstaller -Force
            Assert-SetupFileDigest $backupUninstaller $uninstallerHash
        }

        $ranInstaller = $true
        $exitCode = Invoke-SetupProcess $setup $installDir
        if ($exitCode -ne 0 -or !(Test-Path -LiteralPath $old -PathType Leaf)) {
            throw "Silent setup upgrade failed (exit $exitCode)"
        }
        if ($env:CG_UPDATE_REQUIRE_SIGNED -ne 'no') {
            if ((Assert-SetupSigned $old) -ne $expectedSigner) { throw 'Upgraded signer mismatch' }
        }
        $status = Start-UpgradedSetupApp $old
        if ($status -eq 'unconfirmed') {
            $keepStage = $true
            Write-SetupUpdateLog 'startup unconfirmed after 45s; backup retained in stage dir'
        }
    } catch {
        Write-SetupUpdateLog "upgrade failed, recovering previous helper: $($_.Exception.Message)"
        if ($ranInstaller) {
            if (Test-Path -LiteralPath $backup -PathType Leaf) {
                Assert-SetupFileDigest $backup $env:CG_UPDATE_ORIGINAL_HASH
                if ($env:CG_UPDATE_REQUIRE_SIGNED -ne 'no') {
                    Assert-SetupSigned $backup | Out-Null
                }
                Copy-Item -LiteralPath $backup -Destination $old -Force
                Assert-SetupFileDigest $old $env:CG_UPDATE_ORIGINAL_HASH
                if ($uninstallerHash -and (Test-Path -LiteralPath $backupUninstaller -PathType Leaf)) {
                    Assert-SetupFileDigest $backupUninstaller $uninstallerHash
                    Copy-Item -LiteralPath $backupUninstaller -Destination $uninstaller -Force
                }
                Restore-SetupRegistryVersion $installDir $uninstaller $env:CG_UPDATE_OLD_VERSION
                Start-Process -FilePath $old -ArgumentList '--update-rolled-back'
            }
        } elseif (Test-Path -LiteralPath $old -PathType Leaf) {
            # Pre-install check failed before touching installDir; reopen intact original app.
            $intact = $false
            try {
                Assert-SetupFileDigest $old $env:CG_UPDATE_ORIGINAL_HASH
                if ($env:CG_UPDATE_REQUIRE_SIGNED -ne 'no') {
                    Assert-SetupSigned $old | Out-Null
                }
                $intact = $true
            } catch {}
            if ($intact) {
                Start-Process -FilePath $old -ArgumentList '--update-aborted'
            }
        }
        throw
    } finally {
        if (!$keepStage -and $stageDir -and (Test-Path -LiteralPath $stageDir)) {
            Remove-Item -LiteralPath $stageDir -Recurse -Force -ErrorAction SilentlyContinue
        }
    }
}

function Invoke-SetupUpdate {
    $ErrorActionPreference = 'Stop'
    $stageDir = $env:CG_UPDATE_STAGE_DIR
    $pidNum = [int]$env:CG_UPDATE_PID
    $parentApp = if ($pidNum -gt 4) { Get-Process -Id $pidNum -ErrorAction SilentlyContinue } else { $null }
    if ($parentApp -and !$parentApp.WaitForExit(30000)) {
        Write-SetupUpdateLog 'previous installer process did not exit within 30s'
        if ($stageDir -and (Test-Path -LiteralPath $stageDir)) {
            Remove-Item -LiteralPath $stageDir -Recurse -Force -ErrorAction SilentlyContinue
        }
        throw 'Installer is still running'
    }
    Install-SetupUpgrade $env:CG_UPDATE_OLD $env:CG_UPDATE_NEW $env:CG_UPDATE_DIR $stageDir
}
