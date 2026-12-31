//! First-time scan: walks all folders on all cores, 64 KB of directory entries at a time.

use super::base::{Columns, NONE, Volume};
use super::classify::*;
use super::volume::*;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::*};
use std::sync::{Condvar, Mutex};
use windows::Win32::Storage::FileSystem::*;

struct Task {
    path: Vec<u16>, // without trailing separator or NUL
    id: u32,
    vol: u8,
}

#[derive(Default)]
struct Local {
    segs: Vec<Seg>,
    c: Columns, // `parent`, `penalty` and `vol` stay empty here; the segment knows them
}

struct Seg {
    first: u32,
    parent: u32,
    vol: u8,
    at: u32,
    count: u32,
    names: (u32, u32),
    orig: (u32, u32),
}

struct Queue {
    tasks: Vec<Task>,
    busy: usize,
}

pub struct Progress {
    pub count: AtomicU32,
    pub cancel: AtomicBool,
    /// Only personal files and other drives: usable after a moment, completed by a full scan later.
    pub quick: bool,
}

impl Default for Progress {
    fn default() -> Self {
        Progress { count: AtomicU32::new(0), cancel: AtomicBool::new(false), quick: false }
    }
}

pub fn scan(volumes: &[Volume], progress: &Progress, threads: usize) -> Columns {
    let roots = volumes.len() as u32;
    progress.count.store(roots, Relaxed);
    let tasks = volumes
        .iter()
        .enumerate()
        .map(|(i, v)| Task { path: format!("\\\\?\\{}:", v.letter as char).encode_utf16().collect(), id: i as u32, vol: i as u8 })
        .collect();
    let queue = Mutex::new(Queue { tasks, busy: 0 });
    let wake = Condvar::new();

    let locals: Vec<Local> = std::thread::scope(|s| {
        let hs: Vec<_> = (0..threads.max(1)).map(|_| s.spawn(|| worker(&queue, &wake, progress))).collect();
        hs.into_iter().map(|h| h.join().unwrap_or_default()).collect()
    });
    merge(volumes, locals)
}

fn skip_when_quick(top: bool, name: &[u8]) -> bool {
    let system: &[&[u8]] = &[b"windows", b"programdata", b"program files", b"program files (x86)", b"windows.old"];
    (top && system.contains(&name))
        || name.first() == Some(&b'.')
        || matches!(name, b"appdata" | b"node_modules" | b"target" | b"obj" | b"site-packages")
}

fn worker(queue: &Mutex<Queue>, wake: &Condvar, progress: &Progress) -> Local {
    let mut local = Local::default();
    let mut buf = vec![0u64; 8192];
    let mut found: Vec<Task> = Vec::new();
    let mut stack: Vec<Task> = Vec::new();
    loop {
        if stack.is_empty() {
            let mut q = queue.lock().unwrap();
            loop {
                if !q.tasks.is_empty() {
                    let take = (q.tasks.len() / 16).clamp(1, 32);
                    let at = q.tasks.len() - take;
                    stack.extend(q.tasks.drain(at..));
                    q.busy += 1;
                    break;
                }
                if q.busy == 0 {
                    wake.notify_all();
                    return local;
                }
                q = wake.wait(q).unwrap();
            }
        }
        while let Some(t) = stack.pop() {
            if progress.cancel.load(Relaxed) {
                stack.clear();
                break;
            }
            list_dir(&t, &mut buf, &mut local, &mut found, progress);
            // Keep a little work for ourselves and share the rest.
            if stack.len() < 8 {
                let keep = found.len().min(8);
                stack.extend(found.drain(found.len() - keep..));
            }
            if !found.is_empty() {
                queue.lock().unwrap().tasks.append(&mut found);
                wake.notify_all();
            }
        }
        let mut q = queue.lock().unwrap();
        q.busy -= 1;
        if progress.cancel.load(Relaxed) {
            q.tasks.clear();
        }
        if q.busy == 0 && q.tasks.is_empty() {
            wake.notify_all();
        }
    }
}

const REPARSE: u32 = 0x400;
const DIRECTORY: u32 = 0x10;
/// Opening such a folder would make OneDrive & co. download its listing.
const RECALL_ON_OPEN: u32 = 0x4_0000;
const TAG_MOUNT_POINT: u32 = 0xA000_0003;
const TAG_SYMLINK: u32 = 0xA000_000C;

