//! Pictures that are loaded in the background and forgotten when their window closes.

use super::gfx::Canvas;
use crate::engine::{Image, MSG_NEWS, Notify};
use crate::sys::shell;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;

type Loaded = Arc<Mutex<Vec<(String, Option<Image>)>>>;

pub struct Pictures {
    notify: Notify,
    size: i32,
    loaded: Loaded,
    have: HashMap<String, Option<ID2D1Bitmap>>,
}

impl Pictures {
    pub fn new(notify: Notify, size: i32) -> Pictures {
        Pictures { notify, size, loaded: Loaded::default(), have: HashMap::new() }
    }

    /// Loads everything in `paths` that is not here yet, on one thread.
    pub fn want<'a>(&mut self, paths: impl Iterator<Item = &'a str>) {
        let new: Vec<String> = paths.filter(|p| !p.is_empty() && !self.have.contains_key(*p)).map(str::to_owned).collect();
        if new.is_empty() {
            return;
        }
        self.have.extend(new.iter().map(|p| (p.clone(), None)));
        let (loaded, notify, size) = (self.loaded.clone(), self.notify, self.size);
        std::thread::spawn(move || {
            shell::init_com();
            for p in new {
                let i = shell::image_of(&p, size);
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
