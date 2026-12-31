//! The search engine: scan once, map the result, follow the change journal.

pub mod base;
pub mod classify;
pub mod live;
pub mod scan;
pub mod search;
pub mod usn;
pub mod volume;

pub use classify::Kind;
pub use live::Index;
pub use search::{Filter, Hits};

use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Scans all fixed drives and writes a fresh index file into `dir`.
pub fn build(dir: &Path, progress: &scan::Progress) -> io::Result<PathBuf> {
    let volumes = volume::fixed_volumes();
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(16);
    let c = scan::scan(&volumes, progress, threads);
    if progress.cancel.load(std::sync::atomic::Ordering::Relaxed) {
        return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
    }
    write_new(dir, c, &volumes)
}

pub fn write_new(dir: &Path, c: base::Columns, volumes: &[base::Volume]) -> io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let id = SystemTime::now().duration_since(UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64);
    let path = dir.join(format!("index-{id:016x}.zack"));
    base::write_base(&path, id, c, volumes)?;
    Ok(path)
}

fn index_files(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "zack"))
        .collect();
    v.sort();
    v
}

/// Opens the newest usable index, if there is one.
pub fn open_latest(dir: &Path) -> Option<Index> {
    index_files(dir).iter().rev().find_map(|p| Index::open(p).ok())
}

/// Deletes index files other than `keep`. Files still in use are picked up next time.
pub fn remove_old(dir: &Path, keep: u64) {
    let keep = format!("index-{keep:016x}");
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with("index-") && !name.starts_with(&keep) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Brings the index up to date.
pub fn catch_up(ix: &std::sync::RwLock<Index>) -> usn::Catchup {
    let volumes = ix.read().unwrap().volumes.clone();
    let mut n = 0;
    for (i, v) in volumes.iter().enumerate() {
        match usn::read_changes(i, v) {
            Ok(Some(b)) => n += usn::apply(&mut ix.write().unwrap(), b),
            Ok(None) => {}
            Err(lost) => return lost,
        }
    }
    usn::Catchup::Done(n)
}
