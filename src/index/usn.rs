//! Follows the NTFS change journal without admin rights.
//!
//! Windows hides file names from ordinary users here, but still reports the file id,
//! the folder id and what happened. We look the names up by id, which only works for
//! files the user may see anyway, so nothing leaks from other accounts.

use super::base::Volume;
use super::live::Index;
use super::volume::*;
use std::collections::HashMap;
use std::ffi::c_void;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::DeviceIoControl;

const FSCTL_READ_UNPRIVILEGED_USN_JOURNAL: u32 = 0x0009_03AB;
const CREATE: u32 = 0x100;
const DELETE: u32 = 0x200;
const RENAME_NEW: u32 = 0x2000;

#[derive(Debug, PartialEq)]
pub enum Catchup {
    /// Number of files that changed.
    Done(usize),
    /// The journal no longer reaches back far enough (or was recreated).
    Lost,
}

struct Change {
    parent: u64,
    reason: u32,
    is_dir: bool,
}

pub enum Resolved {
    Gone(u64),
    Named { frn: u64, parent: u64, name: String, is_dir: bool },
}

pub struct Batch {
    vol: usize,
    next_usn: i64,
    changes: Vec<Resolved>,
}

/// Reads all pending changes of one volume. Runs without any lock on the index.
pub fn read_changes(vol: usize, v: &Volume) -> Result<Option<Batch>, Catchup> {
    if !v.journal {
        return Ok(None);
    }
    let Some(root) = open_root(v.letter) else { return Ok(None) };
    let Some(j) = query_journal(&root) else { return Ok(None) };
    if j.id != v.journal_id || v.next_usn < j.first || v.next_usn > j.next {
        return Err(Catchup::Lost);
    }
    if j.next == v.next_usn {
        return Ok(None);
    }
    let mut changes: HashMap<u64, Change> = HashMap::new();
    let mut at = v.next_usn;
    let mut buf = vec![0u64; 32 * 1024];
    loop {
        #[repr(C)]
        struct Read {
            start: i64,
            reasons: u32,
            only_on_close: u32,
            timeout: u64,
            wait_for: u64,
            journal: u64,
            min: u16,
            max: u16,
        }
        let q = Read {
            start: at,
            reasons: CREATE | DELETE | RENAME_NEW,
            only_on_close: 0,
            timeout: 0,
            wait_for: 0,
            journal: j.id,
            min: 2,
            max: 2,
        };
        let mut got = 0u32;
        // SAFETY: in and out buffers are valid for the sizes given.
        let ok = unsafe {
            DeviceIoControl(
                root.0,
                FSCTL_READ_UNPRIVILEGED_USN_JOURNAL,
                Some(&q as *const _ as *const c_void),
                size_of::<Read>() as u32,
                Some(buf.as_mut_ptr() as *mut c_void),
                std::mem::size_of_val(&buf[..]) as u32,
                Some(&mut got),
                None,
            )
        };
        if ok.is_err() {
            return Err(Catchup::Lost);
        }
        // SAFETY: u64 -> u8 view of an initialised buffer.
        let b = unsafe { std::slice::from_raw_parts(buf.as_ptr() as *const u8, got as usize) };
        if b.len() < 8 {
            break;
        }
        at = i64::from_le_bytes(b[..8].try_into().unwrap());
        if b.len() == 8 {
            break;
        }
        let mut p = 8;
        while p + 60 <= b.len() {
            let u4 = |o: usize| u32::from_le_bytes(b[p + o..p + o + 4].try_into().unwrap());
            let u8_ = |o: usize| u64::from_le_bytes(b[p + o..p + o + 8].try_into().unwrap());
            let len = u4(0) as usize;
            if len < 60 {
                break;
            }
            let (frn, parent, reason, attr) = (u8_(8), u8_(16), u4(40), u4(52));
            changes.insert(frn, Change { parent, reason, is_dir: attr & 0x10 != 0 });
            p += len;
        }
    }
    let list: Vec<(u64, Change)> = changes.into_iter().collect();
    let threads = (list.len() / 500).clamp(1, 8);
    let size = list.len().div_ceil(threads).max(1);
    let root = &root;
    let changes = std::thread::scope(|s| {
        let hs: Vec<_> =
            list.chunks(size).map(|c| s.spawn(move || c.iter().map(|(f, c)| resolve(root, *f, c)).collect::<Vec<_>>())).collect();
        hs.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
    });
    Ok(Some(Batch { vol, next_usn: at, changes }))
}

fn resolve(root: &Handle, frn: u64, c: &Change) -> Resolved {
    if c.reason & DELETE != 0 {
        return Resolved::Gone(frn);
    }
    match name_by_id(root, frn) {
        Some(name) => Resolved::Named { frn, parent: c.parent, name, is_dir: c.is_dir },
        None => Resolved::Gone(frn),
    }
}

fn name_by_id(root: &Handle, frn: u64) -> Option<String> {
    let id = FILE_ID_DESCRIPTOR {
        dwSize: size_of::<FILE_ID_DESCRIPTOR>() as u32,
        Type: FileIdType,
        Anonymous: FILE_ID_DESCRIPTOR_0 { FileId: frn as i64 },
    };
    let mut buf = [0u64; 1024];
    // SAFETY: `id` and `buf` outlive the calls; FILE_NAME_INFO is a length followed by UTF-16.
    unsafe {
        let h = Handle(
            OpenFileById(
                root.0,
                &id,
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            )
            .ok()?,
        );
        GetFileInformationByHandleEx(h.0, FileNameInfo, buf.as_mut_ptr() as *mut c_void, std::mem::size_of_val(&buf) as u32).ok()?;
        let len = *(buf.as_ptr() as *const u32) as usize / 2;
        let wide = std::slice::from_raw_parts((buf.as_ptr() as *const u16).add(2), len.min(4090));
        let at = wide.iter().rposition(|&c| c == b'\\' as u16)? + 1;
        (at < wide.len()).then(|| String::from_utf16_lossy(&wide[at..]))
    }
}

/// Applies a batch. Short and purely in memory, so searches are never held up noticeably.
pub fn apply(ix: &mut Index, b: Batch) -> usize {
    let vol = b.vol as u8;
    let n = b.changes.len();
    let mut pending = Vec::new();
    for c in b.changes {
        match c {
            Resolved::Gone(frn) => ix.remove(vol, frn),
            named => pending.push(named),
        }
    }
    // New folders may arrive after their content: repeat until nothing new fits.
    loop {
        let before = pending.len();
        pending.retain(|c| match c {
            Resolved::Named { frn, parent, name, is_dir } => !ix.upsert(vol, *frn, *parent, name, *is_dir),
            Resolved::Gone(_) => false,
        });
        if pending.is_empty() || pending.len() == before {
            break;
        }
    }
    // Moved somewhere we do not index, such as the recycle bin.
    for c in pending {
        if let Resolved::Named { frn, .. } = c {
            ix.remove(vol, frn);
        }
    }
    ix.volumes[b.vol].next_usn = b.next_usn;
    n
}
