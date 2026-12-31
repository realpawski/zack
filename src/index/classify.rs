//! Turns a file name into a kind (picture, video, ...) and a ranking penalty.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Kind {
    Folder = 0,
    File = 1,
    Picture = 2,
    Video = 3,
    Music = 4,
    Document = 5,
    App = 6,
    Archive = 7,
    Code = 8,
    /// Shortcut inside the start menu. The app list already covers those.
    StartMenuLink = 9,
}

impl Kind {
    pub fn from_u8(v: u8) -> Kind {
        match v {
            0 => Kind::Folder,
            2 => Kind::Picture,
            3 => Kind::Video,
            4 => Kind::Music,
            5 => Kind::Document,
            6 => Kind::App,
            7 => Kind::Archive,
            8 => Kind::Code,
            9 => Kind::StartMenuLink,
            _ => Kind::File,
        }
    }
}

/// `name` must already be folded to lower case.
pub fn kind_of(name: &[u8], is_dir: bool) -> Kind {
    if is_dir {
        return Kind::Folder;
    }
    let Some(dot) = memchr::memrchr(b'.', name) else {
        return Kind::File;
    };
    match &name[dot + 1..] {
        b"jpg" | b"jpeg" | b"png" | b"gif" | b"webp" | b"bmp" | b"tif" | b"tiff" | b"heic" | b"heif" | b"avif" | b"svg" | b"ico"
        | b"psd" | b"raw" | b"cr2" | b"cr3" | b"nef" | b"arw" | b"dng" | b"jxl" | b"ai" | b"xcf" => Kind::Picture,
        b"mp4" | b"mkv" | b"mov" | b"avi" | b"webm" | b"wmv" | b"m4v" | b"mpg" | b"mpeg" | b"flv" | b"3gp" | b"m2ts" => Kind::Video,
        b"mp3" | b"wav" | b"flac" | b"ogg" | b"m4a" | b"aac" | b"wma" | b"opus" | b"aif" | b"aiff" | b"mid" | b"midi" => Kind::Music,
        b"pdf" | b"doc" | b"docx" | b"odt" | b"rtf" | b"txt" | b"md" | b"xls" | b"xlsx" | b"ods" | b"csv" | b"ppt" | b"pptx" | b"odp"
        | b"epub" | b"pages" | b"numbers" | b"key" | b"one" | b"tex" => Kind::Document,
        b"exe" | b"lnk" | b"msi" | b"url" | b"appref-ms" => Kind::App,
        b"zip" | b"rar" | b"7z" | b"tar" | b"gz" | b"xz" | b"zst" | b"iso" | b"bz2" | b"cab" => Kind::Archive,
        b"rs" | b"js" | b"ts" | b"jsx" | b"tsx" | b"py" | b"c" | b"cpp" | b"h" | b"hpp" | b"cs" | b"java" | b"go" | b"html" | b"css"
        | b"json" | b"xml" | b"yml" | b"yaml" | b"toml" | b"sh" | b"ps1" | b"bat" | b"cmd" | b"php" | b"rb" | b"lua" | b"sql" | b"kt"
        | b"swift" => Kind::Code,
        _ => Kind::File,
    }
}

/// How much noise a folder adds to everything below it. Higher sinks in the results.
pub fn folder_penalty(parent: u8, parent_is_root: bool, name: &[u8]) -> u8 {
    let add: u8 = match name {
        b"windows" if parent_is_root => 60,
        b"program files" | b"program files (x86)" if parent_is_root => 14,
        b"programdata" if parent_is_root => 30,
        b"windows.old" | b"$windows.~bt" | b"$winreagent" | b"recovery" | b"perflogs" if parent_is_root => 80,
        b"appdata" => 34,
        b"node_modules" | b"site-packages" | b"__pycache__" => 40,
        b"cache" | b"caches" | b"temp" | b"tmp" | b"cache_data" | b"code cache" | b"gpucache" => 20,
        b"target" | b"obj" | b"build" => 6,
        n if n.first() == Some(&b'.') => 26,
        _ => 1,
    };
    parent.saturating_add(add).min(200)
}

pub fn is_start_menu(folded: &[u8]) -> bool {
    folded == b"start menu" || folded == "startmenü".as_bytes()
}

/// Folders that never belong in the results. WinSxS is the Windows component store:
/// hard links to files found elsewhere, very slow to walk, and nothing a person looks for.
pub fn is_excluded(folded: &[u8]) -> bool {
    matches!(folded, b"$recycle.bin" | b"system volume information" | b"winsxs")
}

/// Lower-cases into `out`. Returns true when the result differs from the input.
pub fn fold_into(name: &str, out: &mut Vec<u8>) -> bool {
    if name.is_ascii() {
        let start = out.len();
        out.extend_from_slice(name.as_bytes());
        let mut changed = false;
        for b in &mut out[start..] {
            if b.is_ascii_uppercase() {
                *b |= 0x20;
                changed = true;
            }
        }
        changed
    } else {
        let start = out.len();
        let mut buf = [0u8; 4];
        for c in name.chars().flat_map(char::to_lowercase) {
            out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
        }
        &out[start..] != name.as_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folds_umlauts() {
        let mut v = Vec::new();
        assert!(fold_into("ÄrGer.PNG", &mut v));
        assert_eq!(v, "ärger.png".as_bytes());
        v.clear();
        assert!(!fold_into("straße", &mut v));
    }

    #[test]
    fn kinds() {
        assert_eq!(kind_of(b"a.b.mp4", false), Kind::Video);
        assert_eq!(kind_of(b"a.mp4", true), Kind::Folder);
        assert_eq!(kind_of(b"readme", false), Kind::File);
    }
}
