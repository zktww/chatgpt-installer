//! Shared deployment path for the desktop wizard, silent CLI and scheduler.
use crate::cmds::{active_msix_target, is_cross_account_elevation, pkg_dir, push_log};
use crate::download;
use crate::errors::AppError;
use crate::i18n::pick;
use crate::install::{
    chatgpt_running, check_policy, emit_stage, emit_stage_ex, enable_sideloading,
    ensure_appx_services_ready, ensure_license, install_for_user, provision_all_users_strict,
    stop_package_processes, License, LICENSE_FILE,
};
use crate::sys::is_admin;
use crate::verify::verify_package as run_verify_package;
use std::path::{Path, PathBuf};
use tauri::AppHandle;

/// 安装成功后的文件清理策略：
/// 1. 用户外部选择的本地 `.msix` 文件：绝不删除或改动原目录文件；
/// 2. 在线下载包：始终清理临时 `.part`、`.segments.json` ；
///    若用户在设置中开启了「安装后保留安装包」（`keep_msix=true`），则保留完整 `.msix` 与 `.etag`。
fn cleanup_package_files(app: &AppHandle, msix: &Path, is_external_local: bool) {
    let keep = is_external_local || crate::settings::load_keep_msix(app);
    for path in cleanup_targets(msix, is_external_local, keep) {
        if let Err(e) = std::fs::remove_file(&path) {
            if e.kind() != std::io::ErrorKind::NotFound {
                push_log(
                    app,
                    &format!("[install] could not remove {}: {e}", path.display()),
                );
            }
        }
    }
}

fn cleanup_targets(msix: &Path, external: bool, keep: bool) -> Vec<PathBuf> {
    if external {
        return Vec::new();
    }
    let mut paths = vec![
        msix.with_extension("part"),
        msix.with_extension("part.etag"),
        download::segments_meta_path(msix),
    ];
    if !keep {
        paths.extend([
            msix.to_path_buf(),
            msix.with_extension("etag"),
            msix.with_extension("sha256"),
        ]);
    }
    paths
}

