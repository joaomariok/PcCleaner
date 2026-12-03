//! The real [`Sys`]: Win32 calls and child processes.

use std::fs;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

use windows_sys::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HANDLE, INVALID_HANDLE_VALUE, LocalFree};
use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows_sys::Win32::Security::{
    GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_USER, TokenElevation, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_READONLY, GetDiskFreeSpaceExW, GetDriveTypeW, GetFileAttributesW, GetLogicalDrives,
    INVALID_FILE_ATTRIBUTES, SetFileAttributesW,
};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_SET_VALUE, KEY_WOW64_64KEY, REG_DWORD,
    REG_EXPAND_SZ, REG_SZ, RegCloseKey, RegDeleteValueW, RegEnumKeyExW, RegEnumValueW, RegOpenKeyExW,
    RegSetValueExW,
};
use windows_sys::Win32::System::Services::{
    CloseServiceHandle, ControlService, OpenSCManagerW, OpenServiceW, QueryServiceStatus, SC_MANAGER_CONNECT,
    SERVICE_CONTROL_STOP, SERVICE_QUERY_STATUS, SERVICE_RUNNING, SERVICE_START, SERVICE_STATUS, SERVICE_STOP,
    SERVICE_STOPPED, StartServiceW,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows_sys::Win32::UI::Shell::{
    FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING,
    FOLDERID_Downloads, SHFILEOPSTRUCTW, SHFileOperationW, SHGetKnownFolderPath,
};

use crate::sys::{CmdOutput, Drive, DriveKind, Hive, RegValues, Sys};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_FIXED: u32 = 3;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn wide_path(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain(std::iter::once(0)).collect()
}

/// Reads a null-terminated UTF-16 string.
///
/// # Safety
/// `p` must point to a valid null-terminated UTF-16 string.
unsafe fn from_wide_ptr(p: *const u16) -> String {
    let mut n = 0;
    // SAFETY: guaranteed by the caller.
    unsafe {
        while *p.add(n) != 0 {
            n += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
    }
}

fn from_wide_buf(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

fn hive_handle(h: Hive) -> HKEY {
    match h {
        Hive::CurrentUser => HKEY_CURRENT_USER,
        Hive::LocalMachine => HKEY_LOCAL_MACHINE,
    }
}

struct RegKey(HKEY);

impl RegKey {
    fn open(hive: Hive, path: &str, access: u32) -> Option<RegKey> {
        let mut h: HKEY = std::ptr::null_mut();
        let p = wide(path);
        // SAFETY: valid null-terminated path and out-pointer.
        let rc = unsafe { RegOpenKeyExW(hive_handle(hive), p.as_ptr(), 0, access | KEY_WOW64_64KEY, &mut h) };
        (rc == ERROR_SUCCESS).then_some(RegKey(h))
    }

    fn subkey_names(&self) -> Vec<String> {
        let mut names = Vec::new();
        for i in 0u32.. {
            let mut buf = [0u16; 256];
            let mut len = buf.len() as u32;
            // SAFETY: buffer and length describe valid memory.
            let rc = unsafe {
                RegEnumKeyExW(
                    self.0,
                    i,
                    buf.as_mut_ptr(),
                    &mut len,
                    std::ptr::null(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            };
            if rc != ERROR_SUCCESS {
                break;
            }
            names.push(String::from_utf16_lossy(&buf[..len as usize]));
        }
        names
    }

    fn string_values(&self) -> RegValues {
        let mut out = RegValues::new();
        for i in 0u32.. {
            let mut name = [0u16; 16_384];
            let mut name_len = name.len() as u32;
            let mut data = vec![0u8; 64 * 1024];
            let mut data_len = data.len() as u32;
            let mut kind = 0u32;
            // SAFETY: buffers and lengths describe valid memory.
            let rc = unsafe {
                RegEnumValueW(
                    self.0,
                    i,
                    name.as_mut_ptr(),
                    &mut name_len,
                    std::ptr::null(),
                    &mut kind,
                    data.as_mut_ptr(),
                    &mut data_len,
                )
            };
            if rc != ERROR_SUCCESS {
                break;
            }
            if kind == REG_SZ || kind == REG_EXPAND_SZ {
                let units: Vec<u16> = data[..data_len as usize]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| u16::from_le_bytes(*c))
                    .collect();
                out.insert(
                    String::from_utf16_lossy(&name[..name_len as usize]),
                    from_wide_buf(&units),
                );
            }
        }
        out
    }
}

impl Drop for RegKey {
    fn drop(&mut self) {
        // SAFETY: the key was opened by RegOpenKeyExW.
        unsafe { RegCloseKey(self.0) };
    }
}

struct ScHandle(windows_sys::Win32::System::Services::SC_HANDLE);

impl Drop for ScHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: opened by OpenSCManagerW / OpenServiceW.
            unsafe { CloseServiceHandle(self.0) };
        }
    }
}

fn open_service(name: &str, access: u32) -> Result<(ScHandle, ScHandle), String> {
    // SAFETY: null machine/database names select the local SCM.
    let scm = ScHandle(unsafe { OpenSCManagerW(std::ptr::null(), std::ptr::null(), SC_MANAGER_CONNECT) });
    if scm.0.is_null() {
        return Err(io::Error::last_os_error().to_string());
    }
    let n = wide(name);
    // SAFETY: valid SCM handle and name.
    let svc = ScHandle(unsafe { OpenServiceW(scm.0, n.as_ptr(), access) });
    if svc.0.is_null() {
        return Err(io::Error::last_os_error().to_string());
    }
    Ok((scm, svc))
}

fn service_state(svc: &ScHandle) -> Option<u32> {
    let mut st: SERVICE_STATUS = unsafe { std::mem::zeroed() };
    // SAFETY: valid service handle and out-struct.
    (unsafe { QueryServiceStatus(svc.0, &mut st) } != 0).then_some(st.dwCurrentState)
}

fn token() -> Option<HANDLE> {
    let mut h: HANDLE = std::ptr::null_mut();
    // SAFETY: pseudo handle of the current process; out-pointer.
    (unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut h) } != 0).then_some(h)
}