fn list_dir(t: &Task, buf: &mut [u64], local: &mut Local, found: &mut Vec<Task>, progress: &Progress) {
    let mut path = t.path.clone();
    path.extend_from_slice(&[b'\\' as u16, 0]);
    const FILE_LIST_DIRECTORY_ACCESS: u32 = 1;
    let Some(dir) = open_dir(&path, FILE_LIST_DIRECTORY_ACCESS) else { return };
    path.pop();

    let c = &mut local.c;
    let at = c.frn.len();
    let (names_at, orig_at) = (c.names.len(), c.orig.len());
    let first_child = found.len();
    let mut text = String::new();
    // SAFETY: the kernel fills `buf` with a chain of FILE_ID_BOTH_DIR_INFO; we stay inside each entry.
    unsafe {
        let bytes = std::mem::size_of_val(buf) as u32;
        while GetFileInformationByHandleEx(dir.0, FileIdBothDirectoryInfo, buf.as_mut_ptr() as *mut _, bytes).is_ok() {
            let mut p = buf.as_ptr() as *const u8;
            loop {
                let e = &*(p as *const FILE_ID_BOTH_DIR_INFO);
                let wide = std::slice::from_raw_parts(
                    p.add(std::mem::offset_of!(FILE_ID_BOTH_DIR_INFO, FileName)) as *const u16,
                    e.FileNameLength as usize / 2,
                );
                let dots = matches!(wide, [46] | [46, 46]);
                if !dots {
                    text.clear();
                    text.extend(char::decode_utf16(wide.iter().copied()).map(|r| r.unwrap_or('\u{FFFD}')));
                    let start = c.names.len();
                    let changed = fold_into(&text, &mut c.names);
                    let is_dir = e.FileAttributes & DIRECTORY != 0;
                    if is_dir && is_excluded(&c.names[start..]) {
                        c.names.truncate(start);
                    } else {
                        c.kind.push(kind_of(&c.names[start..], is_dir) as u8);
                        let skip = progress.quick && is_dir && skip_when_quick(t.path.len() == 6, &c.names[start..]);
                        c.names.push(0);
                        c.name_off.push(start as u32);
                        c.orig_off.push(if changed { c.orig.len() as u32 } else { NONE });
                        if changed {
                            c.orig.extend_from_slice(text.as_bytes());
                            c.orig.push(0);
                        }
                        let link = e.FileAttributes & REPARSE != 0 && matches!(e.EaSize, TAG_MOUNT_POINT | TAG_SYMLINK);
                        if is_dir && !link && !skip && e.FileAttributes & RECALL_ON_OPEN == 0 {
                            let mut p = Vec::with_capacity(path.len() + wide.len() + 2);
                            p.extend_from_slice(&path);
                            p.extend_from_slice(wide);
                            found.push(Task { path: p, id: (c.frn.len() - at) as u32, vol: t.vol });
                        }
                        c.frn.push(e.FileId as u64);
                    }
                }
                if e.NextEntryOffset == 0 {
                    break;
                }
                p = p.add(e.NextEntryOffset as usize);
            }
        }
    }
    let count = (c.frn.len() - at) as u32;
    if count == 0 {
        return;
    }
    let first = progress.count.fetch_add(count, Relaxed);
    for f in &mut found[first_child..] {
        f.id += first;
    }
    local.segs.push(Seg {
        first,
        parent: t.id,
        vol: t.vol,
        at: at as u32,
        count,
        names: (names_at as u32, c.names.len() as u32),
        orig: (orig_at as u32, c.orig.len() as u32),
    });
}

fn merge(volumes: &[Volume], locals: Vec<Local>) -> Columns {
    let mut order: Vec<(u32, u32, u32)> = Vec::new();
    let (mut n, mut names, mut orig) = (volumes.len(), 64, 64);
    for (l, loc) in locals.iter().enumerate() {
        n += loc.c.frn.len();
        names += loc.c.names.len();
        orig += loc.c.orig.len();
        order.extend(loc.segs.iter().enumerate().map(|(s, g)| (g.first, l as u32, s as u32)));
    }
    order.sort_unstable();

    let mut c = Columns {
        names: Vec::with_capacity(names),
        name_off: Vec::with_capacity(n + 1),
        orig: Vec::with_capacity(orig),
        orig_off: Vec::with_capacity(n),
        parent: Vec::with_capacity(n),
        kind: Vec::with_capacity(n),
        penalty: Vec::with_capacity(n),
        vol: Vec::with_capacity(n),
        frn: Vec::with_capacity(n),
    };
    for (i, v) in volumes.iter().enumerate() {
        c.name_off.push(c.names.len() as u32);
        c.names.extend_from_slice(&[v.letter.to_ascii_lowercase(), b':', 0]);
        c.orig_off.push(c.orig.len() as u32);
        c.orig.extend_from_slice(&[v.letter, b':', 0]);
        c.parent.push(NONE);
        c.kind.push(Kind::Folder as u8);
        c.penalty.push(0);
        c.vol.push(i as u8);
        c.frn.push(open_root(v.letter).map_or(0, |h| file_id(&h)));
    }
    let roots = volumes.len() as u32;
    let mut start_menu = std::collections::HashSet::new();
    for (_, l, s) in order {
        let l = &locals[l as usize];
        let g = &l.segs[s as usize];
        debug_assert_eq!(g.first as usize, c.parent.len());
        let name_shift = (c.names.len() as u32).wrapping_sub(g.names.0);
        let orig_shift = (c.orig.len() as u32).wrapping_sub(g.orig.0);
        c.names.extend_from_slice(&l.c.names[g.names.0 as usize..g.names.1 as usize]);
        c.orig.extend_from_slice(&l.c.orig[g.orig.0 as usize..g.orig.1 as usize]);
        let parent_penalty = c.penalty[g.parent as usize];
        let in_start_menu = start_menu.contains(&g.parent);
        for i in g.at as usize..(g.at + g.count) as usize {
            let id = c.parent.len() as u32;
            let off = l.c.name_off[i];
            c.name_off.push(off.wrapping_add(name_shift));
            c.orig_off.push(if l.c.orig_off[i] == NONE { NONE } else { l.c.orig_off[i].wrapping_add(orig_shift) });
            c.parent.push(g.parent);
            c.vol.push(g.vol);
            c.frn.push(l.c.frn[i]);
            let mut kind = l.c.kind[i];
            let mut penalty = parent_penalty;
            if kind == Kind::Folder as u8 {
                let rest = &l.c.names[off as usize..];
                let name = &rest[..memchr::memchr(0, rest).unwrap_or(0)];
                penalty = folder_penalty(parent_penalty, g.parent < roots, name);
                if in_start_menu || is_start_menu(name) {
                    start_menu.insert(id);
                }
            } else if in_start_menu && kind == Kind::App as u8 {
                kind = Kind::StartMenuLink as u8;
            }
            c.kind.push(kind);
            c.penalty.push(penalty);
        }
    }
    c
}
