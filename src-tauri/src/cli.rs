//! 命令行无头 / 静默部署模式（供装机脚本、企业运维与高级用户调用）。
//!
//! 支持参数：
//! - `--version` / `-V`：输出当前安装助手版本号并退出（退出码 0）；
//! - `--help` / `-h`：输出命令行参数与退出码说明并退出（退出码 0）；
//! - `--download-only`：下载、校验并保留官方包，不安装；
//! - `--check [--json]`：无界面检查本机与双官方源（OpenAI CDN + Microsoft Store）版本对比（0=已确认最新，10=有更新或尚未安装，1=离线或检查失败）；
//! - `--silent`（或 `--install --silent`，可选 `--force-close`、`--local-msix=<path>`、`--pkg-dir=<dir>`）：
//!   无界面执行环境校验、自适应并发下载、四重数字签名校验与安装（0=成功或已是最新，2=ChatGPT 运行中或需管理员权限，1=失败）。

use crate::deployment::Scope;
use crate::errors::AppError;
use serde_json::{json, Value};
use tauri::AppHandle;

use crate::cmds::{local_msix_override, pkg_dir, push_log, run_confirmed_check, UpdateCheck};
use crate::env_check::{ensure_supported_windows_build, has_enough_disk_space};
use crate::install::chatgpt_running;
use crate::transfer::Transfer;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliMode {
    Version,
    Help,
    MissingCommand,
    Check { json: bool },
    DownloadOnly,
    Diagnose,
    SilentInstall { force_close: bool },
}

pub fn parse_mode<I, S>(args: I) -> Option<CliMode>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut check = false;
    let mut json = false;
    let mut download_only = false;
    let mut silent = false;
    let mut force_close = false;
    let mut cli_option = false;

    for raw in args {
        match raw.as_ref() {
            "--version" | "-V" => return Some(CliMode::Version),
            "--help" | "-h" => return Some(CliMode::Help),
            "--check" => check = true,
            "--json" => json = true,
            "--download-only" | "--export-offline" => download_only = true,
            "--diagnose" => return Some(CliMode::Diagnose),
            "--silent" | "-s" => silent = true,
            "--force-close" => force_close = true,
            arg => {
                cli_option |= matches!(
                    arg.split('=').next(),
                    Some("--install" | "--scope" | "--arch" | "--log-file")
                );
            }
        }
    }

    // Explicit read-only modes always win over --silent.
    if check {
        Some(CliMode::Check { json })
    } else if download_only {
        Some(CliMode::DownloadOnly)
    } else if silent {
        Some(CliMode::SilentInstall { force_close })
    } else if json || force_close || cli_option {
        // A script expecting output must not accidentally open the wizard.
        Some(CliMode::MissingCommand)
    } else {
        None
    }
}

/// 若父进程是终端（`cmd.exe` / `pwsh`），按需附加到父控制台，同时完整保留调用方已重定向的标准流句柄。
pub fn attach_parent_console() {
    #[cfg(windows)]
    {
        const ATTACH_PARENT_PROCESS: u32 = 0xFFFF_FFFF;
        const STD_OUTPUT_HANDLE: u32 = 0xFFFF_FFF5;
        const STD_ERROR_HANDLE: u32 = 0xFFFF_FFF4;
        const INVALID_HANDLE: isize = -1;

        #[link(name = "kernel32")]
        extern "system" {
            fn AttachConsole(dw_process_id: u32) -> i32;
            fn GetStdHandle(n_std_handle: u32) -> isize;
            fn SetStdHandle(n_std_handle: u32, h_handle: isize) -> i32;
        }

        let is_valid = |h: isize| h != 0 && h != INVALID_HANDLE;
        // SAFETY: 仅查询并在 AttachConsole 后恢复原本有效的重定向句柄，无指针解引用。
        unsafe {
            let out_before = GetStdHandle(STD_OUTPUT_HANDLE);
            let err_before = GetStdHandle(STD_ERROR_HANDLE);
            if is_valid(out_before) && is_valid(err_before) {
                return;
            }
            if AttachConsole(ATTACH_PARENT_PROCESS) != 0 {
                if is_valid(out_before) {
                    let _ = SetStdHandle(STD_OUTPUT_HANDLE, out_before);
                }
                if is_valid(err_before) {
                    let _ = SetStdHandle(STD_ERROR_HANDLE, err_before);
                }
            }
        }
    }
}

