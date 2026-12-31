//! Thin wrappers around the few file system calls we need. None of them requires admin rights.

use super::base::Volume;
use std::ffi::c_void;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::DeviceIoControl;
use windows::core::PCWSTR;

pub struct Handle(pub HANDLE);
// SAFETY: kernel handles may be used from any thread.
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}
impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: we own the handle.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

pub fn open_dir(path: &[u16], access: u32) -> Option<Handle> {
    debug_assert_eq!(path.last(), Some(&0));
    // SAFETY: `path` is NUL-terminated.
    unsafe {
        CreateFileW(
            PCWSTR(path.as_ptr()),
            access,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            None,
        )
    }
    .ok()
    .map(Handle)
}

pub fn root_path(letter: u8) -> Vec<u16> {
    format!("\\\\?\\{}:\\\0", letter as char).encode_utf16().collect()
}

pub fn open_root(letter: u8) -> Option<Handle> {
    open_dir(&root_path(letter), 0)
}

pub fn file_id(h: &Handle) -> u64 {
    let mut i = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: valid handle and out pointer.
    match unsafe { GetFileInformationByHandle(h.0, &mut i) } {
        Ok(()) => (i.nFileIndexHigh as u64) << 32 | i.nFileIndexLow as u64,
        Err(_) => 0,
    }
}

pub struct Journal {
    pub id: u64,
    pub first: i64,
    pub next: i64,
}

pub fn query_journal(root: &Handle) -> Option<Journal> {
    const FSCTL_QUERY_USN_JOURNAL: u32 = 0x0009_00F4;
    let mut out = [0u64; 10];
    let mut got = 0;
    // SAFETY: the buffer is large enough for USN_JOURNAL_DATA_V0..V2.
    unsafe { DeviceIoControl(root.0, FSCTL_QUERY_USN_JOURNAL, None, 0, Some(out.as_mut_ptr() as *mut c_void), 80, Some(&mut got), None) }
        .ok()?;
    (got >= 56).then_some(Journal { id: out[0], first: out[1] as i64, next: out[2] as i64 })
}

/// All fixed drives with their current journal position.
pub fn fixed_volumes() -> Vec<Volume> {
    let mask = unsafe { GetLogicalDrives() };
    let mut v = Vec::new();
    for i in 0..26u8 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let letter = b'A' + i;
        let root: Vec<u16> = format!("{}:\\\0", letter as char).encode_utf16().collect();
        const DRIVE_FIXED: u32 = 3;
        // SAFETY: NUL-terminated string, valid out pointers.
        unsafe {
            if GetDriveTypeW(PCWSTR(root.as_ptr())) != DRIVE_FIXED {
                continue;
            }
            let mut serial = 0;
            let mut fs = [0u16; 16];
            if GetVolumeInformationW(PCWSTR(root.as_ptr()), None, Some(&mut serial), None, None, Some(&mut fs)).is_err() {
                continue;
            }
            let ntfs = fs.starts_with(&[b'N' as u16, b'T' as u16, b'F' as u16, b'S' as u16]);
            let j = open_root(letter).filter(|_| ntfs).and_then(|h| query_journal(&h));
            v.push(Volume {
                letter,
                journal: j.is_some(),
                serial,
                journal_id: j.as_ref().map_or(0, |j| j.id),
                next_usn: j.map_or(0, |j| j.next),
            });
        }
    }
    v
}
