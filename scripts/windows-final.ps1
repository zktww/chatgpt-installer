# Run only on a disposable hosted Windows runner, without signing or publishing credentials.
# Installs the helper into a fresh folder. No ChatGPT package is downloaded or installed.
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_OS -ne 'Windows' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') {
    throw 'The installer lifecycle test requires a GitHub-hosted Windows runner.'
}
$version = (Get-Content -LiteralPath 'package.json' -Raw | ConvertFrom-Json).version
if ($version -notmatch '^\d+\.\d+\.\d+$') { throw 'Invalid installer version' }
$portable = (Get-Item -LiteralPath 'dist-release/chatgpt-installer.exe').FullName
$setup = (Get-Item -LiteralPath "dist-release/chatgpt-installer_$($version)_x64-setup.exe").FullName
$target = Join-Path $env:RUNNER_TEMP ('installer-test-' + [guid]::NewGuid().ToString('N'))
$installed = Join-Path $target 'chatgpt-installer.exe'
$uninstaller = Join-Path $target 'uninstall.exe'

function Test-InstallerApp([string]$Executable) {
    $reported = (& $Executable --version | Out-String).Trim()
    if ($LASTEXITCODE -ne 0 -or $reported -ne "chatgpt-installer $version") {
        throw "Version mismatch for $Executable"
    }
    & (Join-Path $PSScriptRoot 'windows-smoke.ps1') -Executable $Executable
}

Test-InstallerApp $portable
# NSIS expects /D as the final unquoted argument, even when the path contains spaces.
$setupResult = Start-Process -FilePath $setup -ArgumentList "/S /D=$target" -Wait -PassThru
if ($setupResult.ExitCode -ne 0 -or !(Test-Path -LiteralPath $installed -PathType Leaf) -or
    !(Test-Path -LiteralPath $uninstaller -PathType Leaf)) {
    throw 'Setup did not produce the expected helper and uninstaller'
}
try {
    Test-InstallerApp $installed
} finally {
    $removed = Start-Process -FilePath $uninstaller -ArgumentList '/S' -Wait -PassThru
    if ($removed.ExitCode -ne 0 -or (Test-Path -LiteralPath $installed)) {
        throw 'The installer could not be removed cleanly'
    }
}
Write-Host 'Final portable and NSIS installer checks passed.'
