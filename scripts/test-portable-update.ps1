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
    if ($FilePath -ne $old -or $ArgumentList -ne '--update-rolled-back' -or [IO.File]::ReadAllText($FilePath) -ne 'old') {
        throw 'Unexpected rollback target'
    }
    $script:restarted = $true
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
} finally {
    $env:CG_UPDATE_ORIGINAL_HASH = $originalHash
    $env:CG_UPDATE_HASH = $updateHash
    $env:CG_UPDATE_REQUIRE_SIGNED = $requireSigned
    Remove-Item -LiteralPath $directory -Recurse -Force
}
