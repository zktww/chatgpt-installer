# Read-only, current-user acceptance evidence. No launches or network requests.
param([string]$ExpectedVersion, [string]$ExpectedArch)

function Initialize-ReadinessProbe {
    if ('ChatGPTReadiness' -as [type]) { return }
    Add-Type -ErrorAction Stop -TypeDefinition @'
using System;
using System.Text;
using System.Runtime.InteropServices;

public static class ChatGPTReadiness {
    [DllImport("kernel32.dll")]
    private static extern IntPtr OpenProcess(uint access, bool inherit, int pid);
    [DllImport("kernel32.dll")]
    private static extern bool CloseHandle(IntPtr process);
    [DllImport("kernel32.dll", ExactSpelling = true, CharSet = CharSet.Unicode)]
    private static extern int GetPackageFullName(IntPtr process, ref uint size, StringBuilder name);
    [DllImport("user32.dll")]
    public static extern bool IsWindowVisible(IntPtr window);

    public static bool Matches(int pid, string expected) {
        IntPtr handle = OpenProcess(0x1000, false, pid); // PROCESS_QUERY_LIMITED_INFORMATION
        if (handle == IntPtr.Zero) throw new InvalidOperationException();
        try {
            uint size = 256;
            var name = new StringBuilder((int)size);
            int result = GetPackageFullName(handle, ref size, name);
            if (result == 15700) return false; // APPMODEL_ERROR_NO_PACKAGE
            if (result != 0) throw new InvalidOperationException();
            return String.Equals(name.ToString(), expected, StringComparison.OrdinalIgnoreCase);
        } finally {
            CloseHandle(handle);
        }
    }
}
'@
}

function Get-SessionSignals([string]$PackageFullName) {
    # Never infer identity from process name alone. Do not query paths or titles.
    $session = [Diagnostics.Process]::GetCurrentProcess().SessionId
    $found = $false
    $uncertain = $false
    $visible = $false
    foreach ($candidate in [Diagnostics.Process]::GetProcessesByName('ChatGPT')) {
        try {
            if ($candidate.SessionId -ne $session) { continue }
            Initialize-ReadinessProbe
            if (![ChatGPTReadiness]::Matches($candidate.Id, $PackageFullName)) { continue }
            $found = $true
            $window = $candidate.MainWindowHandle
            if ($window -ne [IntPtr]::Zero -and [ChatGPTReadiness]::IsWindowVisible($window)) {
                $visible = $true
            }
        } catch {
            # An inaccessible or exiting process is not evidence of absence.
            $uncertain = $true
        } finally {
            $candidate.Dispose()
        }
    }
    [pscustomobject]@{ Found = $found; Visible = $visible; Uncertain = $uncertain }
}

function Get-ChatGPTReadiness([string]$Version, [string]$Arch) {
    $ErrorActionPreference = 'Stop'
    $report = [ordered]@{
        observed_utc = [DateTime]::UtcNow.ToString('o')
        registration = 'unconfirmed'
        package_family = $null
        package_version = $null
        package_arch = $null
        version_check = 'not_requested'
        arch_check = 'not_requested'
        session_process = 'not_checked'
        visible_main_window = 'not_checked'
        interaction = 'manual_check_required'
    }
    if ($Version) { $report.version_check = 'unconfirmed' }
    if ($Arch) { $report.arch_check = 'unconfirmed' }
    if (($Version -and $Version -notmatch '^[0-9]+(\.[0-9]+){3}$') -or
        ($Arch -and $Arch -notin @('x64','arm64'))) {
        $report.registration = 'invalid_expectation'
        return [pscustomobject]$report
    }

    try {
        $packages = @(Get-AppxPackage -Name 'OpenAI.Codex' -ErrorAction Stop -WarningAction SilentlyContinue |
            Where-Object { $_.PackageFamilyName -eq 'OpenAI.Codex_2p2nqsd0c76g0' })
        if ($packages.Count -eq 0) {
            $report.registration = 'not_detected'
            return [pscustomobject]$report
        }
        # Multiple identities or malformed data cannot confirm a particular build.
        if ($packages.Count -ne 1 -or
            $packages[0].PackageFullName -notmatch '^OpenAI\.Codex_([0-9]+(?:\.[0-9]+){3})_(x64|arm64)__2p2nqsd0c76g0$') {
            return [pscustomobject]$report
        }
        $report.package_version = $Matches[1]
        $report.package_arch = $Matches[2].ToLowerInvariant()
        $report.package_family = 'OpenAI.Codex_2p2nqsd0c76g0'
        $report.registration = 'detected'
        if ($Version) {
            $report.version_check = if ($report.package_version -eq $Version) { 'match' } else { 'mismatch' }
        }
        if ($Arch) {
            $report.arch_check = if ($report.package_arch -eq $Arch) { 'match' } else { 'mismatch' }
        }
    } catch {
        return [pscustomobject]$report
    }

    $report.session_process = 'unconfirmed'
    $report.visible_main_window = 'unconfirmed'
    try {
        $signals = Get-SessionSignals $packages[0].PackageFullName
        if (!$signals.Uncertain) {
            $report.session_process = 'not_detected'
            $report.visible_main_window = 'not_detected'
        }
        if ($signals.Found) { $report.session_process = 'detected' }
        if ($signals.Found -and $signals.Visible) { $report.visible_main_window = 'detected' }
    } catch {
        # Keep the registration result even when process inspection is unavailable.
    }
    [pscustomobject]$report
}

if ($MyInvocation.InvocationName -ne '.') {
    Get-ChatGPTReadiness $ExpectedVersion $ExpectedArch | ConvertTo-Json -Compress
}
