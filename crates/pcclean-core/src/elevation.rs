//! Administrator relaunch (UAC) and the different-account guard.

use std::path::Path;

use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::UI::Shell::{SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

/// Windows error when the user declines the UAC prompt.
pub const ERROR_CANCELLED: u32 = 1223;

/// True if an elevated relaunch runs as a different account than the one that started it. Per-user
/// folders would then point at the wrong profile, so the run must do nothing.
pub fn different_account(
    elevated_child: bool,
    original_sid: Option<&str>,
    current_sid: Option<&str>,
) -> bool {
    match (elevated_child, original_sid) {
        (true, Some(orig)) if !orig.is_empty() => Some(orig) != current_sid,
        _ => false,
    }
}

/// Quotes one argument for a Windows command line (CommandLineToArgvW rules).
pub fn quote_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
        return arg.to_string();
    }
    let mut out = String::from("\"");
    let mut backslashes = 0;
    for c in arg.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                out.push_str(&"\\".repeat(backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            _ => {
                out.push_str(&"\\".repeat(backslashes));
                out.push(c);
                backslashes = 0;
            }
        }
    }
    out.push_str(&"\\".repeat(backslashes * 2));
    out.push('"');
    out
}

/// Starts `exe` again through UAC with `args`. `Err(ERROR_CANCELLED)` when the user declines.
pub fn relaunch_elevated(exe: &Path, args: &[String]) -> Result<(), u32> {
    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
    let file = wide(&exe.to_string_lossy());
    let verb = wide("runas");
    let params = wide(&args.iter().map(|a| quote_arg(a)).collect::<Vec<_>>().join(" "));
    let mut sei = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC,
        lpVerb: verb.as_ptr(),
        lpFile: file.as_ptr(),
        lpParameters: params.as_ptr(),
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
    use super::*;

    #[test]
    fn guard_blocks_only_a_different_account() {
        assert!(different_account(true, Some("S-1-5-21-1"), Some("S-1-5-21-2")));
        assert!(different_account(true, Some("S-1-5-21-1"), None));
        assert!(!different_account(true, Some("S-1-5-21-1"), Some("S-1-5-21-1")));
        assert!(!different_account(false, Some("S-1-5-21-1"), Some("S-1-5-21-2")));
        assert!(!different_account(true, None, Some("S-1-5-21-2")));
        assert!(!different_account(true, Some(""), Some("S-1-5-21-2")));
    }

    #[test]
    fn quotes_like_command_line_to_argv() {
        assert_eq!(quote_arg("--apply"), "--apply");
        assert_eq!(quote_arg("Dism,Wsl"), "Dism,Wsl");
        assert_eq!(quote_arg(""), "\"\"");
        assert_eq!(quote_arg(r"C:\Program Files\x"), r#""C:\Program Files\x""#);
        assert_eq!(quote_arg(r"a b\"), r#""a b\\""#);
        assert_eq!(quote_arg(r#"say "hi""#), r#""say \"hi\"""#);
    }
}
