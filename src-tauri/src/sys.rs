//! 轻量系统信息：直接调 Win32 API，避免 PowerShell 冷启动开销。

/// 当前进程是否以管理员身份（提升后的 token）运行。
/// UAC 下未提升的管理员账号返回 false，与「是否需要提权」的语义一致。
#[cfg(windows)]
pub fn is_admin() -> bool {
    // SAFETY: 无参数的只读查询
    unsafe { windows_sys::Win32::UI::Shell::IsUserAnAdmin() != 0 }
}

#[cfg(not(windows))]
pub fn is_admin() -> bool {
    false
}

/// Read the same process identity used by WindowsIdentity.GetCurrent().User.
#[cfg(windows)]
pub(crate) fn current_user_sid() -> Option<String> {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, LocalFree},
        Security::{
            Authorization::ConvertSidToStringSidA, GetTokenInformation, TokenUser,
            SECURITY_MAX_SID_SIZE, TOKEN_QUERY, TOKEN_USER,
        },
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };
    #[repr(C)]
    struct UserInfo {
        user: TOKEN_USER,
        sid: [u8; SECURITY_MAX_SID_SIZE as usize],
    }
    let mut info = std::mem::MaybeUninit::<UserInfo>::uninit();
    let mut token = std::ptr::null_mut();
    let mut text = std::ptr::null_mut();
    let mut size = 0;
    // SAFETY: the aligned buffer fits TOKEN_USER and its inline SID. The SID
    // remains valid in that buffer after the query handle is closed.
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let ok = GetTokenInformation(
            token,
            TokenUser,
            info.as_mut_ptr().cast(),
            size_of::<UserInfo>() as u32,
            &mut size,
        );
        CloseHandle(token);
        if ok == 0 || ConvertSidToStringSidA((*info.as_ptr()).user.User.Sid, &mut text) == 0 {
            return None;
        }
        // String SIDs contain only ASCII. Copy before freeing the Win32 buffer.
        let sid = std::ffi::CStr::from_ptr(text.cast())
            .to_str()
            .ok()
            .map(str::to_owned);
        LocalFree(text.cast());
        sid
    }
}

#[cfg(not(windows))]
pub(crate) fn current_user_sid() -> Option<String> {
    None
}

#[cfg(all(windows, test))]
#[test]
fn native_task_sid_matches_existing_windows_tasks() {
    let previous =
        crate::ps::text("[System.Security.Principal.WindowsIdentity]::GetCurrent().User.Value")
            .unwrap();
    assert!(current_user_sid().is_some_and(|sid| sid == previous));
}

/// 本机**原生** CPU 架构（"x86_64" / "aarch64"）。
///
/// 不能用 `std::env::consts::ARCH`：那是编译期常量。CI 只出 x64 版本，
/// 在 ARM64 设备上靠系统模拟运行时也会报 x86_64，导致下载错误的安装包。
pub fn native_arch() -> &'static str {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, IsWow64Process2};
        let mut process_machine: u16 = 0;
        let mut native_machine: u16 = 0;
        // SAFETY: 传入当前进程伪句柄与两个有效的输出指针
        let ok = unsafe {
            IsWow64Process2(
                GetCurrentProcess(),
                &mut process_machine,
                &mut native_machine,
            )
        };
        if ok != 0 {
            match native_machine {
                0xAA64 => return "aarch64", // IMAGE_FILE_MACHINE_ARM64
                0x8664 => return "x86_64",  // IMAGE_FILE_MACHINE_AMD64
                _ => {}
            }
        }
        // 兜底：注册表里的系统环境变量是原生架构（不受进程模拟影响）
        if let Ok(v) = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE)
            .open_subkey("SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Environment")
            .and_then(|k| k.get_value::<String, _>("PROCESSOR_ARCHITECTURE"))
        {
            match v.trim().to_ascii_uppercase().as_str() {
                "ARM64" => return "aarch64",
                "AMD64" => return "x86_64",
                _ => {}
            }
        }
    }
    std::env::consts::ARCH
}

/// 目录所在卷对当前用户可用的剩余字节数；目录需已存在。
#[cfg(windows)]
pub fn free_bytes(dir: &std::path::Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut free: u64 = 0;
    // SAFETY: wide 以 NUL 结尾；不需要的输出参数传空指针（API 允许）
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(free)
}

