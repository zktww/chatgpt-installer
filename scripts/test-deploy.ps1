# Use dummy files only. A real deployment would also require valid MSIX signatures.
$ErrorActionPreference = 'Stop'
$dir = Join-Path ([IO.Path]::GetTempPath()) ('offline kit ' + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $dir
$originalProfileDir = $env:LOCALAPPDATA
try {
    $script = Join-Path $dir 'deploy.ps1'
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'deploy.ps1') -Destination $script
    $sums = foreach ($name in @('ChatGPT-arm64.msix','ChatGPT-License.xml')) {
        $file = Join-Path $dir $name
        [IO.File]::WriteAllText($file, 'fixture')
        (Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash.ToLowerInvariant() + '  ' + $name
    }
    $sums | Set-Content -LiteralPath (Join-Path $dir 'SHA256SUMS.txt') -Encoding ASCII
    $engine = (Get-Process -Id $PID).Path
    # No installer, user profile or working-directory dependency for -ValidateOnly.
    $env:LOCALAPPDATA = $null
    # Expected child process errors are asserted using the exit code and JSON.
    $ErrorActionPreference = 'Continue'
    $output = & $engine -NoProfile -NonInteractive -File $script -Bundle $dir -Arch arm64 -ValidateOnly
    if ($LASTEXITCODE -ne 0 -or ($output | ConvertFrom-Json).status -ne 'checksums_verified') { throw 'Valid manifest rejected' }
    $output = & $engine -NoProfile -NonInteractive -File $script -Bundle $dir -Arch x64 -ValidateOnly 2>$null
    if ($LASTEXITCODE -ne 1 -or ($output | ConvertFrom-Json).error.code -ne 'DEPLOY_SCRIPT') { throw 'Wrong architecture accepted' }
    $output = & $engine -NoProfile -NonInteractive -File $script -Bundle $dir -Arch arm64 -Log (Join-Path $dir 'audit.jsonl') 2>$null
    if ($LASTEXITCODE -ne 1 -or ($output | ConvertFrom-Json).error.code -ne 'DEPLOY_SCRIPT') { throw 'Missing installer did not yield JSON failure' }
    Write-Host 'Valid bundle accepted, checking that a changed license is rejected.'
    [IO.File]::AppendAllText((Join-Path $dir 'ChatGPT-License.xml'), 'changed')
    $output = & $engine -NoProfile -NonInteractive -File $script -Bundle $dir -Arch arm64 -ValidateOnly 2>$null
    if ($LASTEXITCODE -ne 1 -or ($output | ConvertFrom-Json).error.code -ne 'DEPLOY_SCRIPT') { throw 'Changed file accepted' }
    $ErrorActionPreference = 'Stop'
    foreach ($path in @('scripts/windows-smoke.ps1','scripts/windows-final.ps1','src-tauri/windows/portable-update.ps1')) {
        $file = Join-Path (Split-Path -Parent $PSScriptRoot) $path
        [void][scriptblock]::Create((Get-Content -LiteralPath $file -Raw))
    }
    Write-Host 'Offline manifest tests and PowerShell parsing passed.'
    exit 0
} finally {
    $env:LOCALAPPDATA = $originalProfileDir
    Remove-Item -LiteralPath $dir -Recurse -ErrorAction SilentlyContinue
}
