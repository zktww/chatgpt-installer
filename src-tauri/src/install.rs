//! 安装 / 卸载：调用系统 PowerShell 的 AppX cmdlets。
//!
//! v1 采用社区验证过的可靠路线（Add-AppxPackage），进度以阶段事件呈现。
//! TODO(v2): 迁移到 PackageManager 原生 API，以获得真实百分比进度。
use std::path::{Path, PathBuf};

use serde::Serialize;
use tauri::{AppHandle, Emitter};

use crate::constants::LICENSE_URL;
#[cfg(any(windows, test))]
use crate::constants::{EXPECTED_IDENTITY, PACKAGE_FAMILY};
#[cfg(any(windows, test))]
use crate::download::cmp_versions;
use crate::download::download_license;
use crate::errors::AppError;
use crate::i18n::pick;
#[cfg(windows)]
use crate::ps;

/// 复用已有离线授权，绝不清理用户的文件。
pub const LICENSE_FILE: &str = "ChatGPT-License.xml";

#[derive(Debug, Clone, Serialize)]
pub struct InstallStage {
    /// 0=准备，1=为当前用户注册，2=为所有用户预置，3=完成
    pub stage: u8,
    pub text: String,
    /// 本阶段是否被跳过（例如普通权限下不做整机预置）
    pub skipped: bool,
}

pub fn emit_stage(app: &AppHandle, stage: u8, text: &str) {
    emit_stage_ex(app, stage, text, false);
}

pub fn emit_stage_ex(app: &AppHandle, stage: u8, text: &str, skipped: bool) {
    let _ = app.emit(
        "install-progress",
        InstallStage {
            stage,
            text: text.to_string(),
            skipped,
        },
    );
}

pub enum License {
    Existing(PathBuf),
    Downloaded(tempfile::TempPath),
}

impl License {
    pub fn path(&self) -> &Path {
        match self {
            Self::Existing(path) => path,
            Self::Downloaded(path) => path,
        }
    }
}

pub fn ensure_license(app: &AppHandle, dir: &Path) -> Result<License, AppError> {
    let lic = dir.join(LICENSE_FILE);
    if lic.is_file() {
        return Ok(License::Existing(lic));
    }
    emit_stage(
        app,
        0,
        pick("正在获取离线授权文件…", "Fetching offline license file…"),
    );
    let tmp = tempfile::Builder::new()
        .suffix(".xml")
        .tempfile_in(dir)
        .map_err(|e| {
            AppError::new(
                "IO_ERROR",
                pick("无法创建临时授权文件", "Could not create temporary license"),
                e.to_string(),
            )
        })?
        .into_temp_path();
    download_license(LICENSE_URL, &tmp)?;
    Ok(License::Downloaded(tmp))
}

/// ChatGPT 是否正在运行（安装前检查，避免无提示强关用户正在使用的窗口）。
/// 优先走原生 Win32 快照查询（约 1ms），失败时回退 PowerShell。
pub fn chatgpt_running() -> Option<bool> {
    if let Some(running) = crate::sys::is_chatgpt_running() {
        return Some(running);
    }
    crate::ps::text(
        r"@(Get-Process -ErrorAction SilentlyContinue | Where-Object { $_.Path -like '*\WindowsApps\OpenAI.Codex_*' }).Count",
    )
    .ok()?
    .parse::<u32>()
    .ok()
    .map(|count| count > 0)
}

/// Respect an explicit organization policy, including when the app is already elevated.
pub fn check_policy() -> Result<(), AppError> {
    if crate::env_check::inspect_appx_state().2 == Some(0) {
        return Err(AppError::new(
            "POLICY_BLOCKED",
            pick(
                "组织策略已禁用旁加载",
                "Sideloading is disabled by organization policy",
            ),
            pick(
                "请联系系统管理员。安装助手不会修改组策略。",
                "Contact your administrator. Group Policy will not be changed.",
            ),
        ));
    }
    Ok(())
}