#[cfg(not(windows))]
pub fn free_bytes(_dir: &std::path::Path) -> Option<u64> {
    None
}

/// 显式为主窗口绑定 Win32 大图标（`ICON_BIG`，用于 Windows 11 任务栏与 `Alt+Tab`）
/// 与小图标（`ICON_SMALL`，用于窗口标题栏），并同步写入窗口类 `GCLP_HICON` / `GCLP_HICONSM`。
///
/// 原因：Tauri / `tao` 在 Windows 上创建窗口时仅设置 `ICON_SMALL`，并在 `on_create` 中将
/// `ICON_BIG` 清零（`WM_SETICON(ICON_BIG, 0)`）且窗口类 `hIcon` 为 NULL，导致独立运行的
/// `.exe` 在部分 Windows 11 环境下任务栏退化为系统默认空窗口图标。
#[cfg(windows)]
pub fn apply_window_icon(window: &tauri::WebviewWindow) {
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, LoadImageW, SendMessageW, SetClassLongPtrW, GCLP_HICON, GCLP_HICONSM,
        ICON_BIG, ICON_SMALL, IMAGE_ICON, LR_DEFAULTCOLOR, LR_SHARED, SM_CXICON, SM_CXSMICON,
        SM_CYICON, SM_CYSMICON, WM_SETICON,
    };

    let Ok(hwnd) = window.hwnd() else { return };
    let hwnd_raw = hwnd.0;
    if hwnd_raw.is_null() {
        return;
    }

    // tauri-build 将 icons/icon.ico 以资源 ID 32512 (IDI_APPLICATION) 嵌入 PE .rsrc
    const APP_ICON_RES_ID: usize = 32512;

    // SAFETY: GetModuleHandleW(NULL) 获取当前进程模块句柄；LoadImageW 带 LR_SHARED 由系统托管生命周期；
    // SendMessageW / SetClassLongPtrW 针对有效主窗口句柄设置大小图标。
    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let res_name = APP_ICON_RES_ID as *const u16;

        let big_w = GetSystemMetrics(SM_CXICON).max(32);
        let big_h = GetSystemMetrics(SM_CYICON).max(32);
        let small_w = GetSystemMetrics(SM_CXSMICON).max(16);
        let small_h = GetSystemMetrics(SM_CYSMICON).max(16);

        let hicon_big = LoadImageW(
            hinst,
            res_name,
            IMAGE_ICON,
            big_w,
            big_h,
            LR_DEFAULTCOLOR | LR_SHARED,
        );
        let hicon_small = LoadImageW(
            hinst,
            res_name,
            IMAGE_ICON,
            small_w,
            small_h,
            LR_DEFAULTCOLOR | LR_SHARED,
        );

        if !hicon_big.is_null() {
            SendMessageW(hwnd_raw, WM_SETICON, ICON_BIG as usize, hicon_big as isize);
            SetClassLongPtrW(hwnd_raw, GCLP_HICON, hicon_big as isize);
        }
        if !hicon_small.is_null() {
            SendMessageW(
                hwnd_raw,
                WM_SETICON,
                ICON_SMALL as usize,
                hicon_small as isize,
            );
            SetClassLongPtrW(hwnd_raw, GCLP_HICONSM, hicon_small as isize);
        }
    }
}

#[cfg(not(windows))]
pub fn apply_window_icon(_window: &tauri::WebviewWindow) {}

