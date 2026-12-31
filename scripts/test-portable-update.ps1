# Disposable bytes only. Exercise the production replace and rollback functions without running binaries.
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot '../src-tauri/windows/portable-update.ps1')
$directory = Join-Path ([IO.Path]::GetTempPath()) ('installer update ' + [guid]::NewGuid().ToString('N'))
$old = Join-Path $directory 'installer.exe'
$new = Join-Path $directory 'update.exe'
$backup = Join-Path $directory 'previous.exe'
$null = New-Item -ItemType Directory -Path $directory
$originalHash = $env:CG_UPDATE_ORIGINAL_HASH
$updateHash = $env:CG_UPDATE_HASH
$requireSigned = $env:CG_UPDATE_REQUIRE_SIGNED

# Stub the two platform boundaries. File replacement and both digest checks are real.
function Assert-Signed([string]$path) {
    if ($env:CG_UPDATE_REQUIRE_SIGNED -eq 'no') { throw 'Assert-Signed must not run in Ed25519 unsigned mode' }
    if ($case -eq 'invalid-backup' -and $path -eq $backup) { throw 'Invalid signature' }
    return 'test signer'
}
function Assert-Update([string]$old, [string]$new) {
    Assert-FileDigest $old $env:CG_UPDATE_ORIGINAL_HASH
    if ($env:CG_UPDATE_REQUIRE_SIGNED -ne 'no') {
        Assert-Signed $old | Out-Null
    }
    Assert-FileDigest $new $env:CG_UPDATE_HASH
}
function Start-UpdatedInstaller([string]$path) {
    if ([IO.File]::ReadAllText($path) -ne 'new') { throw 'Unexpected launch target' }
    if ($case -in @('ready', 'ed25519-ready')) { return }
    if ($case -eq 'timeout') { return 'unconfirmed' }
    if ($case -eq 'tampered-backup') { [IO.File]::WriteAllText($backup,'changed') }
    throw 'Exited before readiness'
}
function Start-Process([string]$FilePath, [string]$ArgumentList) {
    if ($FilePath -ne $old -or $ArgumentList -notin @('--update-rolled-back', '--update-aborted') -or [IO.File]::ReadAllText($FilePath) -ne 'old') {
        throw 'Unexpected rollback target'
    }
    $script:restarted = $true
    $script:restartArg = $ArgumentList
}
try {
    foreach ($case in @('ready', 'ed25519-ready', 'ed25519-early-exit', 'early-exit', 'timeout', 'tampered-backup', 'invalid-backup', 'changed-download', 'changed-original', 'existing-backup')) {
        $script:restarted = $false
        $env:CG_UPDATE_REQUIRE_SIGNED = if ($case -like 'ed25519-*') { 'no' } else { 'yes' }
        [IO.File]::WriteAllText($old,'old')
        [IO.File]::WriteAllText($new,'new')
        [IO.File]::Delete($backup)
        $env:CG_UPDATE_ORIGINAL_HASH = (Get-FileHash -LiteralPath $old -Algorithm SHA256).Hash
        $env:CG_UPDATE_HASH = (Get-FileHash -LiteralPath $new -Algorithm SHA256).Hash
        if ($case -eq 'changed-download') { [IO.File]::WriteAllText($new,'changed') }
        if ($case -eq 'changed-original') { [IO.File]::WriteAllText($old,'changed') }
        if ($case -eq 'existing-backup') { [IO.File]::WriteAllText($backup,'keep') }
        $failed = $false
        try { Install-Replacement $old $new } catch { $failed = $true }
        if ($failed -ne ($case -notin @('ready', 'ed25519-ready'))) { throw "Unexpected update outcome for $case" }
        if ($script:restarted -ne ($case -in @('early-exit', 'ed25519-early-exit'))) { throw "Unexpected restart for $case" }
        $expected = switch ($case) {
            'changed-original' { 'changed' }
            'changed-download' { 'old' }
            'existing-backup' { 'old' }
            'early-exit' { 'old' }
            'ed25519-early-exit' { 'old' }
            default { 'new' }
        }
        if ([IO.File]::ReadAllText($old) -ne $expected) { throw "Incorrect installed file after $case" }
        if ($case -eq 'existing-backup' -and [IO.File]::ReadAllText($backup) -ne 'keep') { throw 'Backup overwritten' }
        if ($case -in @('ready','ed25519-ready','timeout','invalid-backup') -and [IO.File]::ReadAllText($backup) -ne 'old') { throw 'Missing original' }
    }
    Write-Host 'Portable update file replacement and rollback checks passed.'

    # Verify Invoke-PortableUpdate removes ChatGPT-Installer-backup-* once the new portable app is ready.
    $portableBackupDir = Join-Path $directory 'ChatGPT-Installer-backup-clean'
    $null = New-Item -ItemType Directory -Path $portableBackupDir
    $stagedPortableNew = Join-Path $portableBackupDir 'update.exe'
    [IO.File]::WriteAllText($old, 'old')
    [IO.File]::WriteAllText($stagedPortableNew, 'new')
    $case = 'ed25519-ready'
    $env:CG_UPDATE_REQUIRE_SIGNED = 'no'
    $env:CG_UPDATE_ORIGINAL_HASH = (Get-FileHash -LiteralPath $old -Algorithm SHA256).Hash
    $env:CG_UPDATE_HASH = (Get-FileHash -LiteralPath $stagedPortableNew -Algorithm SHA256).Hash
    $env:CG_UPDATE_OLD = $old
    $env:CG_UPDATE_NEW = $stagedPortableNew
    $env:CG_UPDATE_APPLY = 'yes'
    $env:CG_UPDATE_PID = '99999999'
    Invoke-PortableUpdate
    if (Test-Path -LiteralPath $portableBackupDir) {
        throw 'Invoke-PortableUpdate left ChatGPT-Installer-backup-* behind after successful readiness'
    }

    # Exercise setup upgrade wrapper: silent /UPDATE install, rollback relaunch, logging, and temp dir cleanup.
    . (Join-Path $PSScriptRoot '../src-tauri/windows/setup-update.ps1')
    $setupInstallDir = Join-Path $directory 'setup-install'
    $null = New-Item -ItemType Directory -Path $setupInstallDir
    $installedExe = Join-Path $setupInstallDir 'chatgpt-installer.exe'
    $installedUninstaller = Join-Path $setupInstallDir 'uninstall.exe'
    $logFile = Join-Path $directory 'installer.log'
    $oldLog = $env:CG_UPDATE_LOG
    $env:CG_UPDATE_LOG = $logFile

    function Assert-SetupSigned([string]$path) {
        if ($env:CG_UPDATE_REQUIRE_SIGNED -eq 'no') { throw 'Assert-SetupSigned must not run in Ed25519 unsigned mode' }
        return 'test signer'
    }
    function Invoke-SetupProcess([string]$setupPath, [string]$installDir) {
        if ($installDir -ne $setupInstallDir) { throw 'Unexpected setup target directory' }
        if ($setupCase -eq 'setup-exit-nonzero') {
            [IO.File]::WriteAllText($installedExe, 'partial-broken')
            [IO.File]::WriteAllText($installedUninstaller, 'partial-uninstaller')
            return 2
        }
        [IO.File]::WriteAllText($installedExe, 'upgraded-setup-exe')
        [IO.File]::WriteAllText($installedUninstaller, 'upgraded-uninstaller')
        return 0
    }
    function Start-UpgradedSetupApp([string]$path) {
        if ($path -ne $installedExe -or [IO.File]::ReadAllText($path) -ne 'upgraded-setup-exe') {
            throw 'Unexpected upgraded setup launch target'
        }
        if ($setupCase -in @('setup-ready', 'setup-ed25519-ready')) { return }
        if ($setupCase -eq 'setup-tampered-backup') {
            [IO.File]::WriteAllText((Join-Path $stageDir 'previous.exe'), 'corrupt-backup')
        }
        throw 'Exited before readiness'
    }

    try {
        foreach ($setupCase in @('setup-ready', 'setup-ed25519-ready', 'setup-exit-nonzero', 'setup-early-exit', 'setup-changed-download', 'setup-changed-original', 'setup-tampered-backup')) {
            $script:restarted = $false
            $script:restartArg = $null
            $old = $installedExe
            $stageDir = Join-Path $directory ('stage-' + $setupCase)
            $null = New-Item -ItemType Directory -Path $stageDir
            $setupPkg = Join-Path $stageDir 'chatgpt-installer_1.11.0_x64-setup.exe'
            [IO.File]::WriteAllText($installedExe, 'old')
            [IO.File]::WriteAllText($installedUninstaller, 'old-uninstaller')
            [IO.File]::WriteAllText($setupPkg, 'verified-setup-pkg')
            $env:CG_UPDATE_REQUIRE_SIGNED = if ($setupCase -eq 'setup-ed25519-ready') { 'no' } else { 'yes' }
            $env:CG_UPDATE_ORIGINAL_HASH = (Get-FileHash -LiteralPath $installedExe -Algorithm SHA256).Hash
            $env:CG_UPDATE_HASH = (Get-FileHash -LiteralPath $setupPkg -Algorithm SHA256).Hash
            if ($setupCase -eq 'setup-changed-download') {
                [IO.File]::WriteAllText($setupPkg, 'tampered-pkg')
            }
            if ($setupCase -eq 'setup-changed-original') {
                [IO.File]::WriteAllText($installedExe, 'changed')
            }
            $setupFailed = $false
            try {
                Install-SetupUpgrade $installedExe $setupPkg $setupInstallDir $stageDir
            } catch {
                $setupFailed = $true
            }
            $expectSuccess = $setupCase -in @('setup-ready', 'setup-ed25519-ready')
            if ($setupFailed -eq $expectSuccess) { throw "Unexpected setup outcome for $setupCase" }
            $expectRollbackRestart = $setupCase -in @('setup-exit-nonzero', 'setup-early-exit', 'setup-changed-download')
            if ($script:restarted -ne $expectRollbackRestart) { throw "Unexpected setup rollback restart for $setupCase" }
            if ($setupCase -eq 'setup-changed-download' -and $script:restartArg -ne '--update-aborted') {
                throw "Pre-install failure must pass --update-aborted, got $($script:restartArg)"
            }
            if ($setupCase -in @('setup-exit-nonzero', 'setup-early-exit') -and $script:restartArg -ne '--update-rolled-back') {
                throw "Mid-install rollback must pass --update-rolled-back, got $($script:restartArg)"
            }
            $expectedInstalled = switch ($setupCase) {
                'setup-ready' { 'upgraded-setup-exe' }
                'setup-ed25519-ready' { 'upgraded-setup-exe' }
                'setup-tampered-backup' { 'upgraded-setup-exe' }
                'setup-changed-original' { 'changed' }
                default { 'old' }
            }
            if ([IO.File]::ReadAllText($installedExe) -ne $expectedInstalled) {
                throw "Incorrect installed setup binary after $setupCase"
            }
            if ($setupCase -in @('setup-exit-nonzero', 'setup-early-exit') -and
                [IO.File]::ReadAllText($installedUninstaller) -ne 'old-uninstaller') {
                throw "Uninstaller was not restored after $setupCase"
            }
            if (Test-Path -LiteralPath $stageDir) {
                throw "Temporary setup stage directory was not cleaned up for $setupCase"
            }
        }
        $logged = Get-Content -LiteralPath $logFile -Raw -Encoding UTF8
        if ($logged -notmatch '\[setup-update\].*recovering previous helper') {
            throw 'Expected failure log entry from setup-update.ps1'
        }
        Write-Host 'Setup silent upgrade, rollback relaunch, logging and cleanup checks passed.'
    } finally {
        $env:CG_UPDATE_LOG = $oldLog
        Remove-Item Env:CG_UPDATE_OLD, Env:CG_UPDATE_NEW, Env:CG_UPDATE_APPLY, Env:CG_UPDATE_PID -ErrorAction SilentlyContinue
    }
} finally {
    $env:CG_UPDATE_ORIGINAL_HASH = $originalHash
    $env:CG_UPDATE_HASH = $updateHash
    $env:CG_UPDATE_REQUIRE_SIGNED = $requireSigned
    Remove-Item -LiteralPath $directory -Recurse -Force
}
