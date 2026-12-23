//! Tauri's Windows single-instance plugin uses the existence of the session's
//! named mutex. A resumed GUI waits for the parent to exit. CLI writers fail fast.
use crate::errors::AppError;
use crate::i18n::{current_lang, pick, window_title};
use std::os::windows::io::{FromRawHandle, OwnedHandle};
use std::ptr::null_mut;
use std::time::{Duration, Instant};
use windows_sys::Win32::{
    Foundation::{GetLastError, LocalFree, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS},
    Security::{
        Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1},
        SECURITY_ATTRIBUTES,
    },
    System::Threading::CreateMutexW,
    UI::WindowsAndMessaging::{MessageBoxW, MB_ICONWARNING, MB_OK},
};

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}

pub fn writer_lock(id: &str, wait: Duration) -> Result<OwnedHandle, AppError> {
    let name = wide(&format!("{id}-sim"));
    // CreateMutexW requests full access to existing objects. The plugin only
    // detects ERROR_ALREADY_EXISTS, so medium-integrity interactive callers
    // must be able to open a mutex created by a different elevated account.
    let sddl = wide("D:(A;;GA;;;IU)(A;;GA;;;BA)(A;;GA;;;SY)S:(ML;;NW;;;ME)");
    let mut descriptor = null_mut();
    // SAFETY: the string is NUL terminated and the system allocates the descriptor.
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            null_mut(),
        )
    } == 0
    {
        return Err(AppError::busy());
    }
    let attributes = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor,
        bInheritHandle: 0,
    };
    let start = Instant::now();
    let result = loop {
        // SAFETY: attributes and name stay valid for this call. Read status
        // immediately, before any other Win32 operation can overwrite it.
        let (handle, status) = unsafe {
            let handle = CreateMutexW(&attributes, 0, name.as_ptr());
            (handle, GetLastError())
        };
        if !handle.is_null() {
            // SAFETY: each successful call returns one owned kernel handle.
            let guard = unsafe { OwnedHandle::from_raw_handle(handle) };
            if status != ERROR_ALREADY_EXISTS {
                break Ok(guard);
            }
            // Close duplicate handles before waiting for the old object to vanish.
        } else if status != ERROR_ACCESS_DENIED {
            break Err(AppError::busy());
        }
        let remaining = wait.saturating_sub(start.elapsed());
        if remaining.is_zero() {
            break Err(AppError::busy());
        }
        std::thread::sleep(remaining.min(Duration::from_millis(100)));
    };
    // SAFETY: the allocation is no longer referenced after CreateMutexW returns.
    unsafe { LocalFree(descriptor) };
    result
}

pub fn show_busy() {
    let message = wide(pick(
        "无法接管安装任务。请关闭其他安装助手窗口后重试。",
        "Cannot resume this task. Close other installer windows and try again.",
    ));
    let title = wide(window_title(current_lang()));
    // SAFETY: both strings are NUL terminated and remain alive during the dialog.
    unsafe {
        MessageBoxW(
            null_mut(),
            message.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONWARNING,
        )
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resume_waits_for_parent_and_excludes_other_writers_until_exit() {
        let id = format!("installer-lock-test-{}", std::process::id());
        let parent = writer_lock(&id, Duration::ZERO).unwrap();
        assert_eq!(
            writer_lock(&id, Duration::from_millis(30))
                .unwrap_err()
                .code,
            "BUSY"
        );
        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            drop(parent);
        });
        let resumed = writer_lock(&id, Duration::from_secs(2)).unwrap();
        release.join().unwrap();
        assert_eq!(writer_lock(&id, Duration::ZERO).unwrap_err().code, "BUSY");
        drop(resumed);
        assert!(writer_lock(&id, Duration::ZERO).is_ok());
    }
}