/// 用系统默认浏览器打开受信任的 HTTPS 链接（直接调 Win32 `ShellExecuteW`，无黑框、零额外进程开销）。
#[cfg(windows)]
pub fn open_https_url(url: &str) -> Result<(), crate::errors::AppError> {
    use crate::errors::AppError;
    use crate::i18n::pick;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    if !url.starts_with("https://") {
        return Err(AppError::new(
            "BAD_URL",
            pick("仅允许打开 HTTPS 链接", "Only HTTPS URLs are allowed"),
            url,
        ));
    }
    let op: Vec<u16> = std::ffi::OsStr::new("open")
        .encode_wide()
        .chain(Some(0))
        .collect();
    let target: Vec<u16> = std::ffi::OsStr::new(url)
        .encode_wide()
        .chain(Some(0))
        .collect();
    // SAFETY: op 与 target 均以 NUL 结尾；无父窗口句柄与额外参数时传空指针（API 允许）
    let ret = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            op.as_ptr(),
            target.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if (ret as isize) <= 32 {
        return Err(AppError::new(
            "OPEN_URL_FAILED",
            pick("无法打开系统浏览器", "Unable to open default browser"),
            format!("ShellExecuteW code {}", ret as isize),
        ));
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn open_https_url(url: &str) -> Result<(), crate::errors::AppError> {
    let _ = url;
    Err(crate::errors::AppError::new(
        "UNSUPPORTED_OS",
        crate::i18n::pick(
            "仅支持在 Windows 上打开外部链接",
            "Opening external links is only supported on Windows",
        ),
        "",
    ))
}

/// 在 Windows 资源管理器中打开指定本地文件夹。
#[cfg(windows)]
pub fn open_local_dir(dir: &std::path::Path) -> Result<(), crate::errors::AppError> {
    use crate::errors::AppError;
    use crate::i18n::pick;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let op: Vec<u16> = std::ffi::OsStr::new("explore")
        .encode_wide()
        .chain(Some(0))
        .collect();
    let target: Vec<u16> = dir.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: op 与 target 均以 NUL 结尾；打开文件夹传空父窗口句柄合法
    let ret = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            op.as_ptr(),
            target.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if (ret as isize) <= 32 {
        return Err(AppError::new(
            "OPEN_DIR_FAILED",
            pick("无法打开文件夹", "Unable to open folder"),
            format!("ShellExecuteW code {}", ret as isize),
        ));
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn open_local_dir(_dir: &std::path::Path) -> Result<(), crate::errors::AppError> {
    Err(crate::errors::AppError::new(
        "UNSUPPORTED_OS",
        crate::i18n::pick(
            "仅支持在 Windows 上打开文件夹",
            "Opening folders is only supported on Windows",
        ),
        "",
    ))
}

/// 在 Windows 资源管理器中打开所在目录并高亮选中指定本地普通文件。
#[cfg(windows)]
pub fn reveal_local_file(path: &std::path::Path) -> Result<(), crate::errors::AppError> {
    use crate::errors::AppError;
    use crate::i18n::pick;
    use std::os::windows::process::CommandExt;

    if !std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file()) {
        return Err(AppError::new(
            "FILE_NOT_FOUND",
            pick(
                "找不到已下载的安装文件",
                "Downloaded installer file not found",
            ),
            path.display().to_string(),
        ));
    }
    let display = path.to_string_lossy();
    if !display.contains('"') && !display.contains('\0') {
        let mut cmd = std::process::Command::new("explorer.exe");
        cmd.raw_arg(format!("/select,\"{display}\""));
        if cmd.spawn().is_ok() {
            return Ok(());
        }
    }
    if let Some(parent) = path.parent() {
        return open_local_dir(parent);
    }
    Err(AppError::new(
        "OPEN_DIR_FAILED",
        pick("无法打开文件夹", "Unable to open folder"),
        "",
    ))
}

#[cfg(not(windows))]
pub fn reveal_local_file(_path: &std::path::Path) -> Result<(), crate::errors::AppError> {
    Err(crate::errors::AppError::new(
        "UNSUPPORTED_OS",
        crate::i18n::pick(
            "仅支持在 Windows 上打开文件夹",
            "Opening folders is only supported on Windows",
        ),
        "",
    ))
}

#[cfg(any(windows, test))]
pub(crate) fn is_chatgpt_package_path(path: &str) -> bool {
    path.to_ascii_lowercase()
        .contains("\\windowsapps\\openai.codex_")
}

#[cfg(windows)]
fn process_session(pid: u32) -> Option<u32> {
    use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    let mut session = 0;
    // SAFETY: session 是有效的可写 DWORD，查询失败时不使用其值。
    let ok = unsafe { ProcessIdToSessionId(pid, &mut session) };
    (ok != 0).then_some(session)
}

#[cfg(any(windows, test))]
fn matches_launch_session(path: &str, actual: Option<u32>, expected: u32) -> bool {
    actual == Some(expected)
        && path
            .split('\\')
            .any(|part| crate::install::parse_chatgpt_package_full_name(part).is_some())
}

/// 启动确认只接受当前桌面会话的官方包。连续两次观察到进程，减少瞬间退出导致的误判。
#[cfg(windows)]
pub(crate) fn confirm_chatgpt_launch() -> bool {
    use std::time::{Duration, Instant};
    let Some(session) = process_session(std::process::id()) else {
        return false;
    };
    let deadline = Instant::now() + Duration::from_secs(8);
    let interval = Duration::from_millis(250);
    let mut seen = false;
    loop {
        let running = scan_chatgpt_processes(Some(session)) == Some(true);
        if running && seen {
            return true;
        }
        seen = running;
        if deadline.saturating_duration_since(Instant::now()) < interval {
            return false;
        }
        std::thread::sleep(interval);
    }
}

/// 原生枚举系统进程路径，判断官方 ChatGPT (`OpenAI.Codex_*`) 是否正在运行（约 1ms，避免 PowerShell 冷启动）。
/// 快照创建失败返回 `None`，由调用方回退处理。
#[cfg(windows)]
pub fn is_chatgpt_running() -> Option<bool> {
    // 安装前仍需检查所有会话，避免忽略其他用户正在使用的应用。
    scan_chatgpt_processes(None)
}

#[cfg(windows)]
fn scan_chatgpt_processes(session: Option<u32>) -> Option<bool> {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    struct HandleGuard(HANDLE);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            // SAFETY: 仅包裹有效句柄，作用域结束自动释放
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    // SAFETY: TH32CS_SNAPPROCESS 获取进程快照，第二个参数对进程快照忽略传 0
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snap.is_null() || snap == INVALID_HANDLE_VALUE {
        return None;
    }
    let _snap_guard = HandleGuard(snap);

    // SAFETY: POD 结构体清零后按要求填入 dwSize
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;

    // SAFETY: snap 有效且 entry.dwSize 已正确初始化
    if unsafe { Process32FirstW(snap, &mut entry) } == 0 {
        return None;
    }

    let mut buf = [0u16; 1024];
    loop {
        let pid = entry.th32ProcessID;
        if pid > 4 {
            // SAFETY: 以最小只读权限打开进程以读取可执行文件路径
            let hproc = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
            if !hproc.is_null() {
                let _proc_guard = HandleGuard(hproc);
                let mut len = buf.len() as u32;
                // SAFETY: hproc 有效，buf 容量通过 len 传入并接收实际字符数
                let ok =
                    unsafe { QueryFullProcessImageNameW(hproc, 0, buf.as_mut_ptr(), &mut len) };
                if ok != 0 && (len as usize) <= buf.len() {
                    let path = String::from_utf16_lossy(&buf[..len as usize]);
                    if is_chatgpt_package_path(&path)
                        && session
                            .is_none_or(|s| matches_launch_session(&path, process_session(pid), s))
                    {
                        return Some(true);
                    }
                }
            }
        }
        // SAFETY: 继续读取下一条进程记录
        if unsafe { Process32NextW(snap, &mut entry) } == 0 {
            break;
        }
    }
    Some(false)
}

#[cfg(not(windows))]
pub fn is_chatgpt_running() -> Option<bool> {
    None
}

#[cfg(test)]
mod tests {
    use super::{is_chatgpt_package_path, matches_launch_session};

    #[test]
    fn launch_requires_the_expected_publisher_and_known_current_session() {
        let path =
            r"D:\WindowsApps\OpenAI.Codex_26.1007.2314.0_arm64__2p2nqsd0c76g0\app\ChatGPT.exe";
        assert!(matches_launch_session(path, Some(4), 4));
        assert!(!matches_launch_session(path, Some(3), 4));
        assert!(!matches_launch_session(path, None, 4));
        assert!(!matches_launch_session(
            &path.replace("2p2nqsd0c76g0", "other"),
            Some(4),
            4
        ));
    }

    #[test]
    fn matches_windowsapps_package_path() {
        assert!(is_chatgpt_package_path(
            r"C:\Program Files\WindowsApps\OpenAI.Codex_1.2025.301.0_x64__2p2nqsd0c76g0\app\ChatGPT.exe"
        ));
        assert!(is_chatgpt_package_path(
            r"D:\WindowsApps\openai.codex_26.1007.2314.0_arm64__2p2nqsd0c76g0\app\codex.exe"
        ));
        assert!(!is_chatgpt_package_path(
            r"C:\Users\demo\Downloads\chatgpt-installer.exe"
        ));
    }
}
