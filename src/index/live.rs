//! Base file plus everything that changed since it was written.

use super::base::*;
use super::classify::*;
use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub folded: Vec<u8>,
    pub parent: u32,
    pub kind: Kind,
    pub penalty: u8,
    pub vol: u8,
    pub frn: u64,
    pub alive: bool,
}

pub struct Index {
    pub base: Base,
    path: PathBuf,
    /// Journal positions up to which this index is current.
    pub volumes: Vec<Volume>,
    pub added: Vec<Entry>,
    free: Vec<u32>,
    by_frn: HashMap<(u8, u64), u32>,
    /// Base entries that were renamed or moved, pointing at their new entry.
    redirect: HashMap<u32, u32>,
    pub dead: HashSet<u32>,
    pub dirty: bool,
}

impl Index {
    pub fn open(path: &Path) -> io::Result<Index> {
        let base = Base::open(path)?;
        let mut ix = Index {
            volumes: base.volumes.clone(),
            base,
            path: path.to_owned(),
            added: Vec::new(),
            free: Vec::new(),
            by_frn: HashMap::new(),
            redirect: HashMap::new(),
            dead: HashSet::new(),
            dirty: false,
        };
        if let Ok(b) = std::fs::read(ix.delta_path())
            && ix.load_delta(&b).is_none()
        {
            // A damaged delta is not fatal: we replay the journal from the base position instead.
            return Index::open_without_delta(path);
        }
        Ok(ix)
    }

    fn open_without_delta(path: &Path) -> io::Result<Index> {
        let _ = std::fs::remove_file(path.with_extension("delta"));
        Index::open(path)
    }

    fn delta_path(&self) -> PathBuf {
        self.path.with_extension("delta")
    }

