# Run only on a disposable hosted Windows runner, without signing or publishing credentials.
# Installs the helper into a fresh folder. No ChatGPT package is downloaded or installed.
param(
    [ValidateSet('x64', 'arm64')]
    [string]$Architecture = 'x64'
)
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_OS -ne 'Windows' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') {
    throw 'The installer lifecycle test requires a GitHub-hosted Windows runner.'
}
$version = (Get-Content -LiteralPath 'package.json' -Raw | ConvertFrom-Json).version
if ($version -notmatch '^\d+\.\d+\.\d+$') { throw 'Invalid installer version' }
$portable = (Get-Item -LiteralPath 'dist-release/chatgpt-installer.exe').FullName
$portableArm64 = (Get-Item -LiteralPath 'dist-release/chatgpt-installer-arm64.exe').FullName
$setup = (Get-Item -LiteralPath "dist-release/chatgpt-installer_$($version)_x64-setup.exe").FullName
$setupArm64 = (Get-Item -LiteralPath "dist-release/chatgpt-installer_$($version)_arm64-setup.exe").FullName

function Get-PeMachine([string]$FilePath) {
    $bytes = [IO.File]::ReadAllBytes($FilePath)
    $peOffset = [BitConverter]::ToInt32($bytes, 0x3C)
    return [BitConverter]::ToUInt16($bytes, $peOffset + 4)
}

if ((Get-PeMachine $portable) -ne 0x8664 -or (Get-Item -LiteralPath $setup).Length -lt 1048576) {
    throw 'x64 release artifacts failed PE architecture or size check'
}
if ((Get-PeMachine $portableArm64) -ne 0xAA64 -or (Get-Item -LiteralPath $setupArm64).Length -lt 1048576) {
    throw 'ARM64 release artifacts failed PE architecture or size check'
}

$activePortable = if ($Architecture -eq 'arm64') { $portableArm64 } else { $portable }
$activeSetup = if ($Architecture -eq 'arm64') { $setupArm64 } else { $setup }
$expectedMachine = if ($Architecture -eq 'arm64') { 0xAA64 } else { 0x8664 }

function Test-InstallerApp([string]$Executable, [string]$ExpectedKind) {
    $reported = (& $Executable --version | Out-String).Trim()
    if ($LASTEXITCODE -ne 0 -or $reported -ne "chatgpt-installer $version") {
        throw "Version mismatch for $Executable"
    }
    # A runner may lack network or AppX services. Check the report contract even on a blocker.
    $raw = & $Executable --diagnose --json | Out-String
    $code = $LASTEXITCODE
    $report = $raw | ConvertFrom-Json -ErrorAction Stop
    if ($code -notin @(0, 1) -or $report.exit_code -ne $code -or
        $report.installer -ne $version -or $report.installer_kind -ne $ExpectedKind -or
        $report.signature_status -notin @('valid','unsigned','unknown') -or
        $report.account -notin @('user','admin','cross_admin') -or
        $report.provisioning -notin @('not_checked','absent','unknown','provisioned') -or
        $null -eq $report.history -or
        @($report.checks).Count -lt 1 -or $report.ok -ne ($code -eq 0)) {
        throw "Unexpected diagnostic result for $ExpectedKind (exit $code)"
    }
    Write-Host "Verified $Architecture $ExpectedKind diagnostics and helper version $version."
    & (Join-Path $PSScriptRoot 'windows-smoke.ps1') -Executable $Executable
}

$portableKind = if ((Get-AuthenticodeSignature -LiteralPath $activePortable).Status -eq 'Valid') { 'signed' } else { 'portable' }
Test-InstallerApp $activePortable $portableKind

$target = Join-Path $env:RUNNER_TEMP ('installer-test-' + [guid]::NewGuid().ToString('N'))
$installed = Join-Path $target 'chatgpt-installer.exe'
$uninstaller = Join-Path $target 'uninstall.exe'

# NSIS expects /D as the final unquoted argument, even when the path contains spaces.
$setupResult = Start-Process -FilePath $activeSetup -ArgumentList "/S /D=$target" -Wait -PassThru
if ($setupResult.ExitCode -ne 0 -or !(Test-Path -LiteralPath $installed -PathType Leaf) -or
    !(Test-Path -LiteralPath $uninstaller -PathType Leaf) -or
    (Get-PeMachine $installed) -ne $expectedMachine) {
    throw "Setup ($Architecture) did not produce the expected helper and uninstaller"
}
try {
    Test-InstallerApp $installed 'setup'
    if ($Architecture -eq 'x64') {
        $sameArchUpgrade = Start-Process -FilePath $activeSetup -ArgumentList "/UPDATE /S /D=$target" -Wait -PassThru
        if ($sameArchUpgrade.ExitCode -ne 0 -or !(Test-Path -LiteralPath $installed -PathType Leaf) -or
            !(Test-Path -LiteralPath $uninstaller -PathType Leaf) -or
            (Get-PeMachine $installed) -ne 0x8664) {
            throw 'In-place x64 -> x64 NSIS /UPDATE upgrade failed'
        }
        Test-InstallerApp $installed 'setup'
        Write-Host 'Verified x64 -> x64 in-place NSIS /UPDATE upgrade.'
    }
} finally {
    $removed = Start-Process -FilePath $uninstaller -ArgumentList '/S' -Wait -PassThru
    if ($removed.ExitCode -ne 0 -or (Test-Path -LiteralPath $installed)) {
        throw 'The installer could not be removed cleanly'
    }
}

# On native Windows 11 ARM64 hardware, also verify the x64-emulated -> native ARM64 in-place /UPDATE upgrade path.
if ($Architecture -eq 'arm64') {
    $migTarget = Join-Path $env:RUNNER_TEMP ('installer-mig-' + [guid]::NewGuid().ToString('N'))
    $migInstalled = Join-Path $migTarget 'chatgpt-installer.exe'
    $migUninstaller = Join-Path $migTarget 'uninstall.exe'
    $seedResult = Start-Process -FilePath $setup -ArgumentList "/S /D=$migTarget" -Wait -PassThru
    if ($seedResult.ExitCode -ne 0 -or !(Test-Path -LiteralPath $migInstalled -PathType Leaf) -or
        (Get-PeMachine $migInstalled) -ne 0x8664) {
        throw 'Failed to seed x64 setup installation on ARM64 runner'
    }
    try {
        $upgradeResult = Start-Process -FilePath $setupArm64 -ArgumentList "/UPDATE /S /D=$migTarget" -Wait -PassThru
        if ($upgradeResult.ExitCode -ne 0 -or !(Test-Path -LiteralPath $migInstalled -PathType Leaf) -or
            !(Test-Path -LiteralPath $migUninstaller -PathType Leaf) -or
            (Get-PeMachine $migInstalled) -ne 0xAA64) {
            throw 'In-place x64 -> native ARM64 NSIS /UPDATE migration failed'
        }
        Test-InstallerApp $migInstalled 'setup'
        Write-Host 'Verified x64 -> native ARM64 in-place NSIS /UPDATE migration.'
    } finally {
        if (Test-Path -LiteralPath $migUninstaller -PathType Leaf) {
            $migRemoved = Start-Process -FilePath $migUninstaller -ArgumentList '/S' -Wait -PassThru
            if ($migRemoved.ExitCode -ne 0 -or (Test-Path -LiteralPath $migInstalled)) {
                throw 'Migrated ARM64 installer could not be removed cleanly'
            }
        }
    }
}

Write-Host "Final $Architecture portable and NSIS installer checks passed."
