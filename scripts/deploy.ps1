# Offline deployment entry point for an existing Windows device manager.
# Use a trusted installer and a read-only, IT-controlled copy of the exported bundle.
[CmdletBinding()]
param(
    [Parameter(Mandatory=$true)][string]$Bundle,
    [Parameter(Mandatory=$true)][ValidateSet('x64','arm64')][string]$Arch,
    [ValidateSet('user','machine')][string]$Scope = 'user',
    [ValidateNotNullOrEmpty()][string]$Installer,
    [ValidateNotNullOrEmpty()][string]$Log,
    [switch]$ValidateOnly
)
$ErrorActionPreference = 'Stop'
try {
    $root = (Get-Item -LiteralPath $Bundle).FullName
    $sums = @(Get-Content -LiteralPath (Join-Path $root 'SHA256SUMS.txt') -Encoding UTF8)
    $msix = 'ChatGPT-' + $Arch.ToLowerInvariant() + '.msix'
    foreach ($name in @($msix, 'ChatGPT-License.xml')) {
        $pattern = '^([0-9a-f]{64})  ' + [regex]::Escape($name) + '$'
        $rows = @($sums | Where-Object { $_ -match $pattern })
        if ($rows.Count -ne 1) { throw "Expected one checksum for $name" }
        $hash = (Get-FileHash -LiteralPath (Join-Path $root $name) -Algorithm SHA256).Hash
        if ($hash -ne $rows[0].Substring(0,64)) { throw "Corrupted file: $name" }
    }
    if ($ValidateOnly) {
        Write-Output '{"exit_code":0,"status":"checksums_verified"}'
        exit 0
    }
    # Windows PowerShell can bind parameters before $PSScriptRoot is available.
    # A checksum-only job needs neither an installer nor a user profile.
    if (!$PSBoundParameters.ContainsKey('Installer')) {
        $Installer = Join-Path $PSScriptRoot 'chatgpt-installer.exe'
    }
    if (!$PSBoundParameters.ContainsKey('Log')) {
        if ([string]::IsNullOrWhiteSpace($env:LOCALAPPDATA)) {
            throw 'LOCALAPPDATA is unavailable. Supply an explicit -Log path.'
        }
        $Log = Join-Path $env:LOCALAPPDATA 'chatgpt-deploy.jsonl'
    }
    $exe = (Get-Item -LiteralPath $Installer).FullName
    $package = Join-Path $root $msix
    $logPath = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Log)
    $stdout = [IO.Path]::GetTempFileName()
    try {
        $options = @('--install','--silent','--json','--no-update-check',
            ('--scope=' + $Scope.ToLowerInvariant()), ('"--local-msix=' + $package + '"'), ('"--log-file=' + $logPath + '"'))
        $proc = Start-Process -FilePath $exe -ArgumentList $options -RedirectStandardOutput $stdout -Wait -PassThru
        $output = Get-Content -LiteralPath $stdout -Raw -Encoding UTF8
        $result = $output | ConvertFrom-Json
        if ($null -eq $result.exit_code -or $result.exit_code -ne $proc.ExitCode) { throw 'Missing or inconsistent CLI exit status' }
        Write-Output $output.Trim()
        exit $proc.ExitCode
    } finally {
        Remove-Item -LiteralPath $stdout -ErrorAction SilentlyContinue
    }
} catch {
    [Console]::Error.WriteLine($_.Exception.Message)
    Write-Output '{"exit_code":1,"error":{"code":"DEPLOY_SCRIPT"}}'
    exit 1
}
