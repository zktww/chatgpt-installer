//! Shared deployment path for the desktop wizard, silent CLI and scheduler.
use crate::cmds::{active_msix_target, is_cross_account_elevation, pkg_dir, push_log};
use crate::download;
use crate::errors::AppError;
use crate::i18n::{current_lang, pick, Lang};
use crate::install::{
    chatgpt_running, check_policy, emit_stage, emit_stage_ex, enable_sideloading,
    ensure_appx_services_ready, ensure_license, install_for_user, provision_all_users,
    provision_all_users_strict, stop_package_processes, License, LICENSE_FILE,
};
use crate::sys::is_admin;
use crate::verify::{verify_package as run_verify_package, VerifyInfo};
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Emitter};

/// 安装成功后的文件清理策略：
/// 1. 用户外部选择的本地 `.msix` 文件：绝不删除或改动原目录文件；
/// 2. 在线下载包：始终清理临时 `.part`、`.segments.json` ；
///    若用户在设置中开启了「安装后保留安装包」（`keep_msix=true`），则保留完整 `.msix` 与 `.etag`。
fn cleanup_package_files(app: &AppHandle, msix: &Path, is_external_local: bool) {
    if is_external_local {
        push_log(app, "[install] external local package left untouched");
        return;
    }

    for p in [
        msix.with_extension("part"),
        msix.with_extension("part.etag"),
        download::segments_meta_path(msix),
    ] {
        let _ = std::fs::remove_file(&p);
    }

    if crate::settings::load_keep_msix(app) {
        push_log(
            app,
            &format!("[install] kept downloaded package at {}", msix.display()),
        );
    } else {
        let _ = std::fs::remove_file(msix);
        let _ = std::fs::remove_file(msix.with_extension("etag"));
        push_log(app, "[install] package files cleaned");
    }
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
fn deploy_with_repair(
    app: &AppHandle,
    allow_repair: bool,
    deploy: impl Fn() -> Result<(), AppError>,
) -> Result<(), AppError> {
    let Err(error) = deploy() else { return Ok(()) };
    let (_, _, gpo, local) = crate::env_check::inspect_appx_state();
    if !should_offer_sideload_repair(&error, gpo, local) {
        return Err(error);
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
    deploy()
}

fn register_package(
    app: &AppHandle,
    msix: &Path,
    version: &str,
    force_shutdown: bool,
    allow_repair: bool,
) -> Result<(), AppError> {
    emit_stage(
        app,
        1,
        pick(
            "正在为当前用户注册应用包…",
            "Registering app package for current user…",
        ),
    );
    let result = deploy_with_repair(app, allow_repair, || {
        install_for_user(msix, force_shutdown, version)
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

/// 跨账号管理员提权安装：
/// 将原用户目录中的 `.msix` 与离线授权文件安全暂存至 `%ProgramData%` 下的独立临时目录并二次验签，
/// 随后直接执行整机预置（`Add-AppxProvisionedPackage`），避免把应用错装到管理员个人账号名下或遭遇跨目录权限隔离。
fn install_cross_account_provisioned(
    app: &AppHandle,
    msix: &Path,
    is_external_local: bool,
    force_shutdown: bool,
    allow_repair: bool,
) -> Result<VerifyInfo, AppError> {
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

    emit_stage(
        app,
        0,
        pick("正在核验暂存安装包签名…", "Verifying staged package…"),
    );
    // 对暂存副本执行完整四重验签，消除跨目录复制的 TOCTOU 风险
    let staged_info = run_verify_package(&staged_msix)?;
    push_log(
        app,
        &format!(
            "[install] verified staged {} {} ({} bytes, external_local={})",
            staged_info.identity, staged_info.version, staged_info.size, is_external_local
        ),
    );

    let provisioned = |expected: &str| -> Result<bool, AppError> {
        let out = crate::ps::run(
            r#"$ErrorActionPreference='Stop'
            Get-AppxProvisionedPackage -Online | Where-Object { $_.PackageName -like 'OpenAI.Codex_*_2p2nqsd0c76g0' } | ForEach-Object { Write-Output $_.Version }"#,
        )?;
        if !out.status.success() {
            return Err(AppError::new(
                "PROVISION_CHECK",
                pick("无法读取整机预置状态", "Cannot query provisioning"),
                crate::ps::snippet(&out, 200),
            ));
        }
        let versions = String::from_utf8_lossy(&out.stdout);
        for v in versions.lines() {
            match download::cmp_versions(v, expected) {
                Some(std::cmp::Ordering::Equal) => return Ok(true),
                Some(std::cmp::Ordering::Greater) => {
                    return Err(AppError::from_deploy_output("0x80073D06"))
                }
                _ => {}
            }
        }
        Ok(false)
    };
    if provisioned(&staged_info.version)? {
        return Ok(staged_info);
    }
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
    Ok(staged_info)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Default,
    User,
    Machine,
}

/// 安装主流程（后台线程执行）：
/// 1. 未确认关闭且检测到 ChatGPT 运行时，立即返回 `CHATGPT_RUNNING` 由前端应用内弹窗确认；
/// 2. 强制安全校验（签名/发布者/包身份/架构），任何实际安装入口都必须通过；
/// 3. 已提权：确认后恢复被禁用的部署服务；跨账号提权走整机安全暂存预置，同账号提权走当前用户注册 + 整机预置；
/// 4. 未提权：先尝试免提权为当前用户安装，失败且疑似权限或服务禁用问题时才要求提权。
pub(crate) fn install_flow(
    app: &AppHandle,
    force_shutdown: bool,
    allow_repair: bool,
) -> Result<String, AppError> {
    install_scoped(app, force_shutdown, allow_repair, Scope::Default)
}

pub fn install_scoped(
    app: &AppHandle,
    force_shutdown: bool,
    allow_repair: bool,
    scope: Scope,
) -> Result<String, AppError> {
    if scope == Scope::Machine && !is_admin() {
        return Err(AppError::need_elevation());
    }
    let (msix, is_external_local) = active_msix_target(app)?;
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
    if !force_shutdown && chatgpt_running() == Some(true) {
        return Err(AppError::chatgpt_running());
    }

    check_policy()?;
    if scope == Scope::Machine || (cross_account && scope == Scope::Default) {
        let staged_info = install_cross_account_provisioned(
            app,
            &msix,
            is_external_local,
            force_shutdown,
            allow_repair,
        )?;
        emit_stage(app, 3, pick("安装完成", "Installation complete"));
        push_log(app, "[install] success (machine provisioned)");
        if scope != Scope::Machine {
            record_install(app, &msix, is_external_local, &staged_info.version);
        } else {
            crate::maintenance::record(app, "cli", "provisioned", Some(&staged_info.version), None);
        }
        cleanup_package_files(app, &msix, is_external_local);
        return Ok(staged_info.version);
    }

    let info = run_verify_package(&msix)?;
    push_log(
        app,
        &format!(
            "[install] verified {} {} ({} bytes, external_local={})",
            info.identity, info.version, info.size, is_external_local
        ),
    );

    if crate::install::installed_app_version()
        .ok()
        .flatten()
        .is_some_and(|installed| {
            download::cmp_versions(&installed, &info.version) == Some(std::cmp::Ordering::Greater)
        })
    {
        return Err(AppError::from_deploy_output("0x80073D06"));
    }
    if is_admin() && scope == Scope::Default {
        prepare_services(app, allow_repair)?;
        register_package(app, &msix, &info.version, force_shutdown, allow_repair)?;
        emit_stage(
            app,
            2,
            pick("正在为所有用户预置…", "Provisioning for all users…"),
        );
        match resolve_provision_license(app, &msix, is_external_local) {
            Ok(license) => {
                for w in provision_all_users(&msix, license.path()) {
                    push_log(app, &format!("[install] warning: {}", w));
                    let _ = app.emit("install-warning", w);
                }
            }
            Err(e) => {
                let w = match current_lang() {
                    Lang::Zh => format!("整机预置跳过（授权文件获取失败）：{e}"),
                    Lang::En => {
                        format!("Machine-wide provisioning skipped (license fetch failed): {e}")
                    }
                };
                push_log(app, &format!("[install] warning: {}", w));
                let _ = app.emit("install-warning", w);
            }
        }
        emit_stage(app, 3, pick("安装完成", "Installation complete"));
        push_log(app, "[install] success (elevated)");
        record_install(app, &msix, is_external_local, &info.version);
        cleanup_package_files(app, &msix, is_external_local);
        return Ok(info.version);
    }

    let registered = register_package(app, &msix, &info.version, force_shutdown, false);
    match registered {
        Ok(()) => {
            emit_stage_ex(
                app,
                2,
                pick(
                    "普通权限下跳过整机预置（不影响使用）",
                    "Skipped machine-wide provisioning (standard user)",
                ),
                true,
            );
            emit_stage(app, 3, pick("安装完成", "Installation complete"));
            push_log(app, "[install] success (per-user, no elevation)");
            record_install(app, &msix, is_external_local, &info.version);
            cleanup_package_files(app, &msix, is_external_local);
            Ok(info.version)
        }
        Err(e)
            if !is_admin()
                && (e.is_elevation_error()
                    || (matches!(e.code.as_str(), "0x80073CF9" | "0x80070422")
                        && crate::env_check::has_disabled_appx_service())) =>
        {
            push_log(
                app,
                &format!("[install] per-user install needs elevation: {}", e),
            );
            Err(AppError::need_elevation())
        }
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