#[cfg(windows)]
pub fn enable_sideloading() -> Result<(), AppError> {
    use winreg::enums::HKEY_LOCAL_MACHINE;
    check_policy()?;
    let hklm = winreg::RegKey::predef(HKEY_LOCAL_MACHINE);
    let (unlock_key, _) = hklm
        .create_subkey("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\AppModelUnlock")
        .map_err(|e| {
            AppError::new(
                "UNLOCK_FAILED",
                pick(
                    "无法打开旁加载注册表项",
                    "Unable to open sideloading registry key",
                ),
                e.to_string(),
            )
        })?;
    unlock_key
        .set_value("AllowAllTrustedApps", &1u32)
        .map_err(|e| {
            AppError::new(
                "UNLOCK_FAILED",
                pick("无法写入旁加载策略", "Unable to write sideloading policy"),
                e.to_string(),
            )
        })?;

    Ok(())
}

#[cfg(not(windows))]
pub fn enable_sideloading() -> Result<(), AppError> {
    Err(AppError::new(
        "UNSUPPORTED_OS",
        pick("仅支持 Windows", "Supported on Windows only"),
        "",
    ))
}

/// 管理员权限下自动恢复被优化工具禁用的关键部署服务（`AppXSvc` / `ClipSVC` -> 手动按需启动）。
/// 返回本次实际恢复的服务名列表，供诊断日志记录。
#[cfg(windows)]
pub fn ensure_appx_services_ready() -> Vec<&'static str> {
    use std::os::windows::process::CommandExt;
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_WRITE};

    let hklm = winreg::RegKey::predef(HKEY_LOCAL_MACHINE);
    let mut restored = Vec::new();
    for svc in ["AppXSvc", "ClipSVC"] {
        let key_path = format!("SYSTEM\\CurrentControlSet\\Services\\{svc}");
        let is_disabled = hklm
            .open_subkey_with_flags(&key_path, KEY_READ)
            .ok()
            .and_then(|k| k.get_value::<u32, _>("Start").ok())
            == Some(4);
        if !is_disabled {
            continue;
        }
        let sc_ok = std::process::Command::new("sc.exe")
            .args(["config", svc, "start=", "demand"])
            .creation_flags(ps::NO_WINDOW)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        if sc_ok
            || hklm
                .open_subkey_with_flags(&key_path, KEY_READ | KEY_WRITE)
                .and_then(|k| k.set_value("Start", &3u32))
                .is_ok()
        {
            restored.push(svc);
        }
    }
    restored
}

#[cfg(not(windows))]
pub fn ensure_appx_services_ready() -> Vec<&'static str> {
    Vec::new()
}

/// Guarded upgrades recheck registration inside the same PowerShell process
/// that would perform the update. Never turn an uninstall during download into a reinstall.
#[cfg(any(windows, test))]
fn registration_script(
    msix: &Path,
    force_shutdown: bool,
    version: &str,
    update_only: bool,
) -> String {
    let shutdown_option = if force_shutdown {
        " -ForceTargetApplicationShutdown"
    } else {
        ""
    };
    let query = format!(
        "Get-AppxPackage -Name '{EXPECTED_IDENTITY}' | Where-Object {{ $_.PackageFamilyName -eq '{PACKAGE_FAMILY}' }} | Sort-Object {{ [version]$_.Version }} -Descending | Select-Object -First 1"
    );
    let guard = if update_only {
        format!(
            r#"$current = {query}
            if (!$current -or !$current.Version) {{ Write-Output 'REGISTRATION_CHANGED'; exit 0 }}
            $target = [version]{}
            if ([version]$current.Version -eq $target) {{ Write-Output 'CURRENT'; exit 0 }}
            if ([version]$current.Version -gt $target) {{ Write-Output 'NEWER'; exit 0 }}"#,
            crate::ps::quote_single(version),
        )
    } else {
        String::new()
    };
    format!(
        r#"$ErrorActionPreference = 'Stop'
        {guard}
        Add-AppxPackage -Path {}{shutdown_option}
        $registered = {query}
        if ($registered) {{ Write-Output $registered.Version }}"#,
        crate::ps::quote_literal(&msix.to_string_lossy())
    )
}

pub(crate) fn registration_changed() -> AppError {
    AppError::new(
        "REGISTRATION_CHANGED",
        pick(
            "当前账户已不再注册此应用",
            "The app is no longer registered for this account",
        ),
        pick(
            "已停止自动更新，安装包已保留。",
            "Automatic update stopped. The package was kept.",
        ),
    )
}