fn clear_readonly(path: &Path) {
    let w = wide_path(path);
    // SAFETY: valid null-terminated path.
    unsafe {
        let attrs = GetFileAttributesW(w.as_ptr());
        if attrs != INVALID_FILE_ATTRIBUTES && attrs & FILE_ATTRIBUTE_READONLY != 0 {
            SetFileAttributesW(w.as_ptr(), attrs & !FILE_ATTRIBUTE_READONLY);
        }
    }
}

fn split_lines(bytes: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(bytes)
        .lines()
        .map(|l| l.trim_end_matches('\r').to_string())
        .collect()
}

fn run_command(exe: &Path, args: &[String]) -> CmdOutput {
    let result = Command::new(exe)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    match result {
        Ok(o) => CmdOutput {
            code: o.status.code().unwrap_or(-1),
            stdout: split_lines(&o.stdout),
            stderr: split_lines(&o.stderr),
        },
        Err(e) => CmdOutput::failed(-1, &format!("could not start {}: {e}", exe.display())),
    }
}

#[derive(Default)]
pub struct WindowsSys;

impl Sys for WindowsSys {
    fn env(&self, key: &str) -> Option<String> {
        std::env::var(key).ok()
    }

    fn now(&self) -> SystemTime {
        SystemTime::now()
    }

    fn is_admin(&self) -> bool {
        let Some(h) = token() else { return false };
        let mut e = TOKEN_ELEVATION::default();
        let mut len = 0u32;
        // SAFETY: valid token handle and a correctly sized out-struct.
        let ok = unsafe {
            GetTokenInformation(
                h,
                TokenElevation,
                (&mut e as *mut TOKEN_ELEVATION).cast(),
                size_of::<TOKEN_ELEVATION>() as u32,
                &mut len,
            )
        };
        // SAFETY: handle from OpenProcessToken.
        unsafe { CloseHandle(h) };
        ok != 0 && e.TokenIsElevated != 0
    }

