//! Opening a folder in Explorer or a file in its default app.

use std::path::Path;

use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::UI::Shell::{
    SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

/// Opens `path` like a double-click in Explorer. `Err` carries the Windows error code; no error
/// dialog is shown.
pub fn open_path(path: &Path) -> Result<(), u32> {
    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
    let file = wide(&path.to_string_lossy());
    let verb = wide("open");
    let mut sei = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpVerb: verb.as_ptr(),
        lpFile: file.as_ptr(),
        nShow: SW_SHOWNORMAL,
        ..Default::default()
    };
    // SAFETY: all strings are null-terminated and outlive the call.
    if unsafe { ShellExecuteExW(&mut sei) } == 0 {
        Err(unsafe { GetLastError() })
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn missing_path_is_an_error_without_a_dialog() {
        let t = tempfile::tempdir().unwrap();
        assert!(super::open_path(&t.path().join("does-not-exist")).is_err());
    }
}
