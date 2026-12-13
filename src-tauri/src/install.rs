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
use crate::i18n::{current_lang, Lang};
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

/// 为当前用户注册应用包（一般不需要管理员权限）。
/// 返回的错误已经过 from_deploy_output 映射，可直接展示。
#[cfg(windows)]
pub fn install_for_user(msix: &Path, force_shutdown: bool, version: &str) -> Result<(), AppError> {
    let shutdown_option = if force_shutdown {
        " -ForceTargetApplicationShutdown"
    } else {
        ""
    };
    // 路径用通配符安全引用：Add-AppxPackage -Path 会解释 [ ] 为通配符
    let script = format!(
        r#"$ErrorActionPreference = 'Stop'
        Add-AppxPackage -Path {}{shutdown_option}
        Get-AppxPackage -Name '{EXPECTED_IDENTITY}' | Where-Object {{ $_.PackageFamilyName -eq '{PACKAGE_FAMILY}' }} | ForEach-Object {{ Write-Output $_.Version }}"#,
        ps::quote_literal(&msix.to_string_lossy())
    );
    let out = ps::run(&script)?;
    if !out.status.success() {
        let text = String::from_utf8_lossy(&out.stderr).to_string()
            + &String::from_utf8_lossy(&out.stdout);
        return Err(AppError::from_deploy_output(&text));
    }
    let reported = String::from_utf8_lossy(&out.stdout);
    if !reported
        .lines()
        .any(|v| cmp_versions(v, version) == Some(std::cmp::Ordering::Equal))
    {
        return Err(AppError::new(
            "INSTALL_UNCONFIRMED",
            pick(
                "无法确认安装后的应用版本",
                "Could not confirm the installed app version",
            ),
            pick(
                "已保留安装包，请返回首页检查本机版本。",
                "The package was kept. Check the installed version on the home screen.",
            ),
        ));
    }
    Ok(())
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

/// 整机预置（同账号管理员模式：当前用户注册已成功时，预置失败只返回警告文本，不中断主流程）。
#[cfg(windows)]
pub fn provision_all_users(msix: &Path, license: &Path) -> Vec<String> {
    let lang = current_lang();
    let mut warnings = Vec::new();
    let script = format!(
        "Add-AppxProvisionedPackage -Online -PackagePath {} -LicensePath {} -ErrorAction Stop",
        ps::quote_literal(&msix.to_string_lossy()),
        ps::quote_literal(&license.to_string_lossy())
    );
    match ps::run(&script) {
        Ok(o) if o.status.success() => {}
        Ok(o) => {
            let snip = ps::snippet(&o, 200);
            warnings.push(match lang {
                Lang::Zh => format!("整机预置未成功（不影响当前用户使用）：{snip}"),
                Lang::En => format!(
                    "Machine-wide provisioning skipped (current user install succeeded): {snip}"
                ),
            });
        }
        Err(e) => warnings.push(match lang {
            Lang::Zh => format!("整机预置跳过：{e}"),
            Lang::En => format!("Machine-wide provisioning skipped: {e}"),
        }),
    }
    warnings
}

#[cfg(not(windows))]
pub fn install_for_user(
    _msix: &Path,
    _force_shutdown: bool,
    _version: &str,
) -> Result<(), AppError> {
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

#[cfg(not(windows))]
pub fn provision_all_users(_msix: &Path, _license: &Path) -> Vec<String> {
    vec![pick(
        "预置仅支持 Windows",
        "Provisioning is only supported on Windows",
    )
    .to_string()]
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
pub fn uninstall_package(app: &AppHandle, remove_data: bool) -> Result<Vec<String>, AppError> {
    #[cfg(not(windows))]
    {
        let _ = (app, remove_data);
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
        if remove_data {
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
        }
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
    cmp_versions(ver, "0.0.0")?;
    Some(ver.to_string())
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
/// - `Some(Some(ver))`：明确检测到当前用户已安装 `ver`；
/// - `Some(None)`：注册表仓库可读且非空，明确未安装；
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

#[cfg(any(windows, test))]
fn unknown_registration() -> AppError {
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

#[cfg(windows)]
pub fn installed_app_version() -> Result<Option<String>, AppError> {
    if let Some(found) = installed_version_from_registry() {
        return Ok(found);
    }
    let out = ps::run(&format!(r#"
        $ErrorActionPreference = 'Stop'
        $pkg = Get-AppxPackage -Name '{EXPECTED_IDENTITY}' | Where-Object {{ $_.PackageFamilyName -eq '{PACKAGE_FAMILY}' }} | Sort-Object Version -Descending | Select-Object -First 1
        if ($pkg) {{ Write-Output $pkg.PackageFullName }} else {{ Write-Output 'ABSENT' }}
    "#)).map_err(|_| unknown_registration())?;
    registration_result(out.status.success(), &out.stdout)
}

#[cfg(not(windows))]
pub fn installed_app_version() -> Result<Option<String>, AppError> {
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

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