    pub fn len(&self) -> usize {
        self.base.len + self.added.len() - self.free.len() - self.dead.len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn extra(&self, i: u32) -> Option<&Entry> {
        (i as usize).checked_sub(self.base.len).and_then(|k| self.added.get(k))
    }

    fn current(&self, i: u32) -> u32 {
        self.redirect.get(&i).copied().unwrap_or(i)
    }

    pub fn name(&self, i: u32) -> &str {
        let b = match self.extra(i) {
            Some(e) => return &e.name,
            None => self.base.name(i),
        };
        std::str::from_utf8(b).unwrap_or("?")
    }

    pub fn kind(&self, i: u32) -> Kind {
        self.extra(i).map_or_else(|| Kind::from_u8(self.base.kinds()[i as usize]), |e| e.kind)
    }

    pub fn parent(&self, i: u32) -> u32 {
        let p = self.extra(i).map_or_else(|| self.base.parent(i), |e| e.parent);
        if p == NONE || p as usize >= self.base.len + self.added.len() { NONE } else { self.current(p) }
    }

    /// Full path, e.g. `C:\Users\me\file.txt`.
    pub fn full_path(&self, i: u32) -> String {
        let mut parts = Vec::with_capacity(12);
        let mut at = i;
        while at != NONE && parts.len() < 200 {
            parts.push(self.name(at));
            at = self.parent(at);
        }
        parts.reverse();
        let mut s = parts.join("\\");
        if parts.len() == 1 {
            s.push('\\');
        }
        s
    }

    pub fn find(&self, vol: u8, frn: u64) -> Option<u32> {
        if let Some(&i) = self.by_frn.get(&(vol, frn)) {
            return Some(i);
        }
        self.base.find(vol, frn).filter(|i| !self.dead.contains(i))
    }

    pub fn remove(&mut self, vol: u8, frn: u64) {
        let Some(i) = self.find(vol, frn) else { return };
        self.dirty = true;
        match (i as usize).checked_sub(self.base.len) {
            Some(k) => {
                self.by_frn.remove(&(vol, frn));
                let e = &mut self.added[k];
                e.alive = false;
                // Folder slots stay reserved: children may still point at them for a moment.
                if e.kind != Kind::Folder {
                    e.name = String::new();
                    e.folded = Vec::new();
                    self.free.push(k as u32);
                }
            }
            None => {
                self.dead.insert(i);
            }
        }
    }

    /// Adds or renames an entry. Returns false when its folder is unknown.
    pub fn upsert(&mut self, vol: u8, frn: u64, parent_frn: u64, name: &str, is_dir: bool) -> bool {
        let Some(parent) = self.find(vol, parent_frn) else { return false };
        let old = self.find(vol, frn);
        if let Some(i) = old
            && self.name(i) == name
            && self.parent(i) == parent
        {
            return true;
        }
        let mut folded = Vec::with_capacity(name.len());
        fold_into(name, &mut folded);
        if is_dir && is_excluded(&folded) {
            self.remove(vol, frn);
            return true;
        }
        let parent_penalty = self.penalty(parent);
        let kind = kind_of(&folded, is_dir);
        let penalty =
            if is_dir { folder_penalty(parent_penalty, (parent as usize) < self.base.volumes.len(), &folded) } else { parent_penalty };
        let e = Entry { name: name.to_owned(), folded, parent, kind, penalty, vol, frn, alive: true };
        self.dirty = true;
        if let Some(k) = old.and_then(|i| (i as usize).checked_sub(self.base.len)) {
            self.added[k] = e;
            return true;
        }
        let k = match self.free.pop() {
            Some(k) => {
                self.added[k as usize] = e;
                k
            }
            None => {
                self.added.push(e);
                self.added.len() as u32 - 1
            }
        };
        let id = self.base.len as u32 + k;
        self.by_frn.insert((vol, frn), id);
        if let Some(i) = old {
            self.dead.insert(i);
            self.redirect.insert(i, id);
        }
        true
    }

    pub fn penalty(&self, i: u32) -> u8 {
        self.extra(i).map_or_else(|| self.base.penalties()[i as usize], |e| e.penalty)
    }

    pub fn needs_compaction(&self) -> bool {
        self.added.len() + self.dead.len() > 60_000
    }

    /// Merges everything into fresh columns, ready to be written as a new base file.
    pub fn compact(&self) -> Columns {
        let total = self.base.len + self.added.len();
        let mut remap = vec![NONE; total];
        let mut ids = Vec::with_capacity(self.len());
        for i in 0..self.base.len as u32 {
            if !self.dead.contains(&i) {
                remap[i as usize] = ids.len() as u32;
                ids.push(i);
            }
        }
        for (k, e) in self.added.iter().enumerate() {
            if e.alive {
                let i = (self.base.len + k) as u32;
                remap[i as usize] = ids.len() as u32;
                ids.push(i);
            }
        }
        let mut c = Columns::default();
        for &i in &ids {
            let parent = self.parent(i);
            let new_parent = if parent == NONE { NONE } else { remap[parent as usize] };
            let name = self.name(i);
            c.name_off.push(c.names.len() as u32);
            let changed = fold_into(name, &mut c.names);
            c.names.push(0);
            c.orig_off.push(if changed { c.orig.len() as u32 } else { NONE });
            if changed {
                c.orig.extend_from_slice(name.as_bytes());
                c.orig.push(0);
            }
            c.parent.push(new_parent);
            c.kind.push(self.kind(i) as u8);
            c.penalty.push(self.penalty(i));
            let (vol, frn) = match self.extra(i) {
                Some(e) => (e.vol, e.frn),
                None => (self.base.vol(i), self.base.frn(i)),
            };
            c.vol.push(vol);
            c.frn.push(frn);
        }
        c
    }

    /// Writes the small change file next to the base, so the next start has nothing to catch up on.
    pub fn save_delta(&mut self) -> io::Result<()> {
        let mut o = Vec::new();
        o.extend_from_slice(b"ZACKDLT\x01");
        o.extend_from_slice(&self.base.id.to_le_bytes());
        self.volumes.iter().for_each(|v| v.write(&mut o));
        let n = |o: &mut Vec<u8>, v: u32| o.extend_from_slice(&v.to_le_bytes());
        n(&mut o, self.dead.len() as u32);
        self.dead.iter().for_each(|&d| n(&mut o, d));
        n(&mut o, self.redirect.len() as u32);
        for (&a, &b) in &self.redirect {
            n(&mut o, a);
            n(&mut o, b);
        }
        n(&mut o, self.added.len() as u32);
        for e in &self.added {
            n(&mut o, e.parent);
            o.extend_from_slice(&e.frn.to_le_bytes());
            o.extend_from_slice(&[e.kind as u8, e.penalty, e.vol, e.alive as u8]);
            n(&mut o, e.name.len() as u32);
            o.extend_from_slice(e.name.as_bytes());
        }
        let tmp = self.path.with_extension("delta.tmp");
        std::fs::write(&tmp, &o)?;
        std::fs::rename(&tmp, self.delta_path())?;
        self.dirty = false;
        Ok(())
    }

    fn load_delta(&mut self, b: &[u8]) -> Option<()> {
        let mut r = Reader(b);
        if r.take(8)? != b"ZACKDLT\x01" || r.u64()? != self.base.id {
            return None;
        }
        let mut volumes = Vec::new();
        for _ in 0..self.base.volumes.len() {
            volumes.push(Volume::read(r.take(Volume::SIZE)?));
        }
        let mut dead = HashSet::new();
        for _ in 0..r.u32()? {
            dead.insert(r.u32()?);
        }
        let mut redirect = HashMap::new();
        for _ in 0..r.u32()? {
            redirect.insert(r.u32()?, r.u32()?);
        }
        let (mut added, mut free, mut by_frn) = (Vec::new(), Vec::new(), HashMap::new());
        for k in 0..r.u32()? {
            let parent = r.u32()?;
            let frn = r.u64()?;
            let f = r.take(4)?;
            let (kind, penalty, vol, alive) = (Kind::from_u8(f[0]), f[1], f[2], f[3] != 0);
            let len = r.u32()? as usize;
            let name = std::str::from_utf8(r.take(len)?).ok()?.to_owned();
            let mut folded = Vec::new();
            fold_into(&name, &mut folded);
            if alive {
                by_frn.insert((vol, frn), self.base.len as u32 + k);
            } else if kind != Kind::Folder {
                free.push(k);
            }
            added.push(Entry { name, folded, parent, kind, penalty, vol, frn, alive });
        }
        (self.volumes, self.dead, self.redirect, self.added, self.free, self.by_frn) = (volumes, dead, redirect, added, free, by_frn);
        Some(())
    }
}

struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }
    fn u32(&mut self) -> Option<u32> {
        self.take(4).map(|b| u32::from_le_bytes(b.try_into().unwrap()))
    }
    fn u64(&mut self) -> Option<u64> {
        self.take(8).map(|b| u64::from_le_bytes(b.try_into().unwrap()))
    }
}
