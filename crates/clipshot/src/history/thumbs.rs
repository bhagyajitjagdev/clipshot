//! Thumbnails for the history window: decoded and scaled off the main loop
//! and kept for the life of the process, keyed by path and modification
//! time (HI-09).

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};

use gtk::{gdk, gio};

/// Longest side of a thumbnail: a 214 px card at 200% scale.
const SIZE: u32 = 440;
/// How many thumbnails to keep (about 60 MB at most).
const KEEP: usize = 150;

#[derive(Clone)]
pub struct Thumb {
    pub texture: gdk::Texture,
    /// The full image's size.
    pub width: u32,
    pub height: u32,
}

#[derive(Default)]
struct Cache {
    map: HashMap<(PathBuf, i64), Thumb>,
    order: VecDeque<(PathBuf, i64)>,
}

thread_local! {
    static CACHE: RefCell<Cache> = RefCell::default();
}

pub fn cached(path: &Path, modified: i64) -> Option<Thumb> {
    CACHE.with(|c| c.borrow().map.get(&(path.to_path_buf(), modified)).cloned())
}

fn make(path: &Path) -> Option<Thumb> {
    let full = gdk::Texture::from_filename(path).ok()?;
    let pixels = crate::save::download(&full).ok()?;
    let (width, height) = (pixels.width(), pixels.height());
    let texture = crate::editor::render::texture_from(pixels.scaled_to_fit(SIZE));
    Some(Thumb {
        texture,
        width,
        height,
    })
}

fn remember(key: (PathBuf, i64), thumb: Thumb) {
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if c.map.insert(key.clone(), thumb).is_none() {
            c.order.push_back(key);
        }
        while c.order.len() > KEEP {
            if let Some(old) = c.order.pop_front() {
                c.map.remove(&old);
            }
        }
    });
}

/// Decodes a thumbnail now, on this thread (for the dumps).
pub fn load_now(path: &Path, modified: i64) {
    if let Some(t) = make(path) {
        remember((path.to_path_buf(), modified), t);
    }
}

/// The thumbnail of `path`, from the cache or decoded in a worker thread.
pub async fn load(path: PathBuf, modified: i64) -> Option<Thumb> {
    if let Some(t) = cached(&path, modified) {
        return Some(t);
    }
    let key = (path.clone(), modified);
    let thumb = gio::spawn_blocking(move || make(&path))
        .await
        .ok()
        .flatten()?;
    remember(key, thumb.clone());
    Some(thumb)
}