/// 安装成功后记录包 ETag 与版本，供“检查更新”对比云端。
fn record_install(app: &AppHandle, msix: &Path, is_external_local: bool, version: &str) {
    let etag = if is_external_local {
        None
    } else {
        std::fs::read_to_string(msix.with_extension("etag"))
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    crate::settings::save_install_record(app, etag.as_deref(), version);
    if !crate::autoupdate::is_running() {
        crate::maintenance::record(app, "install", "installed", Some(version), None);
    }
    push_log(
        app,
        &format!("[install] recorded version {} etag {:?}", version, etag),
    );
}

fn confirm_repair(allowed: bool) -> Result<(), AppError> {
    if !allowed {
        return Err(AppError::new("REPAIR_REQUIRED",
            pick("需要确认系统更改", "System changes require confirmation"),
            pick("允许按需恢复 AppXSvc 和 ClipSVC 服务，或开启本机受信任应用旁加载？不会更改组策略。",
                 "Allow restoring AppXSvc and ClipSVC or enabling local sideloading of trusted apps as needed? Group Policy will not be changed.")));
    }
    Ok(())
}

fn prepare_services(app: &AppHandle, allowed: bool) -> Result<(), AppError> {
    check_policy()?;
    if crate::env_check::has_disabled_appx_service() {
        confirm_repair(allowed)?;
        let restored = ensure_appx_services_ready();
        push_log(app, &format!("[install] restored services: {restored:?}"));
        if crate::env_check::has_disabled_appx_service() {
            return Err(AppError::new(
                "SERVICE_DISABLED",
                pick("部署服务仍被禁用", "Deployment service is still disabled"),
                "AppXSvc / ClipSVC",
            ));
        }
    }
    Ok(())
}

fn should_offer_sideload_repair(error: &AppError, gpo: Option<u32>, local: Option<u32>) -> bool {
    error.code == "0x80073CFF" && crate::env_check::sideloading_disabled_locally(gpo, local)
}

/// Share the same one-retry limit and consent checks for registration and provisioning.
fn deploy_with_repair<T>(
    app: &AppHandle,
    allow_repair: bool,
    deploy: impl FnMut() -> Result<T, AppError>,
) -> Result<T, AppError> {
    retry_after_repair(deploy, |error| {
        if error.code != "0x80073CFF" {
            return Ok(false);
        }
        let (_, _, gpo, local) = crate::env_check::inspect_appx_state();
        if !should_offer_sideload_repair(error, gpo, local) {
            return Ok(false);
        }
        if !is_admin() {
            return Err(AppError::need_elevation());
        }
        confirm_repair(allow_repair)?;
        enable_sideloading()?;
        push_log(
            app,
            "[install] enabled local sideloading after 0x80073CFF, retrying once",
        );
        Ok(true)
    })
}

fn retry_after_repair<T>(
    mut deploy: impl FnMut() -> Result<T, AppError>,
    repair: impl FnOnce(&AppError) -> Result<bool, AppError>,
) -> Result<T, AppError> {
    match deploy() {
        Err(error) if repair(&error)? => deploy(),
        result => result,
    }
}

fn register_package(
    app: &AppHandle,
    msix: &Path,
    version: &str,
    force_shutdown: bool,
    allow_repair: bool,
    update_only: bool,
) -> Result<bool, AppError> {
    emit_stage(
        app,
        1,
        pick(
            "正在为当前用户注册应用包…",
            "Registering app package for current user…",
        ),
    );
    let result = deploy_with_repair(app, allow_repair, || {
        install_for_user(msix, force_shutdown, version, update_only)
    });

    // 进程可能在检测后启动，捕获 0x80073D02 交由前端弹出确认弹窗
    if matches!(&result, Err(e) if !force_shutdown && e.code == "0x80073D02")
        && chatgpt_running() == Some(true)
    {
        return Err(AppError::chatgpt_running());
    }

    result
}

/// 解析整机预置用的离线授权文件路径：
/// 若本地 `.msix` 同目录已随附 `ChatGPT-License.xml`（完全离线部署场景），直接复用；
/// 否则下载到可写的 `pkg_dir(app)`（避免只读 U 盘/网络共享目录写入失败）。
fn resolve_provision_license(
    app: &AppHandle,
    msix: &Path,
    is_external_local: bool,
) -> Result<License, AppError> {
    if is_external_local {
        if let Some(parent) = msix.parent() {
            let sibling = parent.join(LICENSE_FILE);
            if sibling.is_file() {
                return Ok(License::Existing(sibling));
            }
        }
    }
    let dir = pkg_dir(app)?;
    ensure_license(app, &dir)
}

/// 已明确选择整机预置：
/// 将原用户目录中的 `.msix` 与离线授权文件安全暂存至 `%ProgramData%` 下的独立临时目录并二次验签，
/// 随后直接执行整机预置（`Add-AppxProvisionedPackage`），避免把应用错装到管理员个人账号名下或遭遇跨目录权限隔离。
fn provision_machine(
    app: &AppHandle,
    msix: &Path,
    is_external_local: bool,
    force_shutdown: bool,
    allow_repair: bool,
    expected: Option<&str>,
) -> Result<InstallResult, AppError> {
    let prog_data = std::env::var_os("ProgramData")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
    let stage_dir = tempfile::Builder::new()
        .prefix("chatgpt-stage-")
        .tempdir_in(prog_data)
        .map_err(|e| {
            AppError::new(
                "STAGE_FAILED",
                pick(
                    "无法创建公共安装暂存目录",
                    "Unable to create ProgramData staging folder",
                ),
                e.to_string(),
            )
        })?;
    emit_stage(
        app,
        0,
        pick(
            "正在将安装包准备至公共暂存目录…",
            "Staging package into shared provisioning folder…",
        ),
    );
    let staged_msix = stage_dir.path().join("ChatGPT.msix");
    std::fs::copy(msix, &staged_msix).map_err(|e| {
        AppError::new(
            "STAGE_FAILED",
            pick(
                "无法将安装包复制到暂存目录",
                "Unable to copy package to staging folder",
            ),
            e.to_string(),
        )
    })?;
    if !is_external_local && msix.with_extension("sha256").is_file() {
        std::fs::copy(
            msix.with_extension("sha256"),
            staged_msix.with_extension("sha256"),
        )
        .map_err(|e| {
            AppError::new(
                "STAGE_FAILED",
                pick(
                    "无法将校验记录复制到暂存目录",
                    "Unable to stage package checksum file",
                ),
                e.to_string(),
            )
        })?;
    }

    emit_stage(
        app,
        0,
        pick("正在核验暂存安装包签名…", "Verifying staged package…"),
    );
    // 对暂存副本执行完整四重验签，消除跨目录复制的 TOCTOU 风险
    let staged_info = run_verify_package(&staged_msix)?;
    verify_upgrade_target(&staged_info.version, expected)?;
    push_log(
        app,
        &format!(
            "[install] verified staged {} {} ({} bytes, external_local={})",
            staged_info.identity, staged_info.version, staged_info.size, is_external_local
        ),
    );

    if provisioned(&staged_info.version)? {
        return Ok(InstallResult {
            version: staged_info.version,
            already_current: true,
        });
    }
    require_idle(force_shutdown, false)?;
    let src_license = resolve_provision_license(app, msix, is_external_local)?;
    let staged_license = stage_dir.path().join(LICENSE_FILE);
    std::fs::copy(src_license.path(), &staged_license).map_err(|e| {
        AppError::new(
            "STAGE_FAILED",
            pick(
                "无法准备离线授权文件",
                "Unable to stage offline license file",
            ),
            e.to_string(),
        )
    })?;

    emit_stage_ex(
        app,
        1,
        pick(
            "整机预置：跳过个人账户注册",
            "Machine provisioning: skipped individual registration",
        ),
        true,
    );
    emit_stage(
        app,
        2,
        pick(
            "正在为整机所有用户预置安装…",
            "Provisioning package for all users on this PC…",
        ),
    );

    prepare_services(app, allow_repair)?;
    if force_shutdown {
        // The license request or repair may have taken long enough for another deployment.
        if provisioned(&staged_info.version)? {
            return Ok(InstallResult {
                version: staged_info.version,
                already_current: true,
            });
        }
        stop_package_processes()?;
    }
    deploy_with_repair(app, allow_repair, || {
        provision_all_users_strict(&staged_msix, &staged_license)
    })?;
    if !provisioned(&staged_info.version)? {
        return Err(AppError::new(
            "PROVISION_UNCONFIRMED",
            pick(
                "无法确认整机预置版本",
                "Could not confirm provisioned version",
            ),
            &staged_info.version,
        ));
    }
    Ok(InstallResult {
        version: staged_info.version,
        already_current: false,
    })
}

pub(crate) fn provisioned(expected: &str) -> Result<bool, AppError> {
    provisioning_state(provisioned_version()?, expected)
}

pub(crate) fn provisioned_version() -> Result<Option<String>, AppError> {
    let out = crate::ps::run(
        r#"$ErrorActionPreference='Stop'
        $packages = @(Get-AppxProvisionedPackage -Online | Where-Object { $_.PackageName -like 'OpenAI.Codex_*_2p2nqsd0c76g0' })
        if (!$packages.Count) { Write-Output 'ABSENT' }
        else { foreach ($pkg in $packages) { Write-Output ([string]$pkg.Version) } }"#,
    )?;
    parse_provisioning(out.status.success(), &String::from_utf8_lossy(&out.stdout))
}

pub(crate) fn provisioning_state(
    version: Option<String>,
    expected: &str,
) -> Result<bool, AppError> {
    let Some(version) = version else {
        return Ok(false);
    };
    match download::cmp_versions(&version, expected) {
        Some(std::cmp::Ordering::Greater) => Err(AppError::from_deploy_output("0x80073D06")),
        Some(order) => Ok(order.is_eq()),
        None => Err(crate::install::unknown_registration()),
    }
}

fn parse_provisioning(success: bool, output: &str) -> Result<Option<String>, AppError> {
    let unknown = || {
        AppError::new(
            "PROVISION_CHECK",
            pick("无法读取整机预置状态", "Cannot query provisioning"),
            pick(
                "已保留安装包，请检查 Windows 部署组件。",
                "The package was kept. Check Windows deployment components.",
            ),
        )
    };
    if !success || output.trim().is_empty() {
        return Err(unknown());
    }
    if output.trim() == "ABSENT" {
        return Ok(None);
    }
    let mut highest: Option<&str> = None;
    for version in output.trim().lines() {
        if !crate::verify::valid_package_version(version) {
            return Err(unknown());
        }
        if highest.is_none_or(|old| download::cmp_versions(version, old).is_some_and(|o| o.is_gt()))
        {
            highest = Some(version);
        }
    }
    Ok(highest.map(str::to_owned))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Default,
    User,
    Machine,
}

#[derive(Debug)]
pub struct InstallResult {
    pub version: String,
    pub already_current: bool,
}

#[derive(Clone, Copy)]
enum InstallIntent<'a> {
    Install,
    FirstInstall,
    Upgrade(&'a str),
    Scheduled(&'a str),
}

pub fn install_scoped(
    app: &AppHandle,
    force_shutdown: bool,
    allow_repair: bool,
    scope: Scope,
    expected_update: Option<&str>,
    first_install: bool,
) -> Result<InstallResult, AppError> {
    let intent = match expected_update {
        Some(version) => InstallIntent::Upgrade(version),
        None if first_install => InstallIntent::FirstInstall,
        None => InstallIntent::Install,
    };
    install(app, force_shutdown, allow_repair, scope, intent)
}

/// The scheduler can update a registered package only. It cannot install a newly
/// selected local file, repair system settings, force-close an app or provision.
pub fn install_scheduled(
    app: &AppHandle,
    expected_version: &str,
) -> Result<InstallResult, AppError> {
    install(
        app,
        false,
        false,
        Scope::User,
        InstallIntent::Scheduled(expected_version),
    )
}

fn require_idle(force_shutdown: bool, scheduled: bool) -> Result<(), AppError> {
    if !force_shutdown && chatgpt_running().unwrap_or(scheduled) {
        return Err(AppError::chatgpt_running());
    }
    Ok(())
}

pub(crate) fn verify_upgrade_target(package: &str, expected: Option<&str>) -> Result<(), AppError> {
    if expected
        .is_some_and(|v| download::cmp_versions(v, package) != Some(std::cmp::Ordering::Equal))
    {
        return Err(AppError::new(
            "PACKAGE_VERSION_CHANGED",
            pick(
                "安装包版本与检查结果不匹配",
                "Package version differs from the update check",
            ),
            pick(
                "请重新检查更新后再试。",
                "Check for updates again and retry.",
            ),
        ));
    }
    Ok(())
}

fn explicit_reinstall(scope: Scope, intent: InstallIntent<'_>) -> bool {
    scope == Scope::Default && matches!(intent, InstallIntent::Install)
}

fn interactive_upgrade(scope: Scope, intent: InstallIntent<'_>) -> bool {
    scope == Scope::Default && matches!(intent, InstallIntent::Upgrade(_))
}

fn is_older(registered: Option<&str>, package: &str) -> bool {
    registered
        .and_then(|version| download::cmp_versions(version, package))
        .is_some_and(|order| order.is_lt())
}

/// Ask before verifying the whole package, but only when an upgrade is certain.
/// Any other state may be a no-op, which must succeed while the app stays open.
/// The full verification still runs after the user agrees to close the app.
fn check_idle_before_upgrade(
    registered: Option<&str>,
    package: &str,
    expected: Option<&str>,
) -> Result<(), AppError> {
    if !is_older(registered, package) {
        return Ok(());
    }
    verify_upgrade_target(package, expected)?;
    Err(AppError::chatgpt_running())
}

fn registration_current(
    installed: Option<&str>,
    package: &str,
    reinstall: bool,
    expected: Option<&str>,
) -> Result<bool, AppError> {
    verify_upgrade_target(package, expected)?;
    let Some(version) = installed else {
        if expected.is_some() {
            return Err(crate::install::registration_changed());
        }
        return Ok(false);
    };
    match download::cmp_versions(version, package) {
        Some(std::cmp::Ordering::Greater) => Err(AppError::from_deploy_output("0x80073D06")),
        // A concurrent Store update can finish while the helper is downloading.
        // Keep reinstall available only as an explicit, separate action.
        Some(std::cmp::Ordering::Equal) => Ok(!reinstall || expected.is_some()),
        Some(std::cmp::Ordering::Less) => Ok(false),
        None => Err(crate::install::unknown_registration()),
    }
}

fn install(
    app: &AppHandle,
    force_shutdown: bool,
    allow_repair: bool,
    scope: Scope,
    intent: InstallIntent<'_>,
) -> Result<InstallResult, AppError> {
    let scheduled = matches!(intent, InstallIntent::Scheduled(_));
    let admin = is_admin();
    #[cfg(windows)]
    let pending = {
        use tauri::Manager;
        app.state::<crate::cmds::AppCtx>()
            .verification
            .take()
            .filter(|_| scope == Scope::Default && !scheduled && !force_shutdown && !admin)
    };
    let expected = match intent {
        InstallIntent::Install | InstallIntent::FirstInstall => None,
        InstallIntent::Upgrade(version) | InstallIntent::Scheduled(version) => Some(version),
    };
    if scope == Scope::Machine && !admin {
        return Err(AppError::need_elevation());
    }
    let (msix, is_external_local) = if expected.is_some() {
        (download::resolve_target(app)?.1, false)
    } else {
        active_msix_target(app)?
    };
    let cross_account = is_cross_account_elevation(app);
    if !msix.exists() {
        if cross_account {
            return Err(AppError::new(
                "CROSS_ACCOUNT_PATH_UNREACHABLE",
                pick(
                    "提权后的管理员会话无法访问安装包路径",
                    "Elevated administrator session cannot access package path",
                ),
                pick(
                    "安装包可能位于原账号专属的映射网络盘或受限目录。请将 .msix 文件复制到本机公共目录（如 C:\\Users\\Public\\Downloads）后重试。",
                    "The package may reside on a per-user mapped network drive. Copy the .msix file to a shared local folder (e.g. C:\\Users\\Public\\Downloads) and retry.",
                ),
            ));
        }
        return Err(AppError::new(
            "NO_PACKAGE",
            pick("找不到安装包", "Package file not found"),
            pick(
                "请先完成下载或选择有效的本地 .msix 文件。",
                "Please finish downloading or select a valid local .msix file first.",
            ),
        ));
    }
    check_policy()?;
    // Interactive reinstallations can ask for consent before another long
    // verification or staging pass. Explicit scopes first check for a no-op.
    let reinstall = explicit_reinstall(scope, intent);
    if reinstall && !cross_account {
        require_idle(force_shutdown, false)?;
    } else if interactive_upgrade(scope, intent)
        && !cross_account
        && !force_shutdown
        && chatgpt_running() == Some(true)
    {
        // An unreadable package is reported by the full verification below.
        if let Ok(manifest) = crate::verify::read_manifest(&msix) {
            let hint = crate::install::registered_version_hint();
            if is_older(hint.as_deref(), &manifest.version) {
                // A stale registry entry alone must never trigger a close prompt.
                let confirmed = crate::install::confirmed_user_version().ok().flatten();
                check_idle_before_upgrade(confirmed.as_deref(), &manifest.version, expected)?;
            }
        }
    }
    if scope == Scope::Machine {
        let staged_info = provision_machine(
            app,
            &msix,
            is_external_local,
            force_shutdown,
            allow_repair,
            expected,
        )?;
        emit_stage(app, 3, pick("安装完成", "Installation complete"));
        if staged_info.already_current {
            push_log(app, "[install] version already provisioned, no changes");
            return Ok(staged_info);
        }
        push_log(app, "[install] success (machine provisioned)");
        crate::maintenance::record(
            app,
            "install",
            "provisioned",
            Some(&staged_info.version),
            None,
        );
        cleanup_package_files(app, &msix, is_external_local);
        return Ok(staged_info);
    }

    #[cfg(windows)]
    let ((info, guard), installed) = crate::install::verify_with_registration(|| {
        crate::verify::handoff::for_deployment(&msix, pending.filter(|_| !is_external_local))
    })?;
    #[cfg(not(windows))]
    let (info, installed) = (
        run_verify_package(&msix)?,
        crate::install::confirmed_user_version()?,
    );
    push_log(
        app,
        &format!(
            "[install] verified {} {} ({} bytes, external_local={})",
            info.identity, info.version, info.size, is_external_local
        ),
    );

    // A registry hint can outlive an uninstall or lag an update during download.
    if registration_current(installed.as_deref(), &info.version, reinstall, expected)? {
        push_log(app, "[install] version already registered, no changes");
        return Ok(InstallResult {
            version: info.version,
            already_current: true,
        });
    }
    if scheduled
        && (crate::settings::load_auto_update(app) != "auto" || crate::autoupdate::is_ui_shown())
    {
        return Err(AppError::new(
            "INTERRUPTED",
            pick("自动更新已中断", "Automatic update interrupted"),
            "",
        ));
    }
    require_idle(force_shutdown, scheduled)?;
    // Elevation permits repair with consent. It never expands registration scope.
    let can_repair = admin && scope == Scope::Default;
    if can_repair {
        prepare_services(app, allow_repair)?;
    }
    #[cfg(windows)]
    if let Some(locked) = &guard {
        if !locked.matches(&msix) {
            return Err(AppError::new(
                "PACKAGE_VERSION_CHANGED",
                pick("安装包已变化", "Package changed"),
                pick("请重新校验安装包。", "Verify the package again."),
            ));
        }
    }
    let already_current = register_package(
        app,
        &msix,
        &info.version,
        force_shutdown,
        can_repair && allow_repair,
        // Consent to close the app never authorizes reinstalling a removed or current version.
        expected.is_some(),
    )
    .map_err(|e| {
        if !admin
            && (e.is_elevation_error()
                || (matches!(e.code.as_str(), "0x80073CF9" | "0x80070422")
                    && crate::env_check::has_disabled_appx_service()))
        {
            push_log(
                app,
                &format!("[install] per-user install needs elevation: {e}"),
            );
            AppError::need_elevation()
        } else {
            e
        }
    })?;
    // The registration subprocess has finished reading the package. Release
    // the read-only handles before removing the downloaded files.
    #[cfg(windows)]
    drop(guard);
    if already_current {
        return Ok(InstallResult {
            version: info.version,
            already_current,
        });
    }
    emit_stage_ex(
        app,
        2,
        pick(
            "当前用户安装，跳过整机预置",
            "Skipped machine-wide provisioning (per-user install)",
        ),
        true,
    );
    emit_stage(app, 3, pick("安装完成", "Installation complete"));
    push_log(app, "[install] success (registered for current user)");
    record_install(app, &msix, is_external_local, &info.version);
    cleanup_package_files(app, &msix, is_external_local);
    Ok(InstallResult {
        version: info.version,
        already_current: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interactive_upgrades_recheck_the_manifest_and_skip_concurrent_updates() {
        let update =
            |installed, file| registration_current(installed, file, false, Some("2.0.0.0"));
        assert!(update(Some("2.0.0.0"), "2.0.0.0").unwrap());
        assert!(!update(Some("1.0.0.0"), "2.0.0.0").unwrap());
        assert_eq!(
            update(Some("1.0.0.0"), "1.0.0.0").unwrap_err().code,
            "PACKAGE_VERSION_CHANGED"
        );
        assert!(update(None, "2.0.0.0").is_err());
    }

    #[test]
    fn only_a_certain_upgrade_asks_to_close_the_app_before_verification() {
        let intent = InstallIntent::Upgrade("2.0.0.0");
        assert!(interactive_upgrade(Scope::Default, intent));
        for scope in [Scope::User, Scope::Machine] {
            assert!(!interactive_upgrade(scope, intent));
        }
        for intent in [
            InstallIntent::Install,
            InstallIntent::FirstInstall,
            InstallIntent::Scheduled("2.0.0.0"),
        ] {
            assert!(!interactive_upgrade(Scope::Default, intent));
        }
        let check =
            |registered, expected| check_idle_before_upgrade(registered, "2.0.0.0", Some(expected));
        assert_eq!(
            check(Some("1.0.0.0"), "2.0.0.0").unwrap_err().code,
            "CHATGPT_RUNNING"
        );
        for registered in [Some("2.0.0.0"), Some("3.0.0.0"), Some("unknown"), None] {
            assert!(check(registered, "2.0.0.0").is_ok());
        }
        assert_eq!(
            check(Some("1.0.0.0"), "3.0.0.0").unwrap_err().code,
            "PACKAGE_VERSION_CHANGED"
        );
    }

    #[test]
    fn scheduled_updates_require_the_expected_signed_version_and_an_older_registration() {
        let current =
            |installed, package| registration_current(installed, package, false, Some("2.0.0.0"));
        assert!(!current(Some("1.9.0.0"), "2.0.0.0").unwrap());
        assert!(current(Some("2.0.0.0"), "2.0.0.0").unwrap());
        assert_eq!(
            current(None, "2.0.0.0").unwrap_err().code,
            "REGISTRATION_CHANGED"
        );
        assert_eq!(
            current(Some("unknown"), "2.0.0.0").unwrap_err().code,
            "REGISTRATION_UNKNOWN"
        );
        assert_eq!(
            current(Some("3.0.0.0"), "2.0.0.0").unwrap_err().code,
            "0x80073D06"
        );
        for actual in ["1.0.0.0", "3.0.0.0", "unknown"] {
            assert_eq!(
                current(Some("1.0.0.0"), actual).unwrap_err().code,
                "PACKAGE_VERSION_CHANGED"
            );
        }
    }

    #[test]
    fn store_install_during_first_download_skips_reinstall_and_shutdown() {
        let reinstall = explicit_reinstall(Scope::Default, InstallIntent::FirstInstall);
        assert!(!reinstall);
        assert!(registration_current(Some("2.0.0.0"), "2.0.0.0", reinstall, None).unwrap());
        assert!(!registration_current(None, "2.0.0.0", reinstall, None).unwrap());
    }

    #[test]
    fn explicit_user_deployments_skip_same_version_but_manual_reinstalls_remain_available() {
        let current = |version, scope| {
            registration_current(
                version,
                "2.0.0.0",
                explicit_reinstall(scope, InstallIntent::Install),
                None,
            )
        };
        assert!(!current(None, Scope::User).unwrap());
        assert!(!current(Some("1.0.0.0"), Scope::User).unwrap());
        assert!(current(Some("2.0.0.0"), Scope::User).unwrap());
        assert!(!current(Some("2.0.0.0"), Scope::Default).unwrap());
        assert_eq!(
            current(Some("3.0.0.0"), Scope::Default).unwrap_err().code,
            "0x80073D06"
        );
    }

    #[test]
    fn machine_deployment_requires_explicit_absence_or_consistent_versions() {
        let probe =
            |ok, text| parse_provisioning(ok, text).and_then(|v| provisioning_state(v, "2.0.0.0"));
        assert!(!probe(true, "ABSENT\r\n").unwrap());
        assert!(!probe(true, "1.0.0.0").unwrap());
        assert!(probe(true, "1.0.0.0\r\n2.0.0.0\r\n").unwrap());
        for text in ["2.0.0.0\n3.0.0.0", "3.0.0.0\n2.0.0.0"] {
            assert_eq!(probe(true, text).unwrap_err().code, "0x80073D06");
        }
        for (ok, text) in [
            (false, "ABSENT"),
            (true, ""),
            (true, "2"),
            (true, "2.0.0.0\nunknown"),
        ] {
            assert_eq!(probe(ok, text).unwrap_err().code, "PROVISION_CHECK");
        }
    }

    #[test]
    fn repair_retries_once_and_preserves_the_last_real_deployment_failure() {
        for (allowed, expected_code, attempts) in
            [(false, "REPAIR_REQUIRED", 1), (true, "SECOND_FAILURE", 2)]
        {
            let mut calls = 0;
            let result: Result<(), AppError> = retry_after_repair(
                || {
                    calls += 1;
                    Err(AppError::new(
                        if calls == 1 {
                            "FIRST_FAILURE"
                        } else {
                            "SECOND_FAILURE"
                        },
                        "",
                        "",
                    ))
                },
                |error| {
                    assert_eq!(error.code, "FIRST_FAILURE");
                    confirm_repair(allowed)?;
                    Ok(true)
                },
            );
            assert_eq!(calls, attempts);
            assert_eq!(result.unwrap_err().code, expected_code);
        }
        assert!(retry_after_repair(|| Ok(true), |_| panic!("unexpected repair")).unwrap());
        let failed: Result<(), _> =
            retry_after_repair(|| Err(AppError::new("UNRELATED", "", "")), |_| Ok(false));
        assert_eq!(failed.unwrap_err().code, "UNRELATED");
    }

    #[test]
    fn package_cleanup_never_touches_user_files_or_unrelated_cache_entries() {
        let path = Path::new("ChatGPT-x64.msix");
        for keep in [false, true] {
            assert!(cleanup_targets(path, true, keep).is_empty());
            let cleanup = cleanup_targets(path, false, keep);
            for suffix in ["part", "part.etag", "segments.json"] {
                assert!(cleanup.contains(&path.with_extension(suffix)));
            }
            assert_eq!(cleanup.contains(&path.to_path_buf()), !keep);
            assert_eq!(cleanup.contains(&path.with_extension("etag")), !keep);
            assert_eq!(cleanup.contains(&path.with_extension("sha256")), !keep);
            assert_eq!(cleanup.len(), if keep { 3 } else { 6 });
        }
    }

    #[test]
    fn repairs_require_confirmation() {
        assert_eq!(confirm_repair(false).unwrap_err().code, "REPAIR_REQUIRED");
        assert!(confirm_repair(true).is_ok());
    }

    #[test]
    fn only_confirmed_local_sideload_blocks_are_repairable() {
        let policy = AppError::from_deploy_output("0x80073CFF");
        assert!(should_offer_sideload_repair(&policy, None, Some(0)));
        for (gpo, local) in [
            (None, None),
            (None, Some(1)),
            (Some(0), Some(0)),
            (Some(1), Some(0)),
        ] {
            assert!(!should_offer_sideload_repair(&policy, gpo, local));
        }
        for code in ["0x80073CFD", "0x80073D01", "0x80073D02", "0x80070005"] {
            let error = AppError::from_deploy_output(code);
            assert!(!should_offer_sideload_repair(&error, None, Some(0)));
        }
    }

    #[test]
    fn clean_up_only_generated_licenses() {
        let dir = tempfile::tempdir().unwrap();
        let existing = dir.path().join(LICENSE_FILE);
        std::fs::write(&existing, b"original").unwrap();
        drop(License::Existing(existing.clone()));
        let tmp = tempfile::NamedTempFile::new_in(dir.path())
            .unwrap()
            .into_temp_path();
        let path = tmp.to_path_buf();
        drop(License::Downloaded(tmp));
        assert!(!path.exists());
        assert_eq!(std::fs::read(existing).unwrap(), b"original");
    }
}
