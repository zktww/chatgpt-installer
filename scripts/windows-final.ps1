# Run only on a disposable hosted Windows runner, without signing or publishing credentials.
# Installs the helper into a fresh folder. No ChatGPT package is downloaded or installed.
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

$armBytes = [IO.File]::ReadAllBytes($portableArm64)
$armPeOffset = [BitConverter]::ToInt32($armBytes, 0x3C)
if ([BitConverter]::ToUInt16($armBytes, $armPeOffset + 4) -ne 0xAA64 -or (Get-Item -LiteralPath $setupArm64).Length -lt 1048576) {
    throw 'ARM64 release artifacts failed PE architecture or size check'
}
$target = Join-Path $env:RUNNER_TEMP ('installer-test-' + [guid]::NewGuid().ToString('N'))
$installed = Join-Path $target 'chatgpt-installer.exe'
$uninstaller = Join-Path $target 'uninstall.exe'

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
    Write-Host "Verified $ExpectedKind diagnostics and helper version $version."
    & (Join-Path $PSScriptRoot 'windows-smoke.ps1') -Executable $Executable
}

$portableKind = if ((Get-AuthenticodeSignature -LiteralPath $portable).Status -eq 'Valid') { 'signed' } else { 'portable' }
Test-InstallerApp $portable $portableKind
# NSIS expects /D as the final unquoted argument, even when the path contains spaces.
$setupResult = Start-Process -FilePath $setup -ArgumentList "/S /D=$target" -Wait -PassThru
if ($setupResult.ExitCode -ne 0 -or !(Test-Path -LiteralPath $installed -PathType Leaf) -or
    !(Test-Path -LiteralPath $uninstaller -PathType Leaf)) {
    throw 'Setup did not produce the expected helper and uninstaller'
}
try {
    Test-InstallerApp $installed 'setup'
} finally {
    $removed = Start-Process -FilePath $uninstaller -ArgumentList '/S' -Wait -PassThru
    if ($removed.ExitCode -ne 0 -or (Test-Path -LiteralPath $installed)) {
        throw 'The installer could not be removed cleanly'
    }
}
Write-Host 'Final portable and NSIS installer checks passed.'
