//! Pictures that are loaded in the background and forgotten when their window closes.

use super::gfx::Canvas;
use crate::engine::{Image, MSG_NEWS, Notify};
use crate::http;
use crate::sys::shell;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
use windows::Win32::UI::Shell::SHCreateMemStream;

type Loaded = Arc<Mutex<Vec<(String, Option<Image>)>>>;

pub struct Pictures {
    notify: Notify,
    size: i32,
    loaded: Loaded,
    have: HashMap<String, Option<ID2D1Bitmap>>,
    /// Pictures from the web, so that they are fetched only once.
    web: Arc<Mutex<HashMap<String, Image>>>,
}

/// Pictures from the web to remember.
const KEEP: usize = 64;

fn from_web(url: &str, size: i32, known: &Mutex<HashMap<String, Image>>) -> Option<Image> {
    if let Some(i) = known.lock().unwrap().get(url) {
        return Some(i.clone());
    }
    let body = http::get(url, true, 2 << 20, &mut |_| ()).ok()?.body;
    // SAFETY: the stream copies the bytes.
    let i = super::gfx::decode(&unsafe { SHCreateMemStream(Some(&body)) }?, size as u32)?;
    let mut k = known.lock().unwrap();
    if k.len() >= KEEP {
        k.clear();
    }
    k.insert(url.to_owned(), i.clone());
    Some(i)
}

impl Pictures {
    pub fn new(notify: Notify, size: i32) -> Pictures {
        Pictures { notify, size, loaded: Loaded::default(), have: HashMap::new(), web: Arc::default() }
    }

    /// Loads everything in `paths` that is not here yet, on one thread.
    pub fn want<'a>(&mut self, paths: impl Iterator<Item = &'a str>) {
        let new: Vec<String> = paths.filter(|p| !p.is_empty() && !self.have.contains_key(*p)).map(str::to_owned).collect();
        if new.is_empty() {
            return;
        }
        self.have.extend(new.iter().map(|p| (p.clone(), None)));
        let (loaded, notify, size, web) = (self.loaded.clone(), self.notify, self.size, self.web.clone());
        std::thread::spawn(move || {
            shell::init_com();
            for p in new {
                let i = if p.starts_with("https://") { from_web(&p, size, &web) } else { shell::image_of(&p, size) };
                loaded.lock().unwrap().push((p, i));
                notify.send(MSG_NEWS);
            }
        });
    }

    /// Takes over what has finished loading. True when there was something.
    pub fn take(&mut self, canvas: Option<&Canvas>) -> bool {
        let list = std::mem::take(&mut *self.loaded.lock().unwrap());
        let any = !list.is_empty();
        for (p, i) in list {
            let b = canvas.and_then(|c| i.and_then(|i| c.upload(i.width, i.height, &i.pixels)));
            self.have.insert(p, b);
        }
        any
    }
    pub fn get(&self, path: &str) -> Option<&ID2D1Bitmap> {
        self.have.get(path)?.as_ref()
    }
    /// Made-up content for screenshots.
    pub fn put(&mut self, path: &str, canvas: Option<&Canvas>, i: &Image) {
        self.have.insert(path.to_owned(), canvas.and_then(|c| c.upload(i.width, i.height, &i.pixels)));
    }
    pub fn clear(&mut self) {
        self.have.clear();
        self.loaded = Loaded::default();
    }
}

pub fn is_picture(path: &str) -> bool {
    let ext = path.rsplit('.').next().unwrap_or("").to_lowercase();
    ["jpg", "jpeg", "png", "webp", "gif", "bmp", "heic", "avif", "tif", "tiff"].contains(&ext.as_str())
}
