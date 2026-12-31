//! Follows real file changes through the real change journal, without admin rights.
use std::path::{Path, PathBuf};
use std::sync::RwLock;
use zack::index::base::{Columns, NONE};
use zack::index::classify::{fold_into, kind_of};
use zack::index::*;

fn wide(p: &str) -> Vec<u16> {
    p.encode_utf16().chain([0]).collect()
}

/// An index that knows only the folders leading to `dir`.
fn index_of(dir: &Path, store: &Path) -> RwLock<Index> {
    let text = dir.to_str().unwrap();
    let letter = text.as_bytes()[0].to_ascii_uppercase();
    let volumes: Vec<_> = volume::fixed_volumes().into_iter().filter(|v| v.letter == letter).collect();
    assert!(volumes[0].journal, "the test needs an NTFS drive");
    let mut c = Columns::default();
    let mut at = String::new();
    for (i, part) in text.split('\\').enumerate() {
        at += part;
        c.name_off.push(c.names.len() as u32);
        fold_into(part, &mut c.names);
        c.names.push(0);
        c.orig_off.push(c.orig.len() as u32);
        c.orig.extend_from_slice(part.as_bytes());
        c.orig.push(0);
        c.parent.push(if i == 0 { NONE } else { i as u32 - 1 });
        c.kind.push(kind_of(b"", true) as u8);
        c.penalty.push(0);
        c.vol.push(0);
        at += "\\";
        c.frn.push(volume::file_id(&volume::open_dir(&wide(&at), 0).unwrap()));
    }
    RwLock::new(Index::open(&write_new(store, c, &volumes).unwrap()).unwrap())
}

fn find(ix: &RwLock<Index>, q: &str) -> Vec<String> {
    let ix = ix.read().unwrap();
    ix.search(q, Filter::All, 50).ids.iter().map(|&i| ix.full_path(i)).collect()
}

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().canonicalize().unwrap().join(format!("zack-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    PathBuf::from(d.to_str().unwrap().trim_start_matches(r"\\?\"))
}

fn has_journal() -> bool {
    let letter = std::env::temp_dir().to_str().unwrap().as_bytes()[0].to_ascii_uppercase();
    volume::fixed_volumes().iter().any(|v| v.letter == letter && v.journal)
}

#[test]
fn follows_changes() {
    if !has_journal() {
        eprintln!("skipped: the temp folder is not on an NTFS drive with a change journal");
        return;
    }
    let (dir, store) = (temp("work"), temp("store"));
    let ix = index_of(&dir, &store);
    let p = |s: &str| dir.join(s).to_str().unwrap().to_owned();

    std::fs::create_dir_all(dir.join("Räume/Küche")).unwrap();
    std::fs::write(dir.join("Räume/Küche/Moodboard ÄÖ.jpg"), "x").unwrap();
    std::fs::write(dir.join("notes.txt"), "x").unwrap();
    catch_up(&ix);
    assert_eq!(find(&ix, "moodboard äö"), [p("Räume\\Küche\\Moodboard ÄÖ.jpg")]);
    assert_eq!(find(&ix, "küche mood"), [p("Räume\\Küche\\Moodboard ÄÖ.jpg")], "words may match folders");
    assert_eq!(find(&ix, "*.jpg").len(), 1);

    // Renaming a folder moves everything below it.
    std::fs::rename(dir.join("Räume"), dir.join("Rooms")).unwrap();
    std::fs::rename(dir.join("notes.txt"), dir.join("Rooms/ideas.txt")).unwrap();
    catch_up(&ix);
    assert_eq!(find(&ix, "moodboard"), [p("Rooms\\Küche\\Moodboard ÄÖ.jpg")]);
    assert_eq!(find(&ix, "ideas"), [p("Rooms\\ideas.txt")]);
    assert!(find(&ix, "notes").is_empty() && find(&ix, "räume").is_empty());

    // Survives a restart through the change file ...
    ix.write().unwrap().save_delta().unwrap();
    let ix = RwLock::new(open_latest(&store).unwrap());
    assert_eq!(find(&ix, "ideas"), [p("Rooms\\ideas.txt")]);

    // ... and catches up on what happened in between.
    std::fs::remove_file(dir.join("Rooms/ideas.txt")).unwrap();
    std::fs::write(dir.join("Rooms/fresh.mp4"), "x").unwrap();
    assert!(matches!(catch_up(&ix), usn::Catchup::Done(n) if n > 0));
    assert!(find(&ix, "ideas").is_empty());
    assert_eq!(find(&ix, "fresh"), [p("Rooms\\fresh.mp4")]);

    // Compacting keeps the same content.
    let (c, vols) = {
        let g = ix.read().unwrap();
        (g.compact(), g.volumes.clone())
    };
    let ix = RwLock::new(Index::open(&write_new(&store, c, &vols).unwrap()).unwrap());
    assert_eq!(find(&ix, "moodboard"), [p("Rooms\\Küche\\Moodboard ÄÖ.jpg")]);
    std::fs::rename(dir.join("Rooms"), dir.join("Zimmer")).unwrap();
    catch_up(&ix);
    assert_eq!(find(&ix, "fresh"), [p("Zimmer\\fresh.mp4")]);

    drop(ix);
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&store).unwrap();
}

#[test]
fn damaged_files_are_rejected() {
    if !has_journal() {
        return;
    }
    let (dir, store) = (temp("bad"), temp("badstore"));
    drop(index_of(&dir, &store));
    let file = std::fs::read_dir(&store).unwrap().flatten().next().unwrap().path();
    let whole = std::fs::read(&file).unwrap();
    for cut in [0, 7, 100, whole.len() - 3] {
        std::fs::write(&file, &whole[..cut]).unwrap();
        assert!(Index::open(&file).is_err());
    }
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&store).unwrap();
}
