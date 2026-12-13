# Fixtures only. Never launch, install or query a real app.
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'windows-readiness.ps1')
Initialize-ReadinessProbe

$family = 'OpenAI.Codex_2p2nqsd0c76g0'
$full = 'OpenAI.Codex_26.12.3.0_arm64__2p2nqsd0c76g0'
$package = [pscustomobject]@{
    PackageFamilyName = $family
    PackageFullName = $full
    InstallLocation = 'private-path'
}
$wrong = [pscustomobject]@{
    PackageFamilyName = 'OpenAI.Codex_other'
    PackageFullName = 'OpenAI.Codex_26.12.3.0_arm64__other'
}

function Get-AppxPackage {
    [CmdletBinding()]
    param([string]$Name)
    if ($Name -ne 'OpenAI.Codex') { throw 'Expected an exact package lookup' }
    if ($case -eq 'denied') { throw 'private-user' }
    $wrong
    if ($case -eq 'absent') { return }
    if ($case -eq 'bad-name') {
        [pscustomobject]@{PackageFamilyName = $family; PackageFullName = 'private-path'}
        return
    }
    if ($case -eq 'x64') {
        [pscustomobject]@{PackageFamilyName = $family; PackageFullName = $full.Replace('arm64','x64')}
        return
    }
    if ($case -eq 'ambiguous') { $package }
    $package
}

function Get-SessionSignals([string]$PackageFullName) {
    if ($case -eq 'inaccessible') { throw 'private-process' }
    if ($case -ne 'x64' -and $PackageFullName -ne $full) { throw 'Wrong package probe' }
    [pscustomobject]@{
        Found = $case -in @('window','background','uncertain-window','x64')
        Visible = $case -in @('window','x64')
        Uncertain = $case -in @('uncertain-window','unknown')
        MainWindowTitle = 'private-title'
    }
}

foreach ($case in @('denied','absent','ambiguous','bad-name','unknown','inaccessible',
                    'closed','background','uncertain-window','window','x64')) {
    $raw = Get-ChatGPTReadiness '26.12.3.0' 'ARM64' | ConvertTo-Json -Compress
    if ($raw -match 'private-|MainWindowTitle|InstallLocation') { throw "Private data leaked in $case" }
    $r = $raw | ConvertFrom-Json
    if ($r.interaction -ne 'manual_check_required') { throw 'Automated checks cannot confirm usability' }
    if ($case -in @('denied','absent','ambiguous','bad-name')) {
        $expected = if ($case -eq 'absent') { 'not_detected' } else { 'unconfirmed' }
        if ($r.registration -ne $expected -or $r.version_check -ne 'unconfirmed' -or
            $r.session_process -ne 'not_checked') { throw "Wrong registration outcome for $case" }
        continue
    }
    if ($r.registration -ne 'detected' -or $r.package_family -ne $family -or $r.version_check -ne 'match') {
        throw "Invalid package result for $case"
    }
    $arch = if ($case -eq 'x64') { 'mismatch' } else { 'match' }
    if ($r.arch_check -ne $arch) { throw "Wrong architecture result for $case" }
    $process = if ($case -eq 'closed') { 'not_detected' }
        elseif ($case -in @('inaccessible','unknown')) { 'unconfirmed' }
        else { 'detected' }
    $window = if ($case -in @('window','x64')) { 'detected' }
        elseif ($case -in @('closed','background')) { 'not_detected' }
        else { 'unconfirmed' }
    if ($r.session_process -ne $process -or $r.visible_main_window -ne $window) {
        throw "Wrong launch evidence for $case"
    }
}
$case = 'window'
if ((Get-ChatGPTReadiness '26.12.4.0' 'arm64').version_check -ne 'mismatch') { throw 'Wrong version accepted' }
if ((Get-ChatGPTReadiness 'invalid' 'x64').registration -ne 'invalid_expectation') { throw 'Invalid version accepted' }
if ((Get-ChatGPTReadiness).arch_check -ne 'not_requested') { throw 'Missing architecture mistaken for a match' }
Write-Host 'Current-user Windows acceptance evidence checks passed.'
