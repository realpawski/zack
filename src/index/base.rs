//! The on-disk index. It is memory-mapped and used in place, so "loading" it
//! costs nothing: Windows pages in only what a search touches.

use memmap2::Mmap;
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::Path;

const MAGIC: &[u8; 8] = b"ZACKIDX\x01";
const HEADER: usize = 8 + 8 + 8 + 8 + 10 * 16;
pub const NONE: u32 = u32::MAX;

#[derive(Clone, Debug, PartialEq)]
pub struct Volume {
    pub letter: u8,
    /// Change journal available without admin rights (NTFS).
    pub journal: bool,
    pub serial: u32,
    pub journal_id: u64,
    pub next_usn: i64,
}

impl Volume {
    pub fn write(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&(self.letter as u32).to_le_bytes());
        out.extend_from_slice(&(self.journal as u32).to_le_bytes());
        out.extend_from_slice(&(self.serial as u64).to_le_bytes());
        out.extend_from_slice(&self.journal_id.to_le_bytes());
        out.extend_from_slice(&self.next_usn.to_le_bytes());
    }
    pub fn read(b: &[u8]) -> Volume {
        let u = |i: usize| u64::from_le_bytes(b[i..i + 8].try_into().unwrap());
        Volume { letter: b[0], journal: b[4] != 0, serial: u(8) as u32, journal_id: u(16), next_usn: u(24) as i64 }
    }
    pub const SIZE: usize = 32;
}

/// Plain columns, used while scanning and compacting.
#[derive(Default)]
pub struct Columns {
    pub names: Vec<u8>,
    pub name_off: Vec<u32>,
    pub orig: Vec<u8>,
    pub orig_off: Vec<u32>,
    pub parent: Vec<u32>,
    pub kind: Vec<u8>,
    pub penalty: Vec<u8>,
    pub vol: Vec<u8>,
    pub frn: Vec<u64>,
}

impl Columns {
    pub fn len(&self) -> usize {
        self.parent.len()
    }
    pub fn is_empty(&self) -> bool {
        self.parent.is_empty()
    }
}

fn bytes_of<T: Copy>(v: &[T]) -> &[u8] {
    // SAFETY: only used with plain integers, which have no padding.
    unsafe { std::slice::from_raw_parts(v.as_ptr() as *const u8, std::mem::size_of_val(v)) }
}

pub fn write_base(path: &Path, id: u64, mut c: Columns, volumes: &[Volume]) -> io::Result<()> {
    let n = c.len();
    c.name_off.push(c.names.len() as u32);
    let mut by_frn: Vec<u32> = (0..n as u32).collect();
    by_frn.sort_unstable_by_key(|&i| (c.vol[i as usize], c.frn[i as usize]));
    let mut vols = Vec::new();
    volumes.iter().for_each(|v| v.write(&mut vols));

    let sections: [&[u8]; 10] = [
        &vols,
        &c.names,
        bytes_of(&c.name_off),
        &c.orig,
        bytes_of(&c.orig_off),
        bytes_of(&c.parent),
        &c.kind,
        &c.penalty,
        &c.vol,
        bytes_of(&c.frn),
    ];
    let align = |x: usize| (x + 7) & !7;
    let mut head = Vec::with_capacity(HEADER);
    head.extend_from_slice(MAGIC);
    head.extend_from_slice(&id.to_le_bytes());
    head.extend_from_slice(&(n as u64).to_le_bytes());
    let mut at = HEADER;
    let mut table = Vec::new();
    for s in &sections {
        table.extend_from_slice(&(at as u64).to_le_bytes());
        table.extend_from_slice(&(s.len() as u64).to_le_bytes());
        at += align(s.len());
    }
    // The FRN lookup is always the last section, directly after the others.
    head.extend_from_slice(&(at as u64).to_le_bytes());
    head.extend_from_slice(&table);

    let tmp = path.with_extension("tmp");
    let mut w = BufWriter::with_capacity(1 << 20, File::create(&tmp)?);
    w.write_all(&head)?;
    for s in &sections {
        w.write_all(s)?;
        w.write_all(&[0u8; 8][..align(s.len()) - s.len()])?;
    }
    w.write_all(bytes_of(&by_frn))?;
    let f = w.into_inner().map_err(|e| e.into_error())?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&tmp, path)
}

pub struct Base {
    map: Mmap,
    pub id: u64,
    pub len: usize,
    pub volumes: Vec<Volume>,
    sec: [(usize, usize); 10],
    frn_at: usize,
}