pub fn handle_immediate_flag(mode: CliMode) -> bool {
    match mode {
        CliMode::Version => {
            attach_parent_console();
            println!("chatgpt-installer {}", env!("CARGO_PKG_VERSION"));
            true
        }
        CliMode::Help => {
            attach_parent_console();
            println!(
                "ChatGPT Desktop Installer v{} (https://installer.zktww.cn)\n\n\
                 Usage:\n  \
                   chatgpt-installer.exe                      Launch graphical installer wizard\n  \
                   chatgpt-installer.exe --check [--json]     Compare installed and latest versions\n  \
                   chatgpt-installer.exe --download-only      Download, verify, and keep the official MSIX without installing\n  \
                   chatgpt-installer.exe --install --silent   Headless download, 4-step verify, and install/update\n\n\
                 Options:\n  \
                   --diagnose [--json]    Check network, deployment and signature components\n  \
                   --export-offline       Save MSIX, license and SHA-256 list together\n  \
                   --arch=x64|arm64       Target for download/export only\n  \
                   --scope=user|machine   User by default. Machine provisioning requires explicit scope\n  \
                   --no-update-check      Skip startup or silent version comparison\n  \
                   --json                 Print one machine-readable result with exit_code\n  \
                   --log-file=<PATH>      Append a redacted JSON Lines result (.log or .jsonl)\n  \
                   --force-close          Close running ChatGPT automatically during --silent update\n  \
                   --local-msix=<PATH>    Verify and install a local .msix file\n  \
                   --pkg-dir=<DIR>        Override download cache directory\n  \
                   -V, --version          Print installer version\n  \
                   -h, --help             Print this help message\n\n\
                 Exit Codes:\n  \
                   0   Completed or confirmed up to date\n  \
                   1   Error or unconfirmed version (see %LOCALAPPDATA%\\com.github.chatgpt-installer\\installer.log)\n  \
                   2   User or administrator action required (e.g. ChatGPT running or UAC needed)\n  \
                   10  Update available or ChatGPT not installed (--check mode)",
                env!("CARGO_PKG_VERSION")
            );
            true
        }
        CliMode::MissingCommand
        | CliMode::Diagnose
        | CliMode::Check { .. }
        | CliMode::DownloadOnly
        | CliMode::SilentInstall { .. } => false,
    }
}

pub(crate) fn check_exit_code(res: &UpdateCheck) -> i32 {
    if !res.remote_confirmed || (res.has_update && res.latest_version.is_none()) {
        1
    } else if !res.installed || res.has_update {
        10
    } else {
        0
    }
}

fn argument<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter()
        .find_map(|a| a.strip_prefix(name)?.strip_prefix('='))
}

fn bad(detail: &str) -> AppError {
    AppError::new("BAD_ARGS", "Invalid arguments", detail)
}

fn scope(args: &[String]) -> Result<Scope, AppError> {
    match argument(args, "--scope") {
        None => Ok(Scope::Default),
        Some("user") => Ok(Scope::User),
        Some("machine") => Ok(Scope::Machine),
        _ => Err(bad("--scope=user|machine")),
    }
}

