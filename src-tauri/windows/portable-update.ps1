# Embedded at build time. Paths are passed as values, never interpolated into code.
$ErrorActionPreference = 'Stop'
$old = $env:CG_UPDATE_OLD
$new = $env:CG_UPDATE_NEW
function Assert-Signed([string]$path) {
    $signature = Get-AuthenticodeSignature -LiteralPath $path
    if ($signature.Status -ne 'Valid' -or !$signature.SignerCertificate) { throw 'Invalid signature' }
    return $signature.SignerCertificate.Thumbprint
}
function Assert-Update {
    if ((Assert-Signed $old) -ne (Assert-Signed $new)) { throw 'Signer mismatch' }
    if ((Get-FileHash -LiteralPath $new -Algorithm SHA256).Hash -ne $env:CG_UPDATE_HASH) { throw 'Hash mismatch' }
    $info = (Get-Item -LiteralPath $new).VersionInfo
    $current = (Get-Item -LiteralPath $old).VersionInfo
    if (!$current.ProductName -or $info.ProductName -ne $current.ProductName) { throw 'Product mismatch' }
    if ($info.FileVersion -notin @($env:CG_UPDATE_VERSION, ($env:CG_UPDATE_VERSION + '.0'))) { throw 'Version mismatch' }
}
if (!$new) { Assert-Signed $old | Out-Null; exit 0 }
Assert-Update
if ($env:CG_UPDATE_APPLY -ne 'yes') { exit 0 }
$previous = Join-Path (Split-Path -Parent $new) 'previous.exe'
$parentApp = Get-Process -Id ([int]$env:CG_UPDATE_PID) -ErrorAction SilentlyContinue
if ($parentApp -and !$parentApp.WaitForExit(30000)) { throw 'Installer is still running' }
Assert-Update
[IO.File]::Replace($new, $old, $previous)
try {
    if ((Get-FileHash -LiteralPath $old -Algorithm SHA256).Hash -ne $env:CG_UPDATE_HASH) { throw 'Unexpected replacement' }
    $next = Start-Process -FilePath $old -PassThru
    if ($next.WaitForExit(6000) -and $next.ExitCode -ne 0) { throw 'Startup failed' }
} catch {
    [IO.File]::Replace($previous, $old, $new)
    Start-Process -FilePath $old
    throw
}