#[cfg(any(windows, test))]
fn registration_status(reported: &str, version: &str, update_only: bool) -> Result<bool, AppError> {
    match reported.trim() {
        "REGISTRATION_CHANGED" if update_only => return Err(registration_changed()),
        "CURRENT" if update_only => return Ok(true),
        "NEWER" if update_only => return Err(AppError::from_deploy_output("0x80073D06")),
        text if crate::verify::valid_package_version(text)
            && cmp_versions(text, version) == Some(std::cmp::Ordering::Equal) =>
        {
            return Ok(false)
        }
        _ => {}
    }
    Err(AppError::new(
        "INSTALL_UNCONFIRMED",
        pick(
            "无法确认安装后的应用版本",
            "Could not confirm the installed app version",
        ),
        pick(
            "已保留安装包，请返回首页检查本机版本。",
            "The package was kept. Check the installed version on the home screen.",
        ),
    ))
}

/// Returns true when the requested version was already registered.
#[cfg(windows)]
pub fn install_for_user(
    msix: &Path,
    force_shutdown: bool,
    version: &str,
    update_only: bool,
) -> Result<bool, AppError> {
    let out = ps::run(&registration_script(
        msix,
        force_shutdown,
        version,
        update_only,
    ))?;
    if !out.status.success() {
        let text = String::from_utf8_lossy(&out.stderr).to_string()
            + &String::from_utf8_lossy(&out.stdout);
        return Err(AppError::from_deploy_output(&text));
    }
    registration_status(&String::from_utf8_lossy(&out.stdout), version, update_only)
}