fn open_log(path: &str) -> std::io::Result<std::fs::File> {
    let path = std::path::Path::new(path);
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    if !(ext.eq_ignore_ascii_case("log") || ext.eq_ignore_ascii_case("jsonl"))
        || path.symlink_metadata().is_ok_and(|m| !m.is_file())
    {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
}

fn validate_arguments(mode: CliMode, args: &[String]) -> Result<Scope, AppError> {
    if mode == CliMode::MissingCommand {
        return Err(bad("Specify a command. Use --install with --silent"));
    }
    for a in args {
        let valid = match a.as_str() {
            "--silent" | "-s" | "--json" | "--no-update-check" => true,
            "--check" => matches!(mode, CliMode::Check { .. }),
            "--install" | "--force-close" => matches!(mode, CliMode::SilentInstall { .. }),
            "--download-only" | "--export-offline" => mode == CliMode::DownloadOnly,
            "--diagnose" => mode == CliMode::Diagnose,
            _ => false,
        };
        if !valid
            && !a.split_once('=').is_some_and(|(name, v)| {
                !v.is_empty()
                    && matches!(
                        name,
                        "--local-msix"
                            | "--pkg-dir"
                            | "--data-dir"
                            | "--scope"
                            | "--arch"
                            | "--log-file"
                    )
            })
        {
            return Err(bad("See --help for accepted options"));
        }
    }
    for key in [
        "--scope",
        "--arch",
        "--local-msix",
        "--pkg-dir",
        "--data-dir",
        "--log-file",
    ] {
        if args
            .iter()
            .filter(|arg| arg.split_once('=').is_some_and(|(name, _)| name == key))
            .count()
            > 1
        {
            return Err(bad("Duplicate option"));
        }
    }
    let scope = scope(args)?;
    if argument(args, "--arch").is_some() && mode != CliMode::DownloadOnly {
        return Err(bad("--arch requires --download-only or --export-offline"));
    }
    if scope != Scope::Default && !matches!(mode, CliMode::SilentInstall { .. }) {
        return Err(bad("--scope requires --silent"));
    }
    if argument(args, "--local-msix").is_some() && !matches!(mode, CliMode::SilentInstall { .. }) {
        return Err(bad("--local-msix requires --silent"));
    }
    Ok(scope)
}

fn silent_current_version(check: UpdateCheck) -> Result<Option<String>, AppError> {
    if !check.installed {
        return Ok(None);
    }
    match check_exit_code(&check) {
        0 => check
            .installed_version
            .map(Some)
            .ok_or_else(crate::install::unknown_registration),
        10 => Ok(None),
        _ => Err(AppError::new(
            "UPDATE_UNCONFIRMED",
            "Could not confirm an update",
            check.note,
        )),
    }
}

fn deployment_result(
    scope: Scope,
    result: crate::deployment::InstallResult,
) -> (i32, Value, String) {
    let label = match scope {
        Scope::Machine => "machine",
        Scope::User => "user",
        Scope::Default => "default",
    };
    let effective = if scope == Scope::Machine {
        "machine"
    } else {
        "user"
    };
    let version = result.version;
    let status = if result.already_current {
        "current"
    } else if scope == Scope::Machine {
        "provisioned"
    } else {
        "installed"
    };
    (
        0,
        json!({"status":status,"version":version,"scope":label,"effective_scope":effective}),
        format!("{status} version={version} scope={label} effective_scope={effective}"),
    )
}

// A matching online target is a read-only success, even if ChatGPT is running.
// Never infer a machine deployment from the administrator's own registration.
#[derive(Debug, PartialEq)]
enum MachineTarget {
    Unknown,
    FirstInstall,
    Upgrade(String),
    Current(String),
}

fn machine_target(
    remote: Option<String>,
    provisioned: impl FnOnce() -> Result<Option<String>, AppError>,
) -> Result<MachineTarget, AppError> {
    let Some(version) = remote.filter(|v| crate::verify::valid_package_version(v)) else {
        return Ok(MachineTarget::Unknown);
    };
    let local = provisioned()?;
    if local.is_none() {
        return Ok(MachineTarget::FirstInstall);
    }
    if crate::deployment::provisioning_state(local, &version)? {
        Ok(MachineTarget::Current(version))
    } else {
        Ok(MachineTarget::Upgrade(version))
    }
}

fn execute(
    app: &AppHandle,
    mode: CliMode,
    args: &[String],
) -> Result<(i32, Value, String), AppError> {
    let has = |name: &str| args.iter().any(|a| a == name);
    let scope = validate_arguments(mode, args)?;
    #[cfg(windows)]
    let _writer = matches!(mode, CliMode::DownloadOnly | CliMode::SilentInstall { .. })
        .then(|| {
            crate::instance_lock::writer_lock(&app.config().identifier, std::time::Duration::ZERO)
        })
        .transpose()?;
    match mode {
        CliMode::Check { .. } => {
            let res = run_confirmed_check(app)?;
            let mut text = format!(
                "installed={} installed_version={} latest_version={} source={} has_update={} confirmed={}",
                res.installed,
                res.installed_version.as_deref().unwrap_or("none"),
                res.latest_version.as_deref().unwrap_or("unknown"),
                res.source.unwrap_or("none"),
                res.has_update,
                res.remote_confirmed
            );
            if let (Some(deg_src), Some(deg_reason)) =
                (res.degraded_source, res.degraded_reason.as_deref())
            {
                use std::fmt::Write;
                let _ = write!(
                    text,
                    " degraded_source=\"{deg_src}\" degraded_reason=\"{deg_reason}\""
                );
            }
            Ok((check_exit_code(&res), json!(res), text))
        }
        CliMode::Diagnose => {
            let report = crate::diagnostics::report(app)?;
            let code = if report["ok"] == true { 0 } else { 1 };
            let text = serde_json::to_string_pretty(&report).unwrap_or_default();
            Ok((code, report, text))
        }
        CliMode::DownloadOnly => {
            ensure_supported_windows_build()?;
            if local_msix_override(app).is_some() {
                return Err(bad("--download-only does not accept --local-msix"));
            }
            let arch = crate::maintenance::architecture(argument(args, "--arch"))?;
            let job = Transfer::for_arch(app, arch)?;
            let info = job.info();
            let export = has("--export-offline");
            let mut required = if info.complete {
                0
            } else if info.resumed_from > 0 {
                let _ = crate::store::probe_dual_sources(arch);
                crate::download::download_space_for_arch(
                    arch,
                    &info.url,
                    std::path::Path::new(&info.dest),
                )
            } else {
                crate::constants::DOWNLOAD_DRIVE_BYTES
            };
            if export {
                required =
                    required.saturating_add(crate::constants::DOWNLOAD_DRIVE_BYTES.max(info.total));
            }
            if crate::sys::free_bytes(&pkg_dir(app)?).is_some_and(|n| n < required) {
                return Err(AppError::new(
                    "DISK_SPACE",
                    "Insufficient space for download or export",
                    "",
                ));
            }
            job.finish(None, scope)?;
            if export {
                let data = crate::maintenance::export(app, arch)?;
                let text = format!(
                    "verified offline package {}",
                    data["path"].as_str().unwrap_or_default()
                );
                return Ok((0, data, text));
            }
            let verified = crate::verify::verify_for_arch(std::path::Path::new(&info.dest), arch)?;
            let text = format!("verified version={} path={}", verified.version, info.dest);
            Ok((
                0,
                json!({"verified":verified,"path":info.dest,"arch":arch}),
                text,
            ))
        }
        CliMode::SilentInstall { force_close } => {
            ensure_supported_windows_build()?;
            if scope == Scope::Machine && !crate::sys::is_admin() {
                return Err(AppError::need_elevation());
            }
            let local = local_msix_override(app).is_some();
            let mut expected_update = None;
            let mut first_install = false;
            let compare = !local && !has("--no-update-check");
            let mut target_known = false;
            if compare && scope == Scope::Machine {
                let remote = crate::store::best_remote_cdn_info(
                    crate::sys::native_arch(),
                    crate::store::ProbeMode::Complete,
                )
                .and_then(|(_, info)| info.version);
                match machine_target(remote, crate::deployment::provisioned_version)? {
                    MachineTarget::Current(version) => {
                        return Ok(deployment_result(
                            scope,
                            crate::deployment::InstallResult {
                                version,
                                already_current: true,
                            },
                        ))
                    }
                    MachineTarget::FirstInstall => first_install = true,
                    MachineTarget::Upgrade(version) => expected_update = Some(version),
                    MachineTarget::Unknown => {}
                }
                target_known = first_install || expected_update.is_some();
            } else if compare {
                let check = run_confirmed_check(app)?;
                first_install = !check.installed;
                target_known = first_install || check.has_update;
                if check.installed && check.has_update {
                    expected_update = check.latest_version.clone();
                }
                if let Some(version) = silent_current_version(check)? {
                    return Ok(deployment_result(
                        scope,
                        crate::deployment::InstallResult {
                            version,
                            already_current: true,
                        },
                    ));
                }
            }
            crate::install::check_policy()?;
            if !local {
                // Without online metadata explicit scopes need the verified package
                // before deciding whether shutdown is needed.
                if (scope == Scope::Default || target_known)
                    && !force_close
                    && chatgpt_running() == Some(true)
                {
                    return Err(AppError::chatgpt_running());
                }
                if !has_enough_disk_space(&pkg_dir(app)?) {
                    return Err(AppError::new("DISK_SPACE", "Insufficient disk space", ""));
                }
                Transfer::prepare(app)?.finish(expected_update.as_deref(), scope)?;
            }
            let result = crate::deployment::install_scoped(
                app,
                force_close,
                false,
                scope,
                expected_update.as_deref(),
                first_install,
            )?;
            Ok(deployment_result(scope, result))
        }
        _ => Err(bad("See --help")),
    }
}

pub fn run_headless(app: &AppHandle, mode: CliMode, args: &[String]) -> i32 {
    attach_parent_console();
    let json_mode = args.iter().any(|a| a == "--json");
    let mut log = match argument(args, "--log-file") {
        Some(path) => match open_log(path) {
            Ok(f) => Some(f),
            Err(_) => {
                println!(
                    "{}",
                    json!({"exit_code":1,"error":{"code":"LOG_IO","message":"Cannot open log file"}})
                );
                return 1;
            }
        },
        None => None,
    };
    let (mut code, mut data, text) = match execute(app, mode, args) {
        Ok(result) => result,
        Err(e) => {
            let code = if matches!(
                e.code.as_str(),
                "NEED_ELEVATION" | "CHATGPT_RUNNING" | "REPAIR_REQUIRED" | "BUSY"
            ) {
                2
            } else {
                1
            };
            (code, json!({"error":e}), format!("failed: {e} {}", e.hint))
        }
    };
    data["exit_code"] = json!(code);
    let roots = crate::cmds::collect_redaction_roots(app);
    let line = crate::cmds::redact_log_pii(&text, &roots);
    push_log(app, &format!("[cli] {line}"));
    if let Some(file) = log.as_mut() {
        use std::io::Write;
        if writeln!(
            file,
            "{}",
            json!({"time":crate::maintenance::now(),"exit_code":code,"result":line})
        )
        .is_err()
        {
            code = 1;
            data["exit_code"] = json!(code);
            data["log_error"] = json!("LOG_IO");
        }
    }
    if json_mode {
        println!("{data}");
    } else {
        println!("{text}");
    }
    code
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn online_machine_target_requires_matching_provisioning() {
        for version in [None, Some("1.2"), Some("unknown")] {
            assert_eq!(
                machine_target(version.map(String::from), || panic!("unexpected lookup")).unwrap(),
                MachineTarget::Unknown
            );
        }
        let remote = || Some("26.1.0.0".to_owned());
        assert_eq!(
            machine_target(remote(), || Ok(None)).unwrap(),
            MachineTarget::FirstInstall
        );
        assert_eq!(
            machine_target(remote(), || Ok(Some("25.0.0.0".into()))).unwrap(),
            MachineTarget::Upgrade(remote().unwrap())
        );
        assert_eq!(
            machine_target(remote(), || Ok(Some("27.0.0.0".into())))
                .unwrap_err()
                .code,
            "0x80073D06"
        );
        assert!(machine_target(remote(), || Err(AppError::busy())).is_err());
        let MachineTarget::Current(version) = machine_target(remote(), || Ok(remote())).unwrap()
        else {
            panic!("expected a matching package")
        };
        let ok = crate::deployment::InstallResult {
            version,
            already_current: true,
        };
        let (code, data, _) = deployment_result(Scope::Machine, ok);
        assert_eq!(code, 0);
        assert_eq!(data["status"], "current");
        assert_eq!(data["effective_scope"], "machine");
    }

    #[test]
    fn reject_conflicting_or_ambiguous_options_before_writing() {
        let validate = |items: &[&str]| {
            let args = items.iter().map(|s| s.to_string()).collect::<Vec<_>>();
            validate_arguments(parse_mode(&args).unwrap(), &args)
        };
        for invalid in [
            vec!["--install", "--scope=machine", "--json"],
            vec!["--install"],
            vec!["--json"],
            vec!["--force-close"],
            vec!["--arch=x64"],
            vec!["--scope=user"],
            vec!["--log-file=missing-command.log"],
            vec!["--check", "--diagnose"],
            vec!["--check", "--download-only"],
            vec!["--check", "--install", "--silent"],
            vec!["--download-only", "--force-close"],
            vec!["--silent", "--pkg-dir="],
            vec!["--check", "--scope=user"],
            vec!["--diagnose", "--unknown"],
            vec!["--check", "--silent", "--arch=x64"],
            vec!["--silent", "--arch=arm64"],
            vec!["--silent", "--scope=user", "--scope=machine"],
            vec!["--download-only", "--local-msix=a.msix"],
            vec!["--export-offline", "--local-msix=a.msix"],
            vec!["--silent", "--log-file=a.log", "--log-file=b.log"],
        ] {
            assert_eq!(
                validate(&invalid).unwrap_err().code,
                "BAD_ARGS",
                "{invalid:?}"
            );
        }
        assert_eq!(
            validate(&[
                "--silent",
                "--scope=user",
                "--local-msix=example=1.msix",
                "--no-update-check",
                "--json"
            ])
            .unwrap(),
            Scope::User
        );
        assert_eq!(
            validate(&["--download-only", "--arch=arm64", r"--pkg-dir=D:\Packages"]).unwrap(),
            Scope::Default
        );
        for command in [
            "--check",
            "--diagnose",
            "--export-offline",
            "--download-only",
        ] {
            assert_eq!(
                validate(&[command, "--silent", "--json"]).unwrap(),
                Scope::Default
            );
        }
    }

    #[test]
    fn repeat_deployments_return_current_without_claiming_an_install() {
        for (scope, label, installed) in [
            (Scope::User, "user", "installed"),
            (Scope::Machine, "machine", "provisioned"),
            (Scope::Default, "default", "installed"),
        ] {
            for already_current in [false, true] {
                let (code, data, text) = deployment_result(
                    scope,
                    crate::deployment::InstallResult {
                        version: "2.0".into(),
                        already_current,
                    },
                );
                let status = if already_current {
                    "current"
                } else {
                    installed
                };
                assert_eq!(code, 0);
                let effective = if label == "default" { "user" } else { label };
                assert_eq!(
                    data,
                    json!({"version":"2.0","scope":label,"status":status,"effective_scope":effective})
                );
                assert!(text.starts_with(status));
            }
        }
    }

    #[test]
    fn logs_never_overwrite_the_package_or_settings() {
        let dir = tempfile::tempdir().unwrap();
        for name in [
            "ChatGPT-x64.msix",
            "settings.json",
            "ChatGPT-License.xml",
            "folder.log",
        ] {
            let path = dir.path().join(name);
            if name == "folder.log" {
                std::fs::create_dir(&path).unwrap();
            }
            assert!(open_log(path.to_str().unwrap()).is_err());
        }
        let path = dir.path().join("audit.JSONL");
        std::fs::write(&path, b"first").unwrap();
        drop(open_log(path.to_str().unwrap()).unwrap());
        assert_eq!(std::fs::read(path).unwrap(), b"first");
    }

    #[test]
    fn enterprise_arguments_and_safe_defaults() {
        assert_eq!(
            parse_mode(["--diagnose", "--silent"]),
            Some(CliMode::Diagnose)
        );
        assert_eq!(
            parse_mode(["--export-offline", "--silent"]),
            Some(CliMode::DownloadOnly)
        );
        assert!(scope(&["--scope=all".into()]).is_err());
        assert_eq!(scope(&["--scope=machine".into()]).unwrap(), Scope::Machine);
        assert_eq!(scope(&["--scope=user".into()]).unwrap(), Scope::User);
    }
    #[test]
    fn parses_cli_flags_cleanly() {
        assert_eq!(parse_mode(["--version"]), Some(CliMode::Version));
        assert_eq!(parse_mode(["-h"]), Some(CliMode::Help));
        assert_eq!(
            parse_mode(["--check"]),
            Some(CliMode::Check { json: false })
        );
        assert_eq!(
            parse_mode(["--silent", "--check", "--json"]),
            Some(CliMode::Check { json: true })
        );
        assert_eq!(
            parse_mode(["--download-only", "--silent"]),
            Some(CliMode::DownloadOnly)
        );
        assert_eq!(
            parse_mode(["--install", "--silent"]),
            Some(CliMode::SilentInstall { force_close: false })
        );
        assert_eq!(
            parse_mode(["--silent", "--force-close"]),
            Some(CliMode::SilentInstall { force_close: true })
        );
        assert_eq!(parse_mode(["--auto-update"]), None);
        assert_eq!(parse_mode(Vec::<String>::new()), None);
        assert_eq!(
            parse_mode(["--no-update-check", "--data-dir=test", "--pkg-dir=cache"]),
            None
        );
        assert_eq!(
            parse_mode(["--resume=install", "--local-msix=a.msix"]),
            None
        );
    }

    #[test]
    fn silent_install_skips_only_a_confirmed_registration_and_blocks_unknown_updates() {
        let decide = |registered: Option<&str>, version: Option<&str>| {
            let check = crate::cmds::evaluate_update_check(
                registered.map(String::from),
                Some(crate::settings::InstallRecord {
                    version: Some("2.0.0.0".into()),
                    etag: Some("original".into()),
                }),
                Some(crate::download::CdnInfo {
                    version: version.map(String::from),
                    etag: Some("changed".into()),
                }),
                crate::i18n::Lang::En,
            );
            silent_current_version(check)
        };
        // A record of a past installation cannot substitute for current AppX registration.
        assert_eq!(decide(None, Some("2.0.0.0")).unwrap(), None);
        assert_eq!(decide(Some("1.0.0.0"), Some("2.0.0.0")).unwrap(), None);
        assert_eq!(
            decide(Some("2.0.0.0"), Some("2.0.0.0")).unwrap().as_deref(),
            Some("2.0.0.0")
        );
        assert_eq!(
            decide(Some("2.0.0.0"), None).unwrap_err().code,
            "UPDATE_UNCONFIRMED"
        );
    }

    #[test]
    fn maps_check_exit_codes_for_online_offline_and_etag() {
        let code = |installed: bool, latest: Option<&str>, has_update, confirmed| {
            check_exit_code(&UpdateCheck {
                installed,
                installed_version: installed.then(|| "26.1.0.0".to_string()),
                latest_version: latest.map(str::to_string),
                source: None,
                source_label: None,
                degraded_source: None,
                degraded_reason: None,
                has_update,
                remote_confirmed: confirmed,
                note: String::new(),
            })
        };

        // 已安装但断网/CDN 不可达或缺少可比对元数据 -> 必须返回 1（不可误报 0）
        assert_eq!(code(true, None, false, false), 1);
        // 未安装且离线 -> 1
        assert_eq!(code(false, None, false, false), 1);
        // 未安装但 CDN 可达 -> 10
        assert_eq!(code(false, Some("26.2.0.0"), false, true), 10);
        assert_eq!(code(false, None, false, true), 10);
        // 有更高的版本号才报告更新，不能只凭 ETag 的变化。
        assert_eq!(code(true, Some("26.2.0.0"), true, true), 10);
        assert_eq!(code(true, None, true, true), 1);
        // 已安装且确认已是最新（版本号或 ETag） -> 0
        assert_eq!(code(true, Some("26.1.0.0"), false, true), 0);
        assert_eq!(code(true, None, false, true), 0);
    }
}