    fn user_sid(&self) -> Option<String> {
        let h = token()?;
        let mut len = 0u32;
        // SAFETY: size query with a null buffer, then a buffer of that size.
        unsafe { GetTokenInformation(h, TokenUser, std::ptr::null_mut(), 0, &mut len) };
        let mut buf = vec![0u64; (len as usize).div_ceil(8)];
        let ok = unsafe { GetTokenInformation(h, TokenUser, buf.as_mut_ptr().cast(), len, &mut len) };
        unsafe { CloseHandle(h) };
        if ok == 0 {
            return None;
        }
        // SAFETY: the buffer holds a TOKEN_USER (8-byte aligned).
        let tu = unsafe { &*(buf.as_ptr() as *const TOKEN_USER) };
        let mut s: *mut u16 = std::ptr::null_mut();
        if unsafe { ConvertSidToStringSidW(tu.User.Sid, &mut s) } == 0 {
            return None;
        }
        // SAFETY: s is a LocalAlloc'd null-terminated string.
        let out = unsafe { from_wide_ptr(s) };
        unsafe { LocalFree(s.cast()) };
        Some(out)
    }

    fn process_names(&self) -> Vec<String> {
        let mut names = Vec::new();
        // SAFETY: snapshot of all processes; entries read into a correctly sized struct.
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap == INVALID_HANDLE_VALUE {
                return names;
            }
            let mut e = PROCESSENTRY32W {
                dwSize: size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            let mut ok = Process32FirstW(snap, &mut e);
            while ok != 0 {
                let exe = from_wide_buf(&e.szExeFile);
                let name = match exe
                    .len()
                    .checked_sub(4)
                    .and_then(|i| exe.get(i..).map(|ext| (i, ext)))
                {
                    Some((i, ext)) if ext.eq_ignore_ascii_case(".exe") => exe[..i].to_string(),
                    _ => exe,
                };
                names.push(name);
                ok = Process32NextW(snap, &mut e);
            }
            CloseHandle(snap);
        }
        names
    }

