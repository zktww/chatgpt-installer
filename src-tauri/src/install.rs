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
use crate::download::download_small_file;
use crate::errors::AppError;
use crate::i18n::{current_lang, pick, Lang};
#[cfg(windows)]
use crate::ps;

/// 离线授权文件名（整机预置用，放在安装包同目录，安装成功后清理）。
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

/// 确保离线授权文件存在（整机预置需要）；若本地 `.msix` 同目录已有同名或 `ChatGPT-License.xml` 则优先复用。
pub fn ensure_license(app: &AppHandle, dir: &Path) -> Result<PathBuf, AppError> {
    let lic = dir.join(LICENSE_FILE);
    if !lic.exists() {
        emit_stage(
            app,
            0,
            pick("正在获取离线授权文件…", "Fetching offline license file…"),
        );
        download_small_file(LICENSE_URL, &lic)?;
    }
    Ok(lic)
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

/// 开启系统应用旁加载策略（需要管理员权限）：
/// 写入 `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\AppModelUnlock\AllowAllTrustedApps = 1`；
/// 若本机策略项 `HKLM\SOFTWARE\Policies\Microsoft\Windows\Appx\AllowAllTrustedApps` 显式设为 `0`，一并改为 `1`。
#[cfg(windows)]
pub fn enable_sideloading() -> Result<(), AppError> {
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_WRITE};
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

    if let Ok(policy_key) = hklm.open_subkey_with_flags(
        "SOFTWARE\\Policies\\Microsoft\\Windows\\Appx",
        KEY_READ | KEY_WRITE,
    ) {
        if policy_key.get_value::<u32, _>("AllowAllTrustedApps").ok() == Some(0) {
            let _ = policy_key.set_value("AllowAllTrustedApps", &1u32);
        }
    }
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
        if !sc_ok {
            if let Ok(k) = hklm.open_subkey_with_flags(&key_path, KEY_READ | KEY_WRITE) {
                let _ = k.set_value("Start", &3u32);
            }
        }
        restored.push(svc);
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
pub fn install_for_user(msix: &Path, force_shutdown: bool) -> Result<(), AppError> {
    let shutdown_option = if force_shutdown {
        " -ForceTargetApplicationShutdown"
    } else {
        ""
    };
    // 路径用通配符安全引用：Add-AppxPackage -Path 会解释 [ ] 为通配符
    let script = format!(
        "Add-AppxPackage -Path {}{shutdown_option}",
        ps::quote_literal(&msix.to_string_lossy())
    );
    let out = ps::run(&script)?;
    if !out.status.success() {
        let text = String::from_utf8_lossy(&out.stderr).to_string()
            + &String::from_utf8_lossy(&out.stdout);
        return Err(AppError::from_deploy_output(&text));
    }
    Ok(())
}

/// 严格整机预置（用于跨账号管理员提权安装：必须成功为整机所有用户预置包，否则返回结构化错误）。
#[cfg(windows)]
pub fn provision_all_users_strict(msix: &Path, license: &Path) -> Result<(), AppError> {
    let script = format!(
        "Add-AppxProvisionedPackage -Online -PackagePath {} -LicensePath {}",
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
        "Add-AppxProvisionedPackage -Online -PackagePath {} -LicensePath {}",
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
pub fn install_for_user(_msix: &Path, _force_shutdown: bool) -> Result<(), AppError> {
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

/// 卸载：结束进程 → 移除所有用户包 → 取消预置 → 清理服务与残留。
/// 各步骤尽力而为，失败只记录警告不中断整体流程。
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
        let lang = current_lang();
        let mut warnings = Vec::new();
        let steps: Vec<(&str, &str)> = vec![
            (
                pick("正在结束残留进程…", "Stopping running processes…"),
                "Get-Process -Name 'ChatGPT','codex' -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue",
            ),
            (
                pick("正在移除所有用户的应用包…", "Removing app package for all users…"),
                "Get-AppxPackage -Name 'OpenAI.Codex' -AllUsers | Remove-AppxPackage -AllUsers",
            ),
            (
                pick("正在取消整机预置…", "Removing machine-wide provisioned package…"),
                "$p = Get-AppxProvisionedPackage -Online | Where-Object { $_.PackageName -like 'OpenAI.Codex*' }; if ($p) { Remove-AppxProvisionedPackage -Online -PackageName $p.PackageName }",
            ),
            (
                pick("正在清理残留服务…", "Cleaning up sandbox service…"),
                "sc.exe delete 'CodexSandboxService.OpenAI.Codex' | Out-Null",
            ),
        ];
        let mut stage = 1u8;
        for (text, script) in steps {
            let _ = app.emit(
                "uninstall-progress",
                InstallStage {
                    stage,
                    text: text.to_string(),
                    skipped: false,
                },
            );
            match ps::run(script) {
                Ok(o) if o.status.success() => {}
                Ok(o) => warnings.push(format!("{text}: {}", ps::snippet(&o, 160))),
                Err(e) => warnings.push(format!("{text}: {e}")),
            }
            stage += 1;
        }
        if remove_data {
            let _ = app.emit(
                "uninstall-progress",
                InstallStage {
                    stage,
                    text: pick("正在清理用户数据…", "Cleaning up local user data…").into(),
                    skipped: false,
                },
            );
            // 跨用户提权时清理原用户的数据，而非提权用的管理员账号的 $env:LOCALAPPDATA
            let base_ps: String = match crate::cmds::data_dir_override(app) {
                Some(d) => {
                    // 字面引用目录（防 [ ] 通配），但保留末尾有意的 *（匹配版本号后缀）
                    let mut s = String::from("\"");
                    for c in d.to_string_lossy().chars() {
                        if matches!(c, '"' | '`' | '$' | '[' | ']') {
                            s.push('`');
                        }
                        s.push(c);
                    }
                    s.push('"');
                    s
                }
                None => "\"$env:LOCALAPPDATA\"".to_string(),
            };
            let script = format!(
                "Remove-Item -Recurse -Force {}\\Packages\\OpenAI.Codex_* -ErrorAction SilentlyContinue; Remove-Item -Recurse -Force {}\\OpenAI -ErrorAction SilentlyContinue",
                base_ps, base_ps
            );
            if let Err(e) = ps::run(&script) {
                warnings.push(match lang {
                    Lang::Zh => format!("清理用户数据：{e}"),
                    Lang::En => format!("Clean user data: {e}"),
                });
            }
        }
        Ok(warnings)
    }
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
    for key_name in pkgs.enum_keys().flatten() {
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

/// 本机已安装的 ChatGPT 版本；优先毫秒级读取 AppModel 注册表，异常时回退 PowerShell。
#[cfg(windows)]
pub fn installed_app_version() -> Option<String> {
    if let Some(found) = installed_version_from_registry() {
        return found;
    }
    let out =
        ps::run("(Get-AppxPackage -Name 'OpenAI.Codex' | Select-Object -First 1).Version").ok()?;
    if !out.status.success() {
        return None;
    }
    let v = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if v.is_empty() {
        None
    } else {
        Some(v)
    }
}

#[cfg(not(windows))]
pub fn installed_app_version() -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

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