impl Base {
    pub fn open(path: &Path) -> io::Result<Base> {
        let bad = || io::Error::new(io::ErrorKind::InvalidData, "index file is damaged");
        let file = File::open(path)?;
        // SAFETY: index files are written once under a fresh name and never modified afterwards.
        let map = unsafe { Mmap::map(&file)? };
        if map.len() < HEADER || &map[..8] != MAGIC {
            return Err(bad());
        }
        let u = |i: usize| u64::from_le_bytes(map[i..i + 8].try_into().unwrap()) as usize;
        let (id, len, frn_at) = (u(8) as u64, u(16), u(24));
        let mut sec = [(0, 0); 10];
        for (i, s) in sec.iter_mut().enumerate() {
            *s = (u(32 + i * 16), u(40 + i * 16));
            if s.0 % 8 != 0 || s.0.checked_add(s.1).is_none_or(|e| e > map.len()) {
                return Err(bad());
            }
        }
        let want = [len + 1, len, len].map(|x| x * 4);
        if len >= NONE as usize
            || [sec[2].1, sec[4].1, sec[5].1] != want
            || [sec[6].1, sec[7].1, sec[8].1] != [len; 3]
            || sec[9].1 != len * 8
            || frn_at % 8 != 0
            || frn_at + len * 4 != map.len()
        {
            return Err(bad());
        }
        let volumes = map[sec[0].0..sec[0].0 + sec[0].1].chunks_exact(Volume::SIZE).map(Volume::read).collect();
        Ok(Base { map, id, len, volumes, sec, frn_at })
    }

    fn col<T: Copy>(&self, i: usize) -> &[T] {
        let (at, bytes) = self.sec[i];
        // SAFETY: bounds and 8-byte alignment were checked in `open`; T is a plain integer.
        unsafe { std::slice::from_raw_parts(self.map.as_ptr().add(at) as *const T, bytes / size_of::<T>()) }
    }
    pub fn names(&self) -> &[u8] {
        self.col(1)
    }
    pub fn name_off(&self) -> &[u32] {
        self.col(2)
    }
    pub fn parent(&self, i: u32) -> u32 {
        self.col::<u32>(5)[i as usize]
    }
    pub fn kinds(&self) -> &[u8] {
        self.col(6)
    }
    pub fn penalties(&self) -> &[u8] {
        self.col(7)
    }
    pub fn vol(&self, i: u32) -> u8 {
        self.col::<u8>(8)[i as usize]
    }
    pub fn frn(&self, i: u32) -> u64 {
        self.col::<u64>(9)[i as usize]
    }
    pub fn folded(&self, i: u32) -> &[u8] {
        let o = self.name_off();
        let (a, b) = (o[i as usize] as usize, o[i as usize + 1] as usize);
        self.names().get(a..b.saturating_sub(1)).unwrap_or(b"")
    }
    pub fn name(&self, i: u32) -> &[u8] {
        let at = self.col::<u32>(4)[i as usize];
        if at == NONE {
            return self.folded(i);
        }
        let rest = self.col::<u8>(3).get(at as usize..).unwrap_or(b"");
        &rest[..memchr::memchr(0, rest).unwrap_or(rest.len())]
    }
    pub fn find(&self, vol: u8, frn: u64) -> Option<u32> {
        // SAFETY: bounds and alignment were checked in `open`.
        let order = unsafe { std::slice::from_raw_parts(self.map.as_ptr().add(self.frn_at) as *const u32, self.len) };
        order
            .binary_search_by(|&i| {
                let i = i.min(self.len as u32 - 1);
                (self.vol(i), self.frn(i)).cmp(&(vol, frn))
            })
            .ok()
            .map(|p| order[p])
    }
    pub fn file_size(&self) -> usize {
        self.map.len()
    }
    /// Reads the searchable names ahead, so the very first keystroke after a reboot is fast too.
    pub fn warm_up(&self) {
        let mut sum = 0u64;
        for range in [self.sec[1], self.sec[2], self.sec[6], self.sec[7]] {
            let _ = self.map.advise_range_hint(range.0, range.1);
            for p in self.map[range.0..range.0 + range.1].iter().step_by(4096) {
                sum = sum.wrapping_add(*p as u64);
            }
        }
        std::hint::black_box(sum);
    }
}

trait Hint {
    fn advise_range_hint(&self, at: usize, len: usize) -> io::Result<()>;
}
impl Hint for Mmap {
    fn advise_range_hint(&self, at: usize, len: usize) -> io::Result<()> {
        use windows::Win32::System::Memory::{PrefetchVirtualMemory, WIN32_MEMORY_RANGE_ENTRY};
        let e = [WIN32_MEMORY_RANGE_ENTRY { VirtualAddress: self[at..].as_ptr() as *mut _, NumberOfBytes: len }];
        // SAFETY: the range lies inside the mapping; the call is only a read-ahead hint.
        unsafe { PrefetchVirtualMemory(windows::Win32::System::Threading::GetCurrentProcess(), &e, 0) }.map_err(io::Error::other)
    }
}