/// 严格整机预置（用于跨账号管理员提权安装：必须成功为整机所有用户预置包，否则返回结构化错误）。
#[cfg(windows)]
pub fn provision_all_users_strict(msix: &Path, license: &Path) -> Result<(), AppError> {
    let script = format!(
        "Add-AppxProvisionedPackage -Online -PackagePath {} -LicensePath {} -ErrorAction Stop",
        ps::quote_literal(&msix.to_string_lossy()),
        ps::quote_literal(&license.to_string_lossy())
    );
    let out = ps::run(&script)?;
    if !out.status.success() {
        let text = String::from_utf8_lossy(&out.stderr).to_string()
            + &String::from_utf8_lossy(&out.stdout);
        return Err(AppError::from_deploy_output(&text));
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn install_for_user(
    _msix: &Path,
    _force_shutdown: bool,
    _version: &str,
    _update_only: bool,
) -> Result<bool, AppError> {
    Err(AppError::new(
        "UNSUPPORTED_OS",
        pick(
            "安装仅支持 Windows",
            "Installation is only supported on Windows",
        ),
        "",
    ))
}

#[cfg(not(windows))]
pub fn provision_all_users_strict(_msix: &Path, _license: &Path) -> Result<(), AppError> {
    Err(AppError::new(
        "UNSUPPORTED_OS",
        pick(
            "预置仅支持 Windows",
            "Provisioning is only supported on Windows",
        ),
        "",
    ))
}

/// Restrict shutdown to the package's installation path. Never kill unrelated CLI sessions.
pub fn stop_package_processes() -> Result<(), AppError> {
    let result = crate::ps::run(
        r#"$ErrorActionPreference = 'Stop'
        Get-Process -ErrorAction SilentlyContinue |
        Where-Object { $_.Path -like '*\WindowsApps\OpenAI.Codex_*__2p2nqsd0c76g0\*' } |
        Stop-Process -Force"#,
    )?;
    if result.status.success() {
        Ok(())
    } else {
        Err(AppError::new(
            "STOP_FAILED",
            pick("无法关闭 ChatGPT", "Could not close ChatGPT"),
            crate::ps::snippet(&result, 200),
        ))
    }
}

/// Package removal and verification are mandatory. Residual cleanup is best effort.
pub fn uninstall_package(app: &AppHandle) -> Result<Vec<String>, AppError> {
    #[cfg(not(windows))]
    {
        let _ = app;
        Err(AppError::new(
            "UNSUPPORTED_OS",
            pick(
                "卸载仅支持 Windows",
                "Uninstallation is only supported on Windows",
            ),
            "",
        ))
    }
    #[cfg(windows)]
    {
        let progress = |stage, text: &str| {
            let _ = app.emit(
                "uninstall-progress",
                InstallStage {
                    stage,
                    text: text.into(),
                    skipped: false,
                },
            );
        };
        progress(1, pick("正在关闭 ChatGPT…", "Closing ChatGPT…"));
        stop_package_processes()?;
        progress(
            2,
            pick(
                "正在移除应用包并核对卸载结果…",
                "Removing and verifying app packages…",
            ),
        );
        let out = ps::run(
            r#"$ErrorActionPreference = 'Stop'
            function Get-ChatGPTInstalled {
                Get-AppxPackage -Name 'OpenAI.Codex' -AllUsers |
                    Where-Object { $_.PackageFamilyName -eq 'OpenAI.Codex_2p2nqsd0c76g0' }
            }
            function Get-ChatGPTProvisioned {
                Get-AppxProvisionedPackage -Online |
                    Where-Object { $_.PackageName -like 'OpenAI.Codex_*_2p2nqsd0c76g0' }
            }
            Get-ChatGPTInstalled | ForEach-Object { Remove-AppxPackage -AllUsers -Package $_.PackageFullName -ErrorAction Stop }
            Get-ChatGPTProvisioned | ForEach-Object { Remove-AppxProvisionedPackage -Online -PackageName $_.PackageName -ErrorAction Stop | Out-Null }
            if ((Get-ChatGPTInstalled) -or (Get-ChatGPTProvisioned)) { throw 'OpenAI.Codex still present' }
            Write-Output 'REMOVED'"#,
        )?;
        if !removal_confirmed(out.status.success(), &out.stdout) {
            return Err(AppError::new(
                "UNINSTALL_FAILED",
                pick(
                    "未能确认 ChatGPT 已完全卸载",
                    "Could not confirm complete removal of ChatGPT",
                ),
                ps::snippet(&out, 300),
            ));
        }
        let mut warnings = Vec::new();
        let mut cleanup = |stage, text: &str, script: &str| {
            progress(stage, text);
            match ps::run(script) {
                Ok(o) if o.status.success() => {}
                Ok(o) => warnings.push(format!("{text} {}", ps::snippet(&o, 180))),
                Err(e) => warnings.push(format!("{text} {e}")),
            }
        };
        cleanup(
            3,
            pick("清理残留服务", "Clean up sandbox service"),
            r#"$ErrorActionPreference = 'Stop'
            if (Get-Service -Name 'CodexSandboxService.OpenAI.Codex' -ErrorAction SilentlyContinue) {
                sc.exe delete 'CodexSandboxService.OpenAI.Codex'
                if ($LASTEXITCODE -ne 0) { exit 1 }
            }"#,
        );
        let root = crate::cmds::data_dir_override(app)
            .map(|p| ps::quote_single(&p.to_string_lossy()))
            .unwrap_or_else(|| "$env:LOCALAPPDATA".to_string());
        let script = format!(
            r#"$ErrorActionPreference = 'Stop'
            $path = Join-Path {root} 'Packages\{PACKAGE_FAMILY}'
            if (Test-Path -LiteralPath $path) {{ Remove-Item -LiteralPath $path -Recurse -Force }}
            if (Test-Path -LiteralPath $path) {{ throw 'App data still present' }}"#
        );
        cleanup(4, pick("清理本地应用数据", "Clean up app data"), &script);
        Ok(warnings)
    }
}

#[cfg(any(test, windows))]
fn removal_confirmed(success: bool, stdout: &[u8]) -> bool {
    success
        && String::from_utf8_lossy(stdout)
            .lines()
            .any(|line| line.trim() == "REMOVED")
}

/// 从 MSIX `PackageFullName`（形如 `OpenAI.Codex_26.1123.13983.0_x64__2p2nqsd0c76g0`）中提取版本号。
/// 同时校验包名与官方 PublisherId 后缀，防止同名无关测试包干扰。
#[cfg(any(windows, test))]
pub(crate) fn parse_chatgpt_package_full_name(full_name: &str) -> Option<String> {
    let publisher_id = PACKAGE_FAMILY
        .rsplit_once('_')
        .map(|(_, id)| id)
        .unwrap_or("2p2nqsd0c76g0");
    let parts: Vec<&str> = full_name.trim().split('_').collect();
    if parts.len() != 5 {
        return None;
    }
    if !parts[0].eq_ignore_ascii_case(EXPECTED_IDENTITY)
        || !parts[4].eq_ignore_ascii_case(publisher_id)
    {
        return None;
    }
    let ver = parts[1].trim();
    crate::verify::valid_package_version(ver).then(|| ver.to_string())
}

#[cfg(any(windows, test))]
fn pick_highest_package_version<I, S>(names: I) -> Option<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut best: Option<String> = None;
    for name in names {
        let Some(ver) = parse_chatgpt_package_full_name(name.as_ref()) else {
            continue;
        };
        let replace = match best.as_deref() {
            None => true,
            Some(cur) => matches!(cmp_versions(&ver, cur), Some(std::cmp::Ordering::Greater)),
        };
        if replace {
            best = Some(ver);
        }
    }
    best
}

/// 优先从当前用户 AppModel 注册表直读已安装版本（约 1ms，避免每次启动拉起 PowerShell 冷启动 1~2s）：
/// - `Some(Some(ver))`：发现版本 `ver` 的注册表记录；
/// - `Some(None)`：注册表仓库可读且非空，未发现记录；
/// - `None`：注册表项不可读或异常为空，交由调用方回退 PowerShell `Get-AppxPackage`。
#[cfg(windows)]
fn installed_version_from_registry() -> Option<Option<String>> {
    const REPO_PACKAGES_KEY: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages";
    let hkcu = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
    let pkgs = hkcu.open_subkey(REPO_PACKAGES_KEY).ok()?;
    let mut total_keys = 0usize;
    let mut matched = Vec::new();
    for entry in pkgs.enum_keys() {
        let key_name = entry.ok()?;
        total_keys += 1;
        if key_name
            .get(..EXPECTED_IDENTITY.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(EXPECTED_IDENTITY))
        {
            matched.push(key_name);
        }
    }
    if let Some(ver) = pick_highest_package_version(&matched) {
        return Some(Some(ver));
    }
    if total_keys > 0 {
        Some(None)
    } else {
        None
    }
}

/// The synchronous startup snapshot never waits for the CDN or spawns PowerShell.
/// A missing hint is not proof that the app is absent.
pub fn registered_version_hint() -> Option<String> {
    #[cfg(windows)]
    {
        installed_version_from_registry().flatten()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

pub(crate) fn unknown_registration() -> AppError {
    AppError::new(
        "REGISTRATION_UNKNOWN",
        pick(
            "暂时无法读取本机安装状态",
            "Could not read the local installation status",
        ),
        pick(
            "请在安装诊断中检查 Windows 部署组件。",
            "Check Windows deployment components in Diagnostics.",
        ),
    )
}

#[cfg(any(windows, test))]
fn registration_result(success: bool, stdout: &[u8]) -> Result<Option<String>, AppError> {
    let output = String::from_utf8_lossy(stdout);
    if !success {
        return Err(unknown_registration());
    }
    if output.trim() == "ABSENT" {
        return Ok(None);
    }
    parse_chatgpt_package_full_name(output.trim())
        .map(Some)
        .ok_or_else(unknown_registration)
}

pub fn installed_app_version() -> Result<Option<String>, AppError> {
    #[cfg(windows)]
    if let Some(found) = installed_version_from_registry() {
        return Ok(found);
    }
    confirmed_user_version()
}

#[cfg(windows)]
fn registration_query() -> String {
    format!(
        r#"
        $ErrorActionPreference = 'Stop'
        $pkg = Get-AppxPackage -Name '{EXPECTED_IDENTITY}' | Where-Object {{ $_.PackageFamilyName -eq '{PACKAGE_FAMILY}' }} | Sort-Object {{ [version]$_.Version }} -Descending | Select-Object -First 1
        if ($pkg) {{ Write-Output $pkg.PackageFullName }} else {{ Write-Output 'ABSENT' }}
    "#
    )
}

#[cfg(windows)]
fn parse_registration(out: std::process::Output) -> Result<Option<String>, AppError> {
    registration_result(out.status.success(), &out.stdout)
}

#[cfg(windows)]
pub(crate) fn confirmed_user_version() -> Result<Option<String>, AppError> {
    parse_registration(ps::run(&registration_query()).map_err(|_| unknown_registration())?)
}

/// Start PowerShell and load the AppX command while the package is verified.
/// A Store install or uninstall during verification must be visible to the query.
#[cfg(windows)]
pub(crate) fn verify_with_registration<T>(
    verify: impl FnOnce() -> Result<T, AppError>,
) -> Result<(T, Option<String>), AppError> {
    let query = registration_query();
    let script = format!(
        "$ErrorActionPreference = 'Stop'\nGet-Command Get-AppxPackage | Out-Null\n{}",
        gated_query(&query)
    );
    let (verified, output) = verify_and_signal(&script, verify)?;
    // Restricted PowerShell hosts may not support redirected console input.
    let version = match output {
        Some(out) if out.status.success() => parse_registration(out)?,
        _ => confirmed_user_version()?,
    };
    Ok((verified, version))
}

#[cfg(windows)]
fn gated_query(query: &str) -> String {
    format!("if ([Console]::ReadLine() -ne 'verified') {{ exit 1 }}\n{query}")
}

#[cfg(windows)]
fn verify_and_signal<T>(
    script: &str,
    verify: impl FnOnce() -> Result<T, AppError>,
) -> Result<(T, Option<std::process::Output>), AppError> {
    use std::io::Write;
    use std::process::Stdio;
    let child = ps::command(script)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let verified = verify();
    let output = child.ok().and_then(|mut child| {
        if let Some(mut input) = child.stdin.take() {
            if verified.is_ok() {
                let _ = input.write_all(b"verified\n");
            }
        }
        // EOF without the signal skips the query. Always reap the child.
        child.wait_with_output().ok()
    });
    Ok((verified?, output))
}

#[cfg(not(windows))]
pub(crate) fn confirmed_user_version() -> Result<Option<String>, AppError> {
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scheduled_updates_recheck_registration_before_applying_and_never_force_quit() {
        let file = Path::new(r"D:\My Files\ChatGPT.msix");
        let scheduled = registration_script(file, false, "2.0.0.0", true);
        let (before, after) = scheduled.split_once("Add-AppxPackage").unwrap();
        for expected in ["REGISTRATION_CHANGED", "CURRENT", "NEWER", PACKAGE_FAMILY] {
            assert!(before.contains(expected));
        }
        assert!(after.contains(PACKAGE_FAMILY));
        assert!(!scheduled.contains("ForceTargetApplicationShutdown"));
        let confirmed = registration_script(file, true, "2.0.0.0", true);
        assert!(confirmed.starts_with(before));
        assert!(confirmed.contains(" -ForceTargetApplicationShutdown"));
        let manual = registration_script(file, true, "2.0.0.0", false);
        assert!(manual.contains(" -ForceTargetApplicationShutdown"));
        assert!(!manual.contains("REGISTRATION_CHANGED"));
    }

    #[cfg(windows)]
    #[test]
    fn scheduled_powershell_guard_only_dispatches_for_an_older_registration() {
        // Substitute both AppX commands before running the script. No package
        // is read from or written to the machine under test.
        for force in [false, true] {
            let script = registration_script(Path::new("fixture.msix"), force, "2.0.0.0", true)
                .replace("Get-AppxPackage", "Get-FixturePackage")
                .replace("Add-AppxPackage", "Add-FixturePackage");
            assert!(!script.contains("AppxPackage"));
            for (before, after) in [
                ("", "REGISTRATION_CHANGED"),
                ("2.0.0.0", "CURRENT"),
                ("3.0.0.0", "NEWER"),
                ("1.0.0.0", "2.0.0.0"),
            ] {
                let fixture = format!(
                    r#"$script:Release = '{before}'
                function Get-FixturePackage([string]$Name) {{
                    if ($script:Release) {{
                        [pscustomobject]@{{PackageFamilyName='{PACKAGE_FAMILY}'; Version=$script:Release}}
                    }}
                }}
                function Add-FixturePackage([string]$Path, [switch]$ForceTargetApplicationShutdown) {{
                    if ($ForceTargetApplicationShutdown.IsPresent -ne ${force}) {{ throw 'Wrong close permission' }}
                    if ($script:Release -ne '1.0.0.0') {{ throw 'Unexpected deployment' }}
                    $script:Release = '2.0.0.0'
                }}
                {script}"#
                );
                let output = ps::run(&fixture).unwrap();
                assert!(output.status.success(), "{}", ps::snippet(&output, 200));
                assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), after);
            }
        }
    }

    #[test]
    fn registration_result_requires_an_exact_post_check_or_an_explicit_scheduler_outcome() {
        let status = |s| registration_status(s, "2.0.0.0", true);
        assert!(!status("2.0.0.0\r\n").unwrap());
        assert!(status("CURRENT").unwrap());
        assert_eq!(status("NEWER").unwrap_err().code, "0x80073D06");
        assert_eq!(
            status("REGISTRATION_CHANGED").unwrap_err().code,
            "REGISTRATION_CHANGED"
        );
        for output in ["", "2", "1.0.0.0", "CURRENT", "2.0.0.0\n3.0.0.0"] {
            assert_eq!(
                registration_status(output, "2.0.0.0", false)
                    .unwrap_err()
                    .code,
                "INSTALL_UNCONFIRMED"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn registration_observes_changes_during_verification_and_preserves_errors() {
        let dir = tempfile::tempdir().unwrap();
        let current = dir.path().join("registration.txt");
        let path = ps::quote_single(&current.to_string_lossy());
        let ready = dir.path().join("ready");
        let script = format!(
            "New-Item -ItemType File -Path {} | Out-Null\n{}",
            ps::quote_single(&ready.to_string_lossy()),
            gated_query(&format!("Get-Content -LiteralPath {path}"))
        );
        let package = "OpenAI.Codex_2.0.0.0_x64__2p2nqsd0c76g0";
        for (before, after, expected) in [
            ("ABSENT", package, Some("2.0.0.0")),
            (package, "ABSENT", None),
        ] {
            std::fs::write(&current, before).unwrap();
            let (_, output) = verify_and_signal(&script, || {
                // Wait for the child to start before simulating a Store change.
                let start = std::time::Instant::now();
                while !ready.exists() {
                    assert!(start.elapsed() < std::time::Duration::from_secs(10));
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                std::fs::write(&current, after).unwrap();
                Ok(())
            })
            .unwrap();
            std::fs::remove_file(&ready).unwrap();
            assert_eq!(
                parse_registration(output.unwrap()).unwrap().as_deref(),
                expected
            );
        }
        let error =
            verify_and_signal::<()>("exit 1", || Err(AppError::new("BAD_SIGNATURE", "", "")))
                .unwrap_err();
        assert_eq!(error.code, "BAD_SIGNATURE");
    }

    #[test]
    fn failed_or_empty_registration_probe_never_means_absent() {
        for (ok, text) in [
            (false, "ABSENT"),
            (true, ""),
            (true, "OpenAI.Codex_2.0.0.0_x64__unknown"),
        ] {
            assert_eq!(
                registration_result(ok, text.as_bytes()).unwrap_err().code,
                "REGISTRATION_UNKNOWN"
            );
        }
        assert_eq!(registration_result(true, b"ABSENT\r\n").unwrap(), None);
        assert_eq!(
            registration_result(true, b"OpenAI.Codex_2.0.0.0_x64__2p2nqsd0c76g0\r\n")
                .unwrap()
                .as_deref(),
            Some("2.0.0.0")
        );
    }

    #[test]
    fn removal_requires_success_and_a_positive_post_check() {
        assert!(!removal_confirmed(false, b"REMOVED"));
        assert!(!removal_confirmed(true, b""));
        assert!(removal_confirmed(true, b"REMOVED\r\n"));
    }

    #[test]
    fn parses_package_full_name_and_picks_latest() {
        assert_eq!(
            parse_chatgpt_package_full_name("OpenAI.Codex_26.1123.13983.0_x64__2p2nqsd0c76g0"),
            Some("26.1123.13983.0".to_string())
        );
        assert_eq!(
            parse_chatgpt_package_full_name("openai.codex_1.2025.301.0_arm64__2P2NQSD0C76G0"),
            Some("1.2025.301.0".to_string())
        );
        // 拒绝不同 PublisherId 或非官方包名
        assert_eq!(
            parse_chatgpt_package_full_name("OpenAI.Codex_26.1.0.0_x64__8wekyb3d8bbwe"),
            None
        );
        assert_eq!(
            parse_chatgpt_package_full_name(
                "Microsoft.WindowsCalculator_11.2405.2.0_x64__8wekyb3d8bbwe"
            ),
            None
        );
        assert_eq!(
            pick_highest_package_version([
                "Microsoft.ScreenSketch_11.2409.25.0_x64__8wekyb3d8bbwe",
                "OpenAI.Codex_1.2025.301.0_x64__2p2nqsd0c76g0",
                "OpenAI.Codex_26.1123.13983.0_x64__2p2nqsd0c76g0",
            ]),
            Some("26.1123.13983.0".to_string())
        );
    }
}
