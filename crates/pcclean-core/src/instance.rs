//! Single-instance lock: the same named mutex the script uses (`Global\PcClean`), so the script, the
//! CLI and the app never clean at the same time.

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows_sys::Win32::System::Threading::{
    CreateMutexExW, MUTEX_MODIFY_STATE, ReleaseMutex, SYNCHRONIZATION_SYNCHRONIZE, WaitForSingleObject,
};

pub const LOCK_NAME: &str = r"Global\PcClean";

pub struct InstanceLock(HANDLE);

// SAFETY: a mutex handle can be used and closed from any thread.
unsafe impl Send for InstanceLock {}

impl Drop for InstanceLock {
    fn drop(&mut self) {
        // SAFETY: the handle is owned by this value and was acquired by this process.
        unsafe {
            ReleaseMutex(self.0);
            CloseHandle(self.0);
        }
    }
}

/// Takes the named lock. `None` if another run holds it (or it belongs to an elevated run this
/// process cannot open). A lock left by a crashed run ("abandoned") is taken over.
pub fn acquire(name: &str) -> Option<InstanceLock> {
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    // Ask only for wait + release rights: a mutex created by an elevated run grants a normal user
    // those but not full access, and CreateMutexW (full access) would then fail although the lock
    // is free. .NET's Mutex, used by the script, does the same.
    // SAFETY: valid null-terminated name; null security attributes.
    let h = unsafe {
        CreateMutexExW(
            std::ptr::null(),
            wide.as_ptr(),
            0,
            SYNCHRONIZATION_SYNCHRONIZE | MUTEX_MODIFY_STATE,
        )
    };
    if h.is_null() {
        return None;
    }
    // SAFETY: h is a valid mutex handle.
    let r = unsafe { WaitForSingleObject(h, 0) };
    if r == WAIT_OBJECT_0 || r == WAIT_ABANDONED {
        Some(InstanceLock(h))
    } else {
        // SAFETY: h is valid and not owned.
        unsafe { CloseHandle(h) };
        None
    }
}

#[cfg(test)]
mod tests {
    use super::acquire;

    #[test]
    fn second_holder_is_refused_until_release() {
        let name = format!(r"Local\PcCleanTest-{}", std::process::id());
        let first = acquire(&name).expect("first lock");
        let n2 = name.clone();
        // Mutexes are re-entrant per thread, so the competing attempt must come from another thread.
        let busy = std::thread::spawn(move || acquire(&n2).is_none()).join().unwrap();
        assert!(busy, "second holder should be refused");
        drop(first);
        let n3 = name.clone();
        let free = std::thread::spawn(move || acquire(&n3).is_some()).join().unwrap();
        assert!(free, "lock should be free after release");
    }

    #[test]
    fn abandoned_lock_is_taken_over() {
        let name = format!(r"Local\PcCleanAbandon-{}", std::process::id());
        let n1 = name.clone();
        // A thread that exits while owning the mutex abandons it.
        std::thread::spawn(move || std::mem::forget(acquire(&n1).expect("lock")))
            .join()
            .unwrap();
        let n2 = name.clone();
        let taken = std::thread::spawn(move || acquire(&n2).is_some()).join().unwrap();
        assert!(taken);
    }
}