    fn find_on_path(&self, names: &[&str]) -> Option<PathBuf> {
        let path = std::env::var_os("PATH")?;
        for n in names {
            for dir in std::env::split_paths(&path) {
                let candidate = dir.join(n);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
        None
    }

    fn reg_key_exists(&self, hive: Hive, path: &str) -> bool {
        RegKey::open(hive, path, KEY_READ).is_some()
    }

    fn reg_subkeys(&self, hive: Hive, path: &str) -> Vec<(String, RegValues)> {
        let Some(key) = RegKey::open(hive, path, KEY_READ) else {
            return Vec::new();
        };
        key.subkey_names()
            .into_iter()
            .map(|n| {
                let values = RegKey::open(hive, &format!(r"{path}\{n}"), KEY_READ)
                    .map(|k| k.string_values())
                    .unwrap_or_default();
                (n, values)
            })
            .collect()
    }

    fn service_running(&self, name: &str) -> bool {
        open_service(name, SERVICE_QUERY_STATUS)
            .ok()
            .and_then(|(_, s)| service_state(&s))
            == Some(SERVICE_RUNNING)
    }

    fn downloads_dir(&self) -> Option<PathBuf> {
        let mut p: *mut u16 = std::ptr::null_mut();
        // SAFETY: known-folder GUID, default flags, current user; the result is freed below.
        let hr = unsafe { SHGetKnownFolderPath(&FOLDERID_Downloads, 0, std::ptr::null_mut(), &mut p) };
        let out = (hr >= 0 && !p.is_null()).then(|| PathBuf::from(unsafe { from_wide_ptr(p) }));
        if !p.is_null() {
            unsafe { CoTaskMemFree(p.cast()) };
        }
        out
    }

    fn drives(&self) -> Vec<Drive> {
        // SAFETY: no arguments.
        let mask = unsafe { GetLogicalDrives() };
        (0..26u8)
            .filter(|i| mask & (1 << i) != 0)
            .map(|i| {
                let root = PathBuf::from(format!("{}:\\", (b'A' + i) as char));
                let w = wide_path(&root);
                // SAFETY: valid root path.
                let kind = match unsafe { GetDriveTypeW(w.as_ptr()) } {
                    DRIVE_FIXED => DriveKind::Fixed,
                    DRIVE_REMOVABLE => DriveKind::Removable,
                    _ => DriveKind::Other,
                };
                let free = if kind == DriveKind::Other {
                    None
                } else {
                    self.free_space(&root)
                };
                Drive { root, kind, free }
            })
            .collect()
    }

    fn free_space(&self, root: &Path) -> Option<u64> {
        let w = wide_path(root);
        let mut free = 0u64;
        // SAFETY: valid path; optional out-pointers may be null.
        let ok =
            unsafe { GetDiskFreeSpaceExW(w.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
        (ok != 0).then_some(free)
    }

    fn sleep(&self, duration: Duration) {
        std::thread::sleep(duration);
    }

    fn query(&self, exe: &Path, args: &[String]) -> CmdOutput {
        run_command(exe, args)
    }

    fn run_change(&self, exe: &Path, args: &[String]) -> CmdOutput {
        run_command(exe, args)
    }

    fn diskpart(&self, lines: &[String]) -> CmdOutput {
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let script =
            std::env::temp_dir().join(format!("pcclean-diskpart-{}-{nonce}.txt", std::process::id()));
        if let Err(e) = fs::write(&script, lines.join("\r\n") + "\r\n") {
            return CmdOutput::failed(-1, &format!("could not write diskpart script: {e}"));
        }
        let out = run_command(
            Path::new("diskpart.exe"),
            &["/s".to_string(), script.to_string_lossy().into_owned()],
        );
        let _ = fs::remove_file(&script);
        out
    }

    fn delete_file(&self, path: &Path) -> io::Result<()> {
        clear_readonly(path);
        fs::remove_file(path)
    }

    fn delete_dir(&self, path: &Path) -> io::Result<()> {
        clear_readonly(path);
        fs::remove_dir(path)
    }

    fn recycle(&self, path: &Path) -> i32 {
        // The list must end with two nulls.
        let mut from = wide_path(path);
        from.push(0);
        let mut op = SHFILEOPSTRUCTW {
            hwnd: std::ptr::null_mut(),
            wFunc: FO_DELETE,
            pFrom: from.as_ptr(),
            pTo: std::ptr::null(),
            // FOF_WANTNUKEWARNING is kept on purpose: if a file is too big for the bin, Windows asks
            // instead of silently deleting it for good.
            fFlags: (FOF_SILENT | FOF_NOCONFIRMATION | FOF_ALLOWUNDO | FOF_NOERRORUI | FOF_WANTNUKEWARNING)
                as u16,
            fAnyOperationsAborted: 0,
            hNameMappings: std::ptr::null_mut(),
            lpszProgressTitle: std::ptr::null(),
        };
        // SAFETY: op is fully initialised and `from` outlives the call.
        let rc = unsafe { SHFileOperationW(&mut op) };
        if rc == 0 && op.fAnyOperationsAborted != 0 {
            -1
        } else {
            rc
        }
    }

    fn stop_service(&self, name: &str) -> Result<(), String> {
        let (_scm, svc) = open_service(name, SERVICE_STOP | SERVICE_QUERY_STATUS)?;
        let mut st: SERVICE_STATUS = unsafe { std::mem::zeroed() };
        // SAFETY: valid service handle and out-struct.
        if unsafe { ControlService(svc.0, SERVICE_CONTROL_STOP, &mut st) } == 0 {
            let err = io::Error::last_os_error();
            if service_state(&svc) != Some(SERVICE_STOPPED) {
                return Err(err.to_string());
            }
        }
        let deadline = Instant::now() + Duration::from_secs(60);
        while Instant::now() < deadline {
            if service_state(&svc) == Some(SERVICE_STOPPED) {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        Err(format!("service {name} did not stop within 60 s"))
    }

    fn start_service(&self, name: &str) {
        if let Ok((_scm, svc)) = open_service(name, SERVICE_START) {
            // SAFETY: valid service handle, no arguments.
            unsafe { StartServiceW(svc.0, 0, std::ptr::null()) };
        }
    }

    fn reg_set_dword(&self, hive: Hive, path: &str, name: &str, value: u32) -> io::Result<()> {
        let key = RegKey::open(hive, path, KEY_SET_VALUE).ok_or_else(io::Error::last_os_error)?;
        let n = wide(name);
        let data = value.to_le_bytes();
        // SAFETY: valid key, name and 4-byte data.
        let rc = unsafe { RegSetValueExW(key.0, n.as_ptr(), 0, REG_DWORD, data.as_ptr(), 4) };
        if rc == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(io::Error::from_raw_os_error(rc as i32))
        }
    }

    fn reg_delete_value(&self, hive: Hive, path: &str, name: &str) {
        if let Some(key) = RegKey::open(hive, path, KEY_SET_VALUE) {
            let n = wide(name);
            // SAFETY: valid key and name.
            unsafe { RegDeleteValueW(key.0, n.as_ptr()) };
        }
    }
}
