//! Cover images: decode, thumbnail to the row's cover slot, and keep in an LRU cache.
//!
//! Covers arrive as JPEG/PNG bytes from the OPDS `image/thumbnail` links. They are decoded
//! once, scaled down to `MAX_COVER_HEIGHT`, and stored as `egui::ColorImage` so rows can paint
//! them without re-decoding. The cache is capped by total pixel bytes; the least recently
//! displayed cover is evicted first.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use egui::ColorImage;

/// Covers are scaled to at most this height; width follows the aspect ratio.
pub const MAX_COVER_HEIGHT: u32 = 300;

/// Eviction threshold: 200 MB of cached RGBA pixels.
pub const CACHE_LIMIT: usize = 200 * 1024 * 1024;

pub struct CoverCache {
    max_bytes: usize,
    entries: HashMap<String, Arc<ColorImage>>,
    /// Front is the least recently used entry.
    order: VecDeque<String>,
    bytes: usize,
    /// URLs whose fetch failed; they are never requested again.
    failed: HashSet<String>,
}

impl Default for CoverCache {
    fn default() -> Self {
        Self::new(CACHE_LIMIT)
    }
}

impl CoverCache {
    pub fn new(max_bytes: usize) -> Self {
        Self {
            max_bytes,
            entries: HashMap::new(),
            order: VecDeque::new(),
            bytes: 0,
            failed: HashSet::new(),
        }
    }

    pub fn get(&mut self, url: &str) -> Option<Arc<ColorImage>> {
        let image = self.entries.get(url).cloned()?;
        self.touch(url);
        Some(image)
    }

    pub fn contains(&self, url: &str) -> bool {
        self.entries.contains_key(url)
    }

    /// A cover fetch failed for this url (404, unreadable image); rows skip it.
    pub fn mark_failed(&mut self, url: &str) {
        self.failed.insert(url.to_string());
    }

    pub fn is_failed(&self, url: &str) -> bool {
        self.failed.contains(url)
    }

    /// Stores a decoded cover, then evicts least-recently-used entries until the total
    /// fits `max_bytes`. The new cover is the most recently used, so a single cover larger
    /// than the limit evicts everything else and stays alone.
    pub fn insert(&mut self, url: &str, image: Arc<ColorImage>) {
        let size = pixel_bytes(&image);
        if let Some(old) = self.entries.insert(url.to_string(), image) {
            self.bytes -= pixel_bytes(&old);
            self.order.retain(|u| u != url);
        }
        self.bytes += size;
        self.order.push_back(url.to_string());
        while self.bytes > self.max_bytes {
            let Some(victim) = self.order.pop_front() else {
                break;
            };
            if let Some(old) = self.entries.remove(&victim) {
                self.bytes -= pixel_bytes(&old);
            }
        }
    }

    /// Moves `url` to the most-recently-used end.
    fn touch(&mut self, url: &str) {
        if self.entries.contains_key(url) {
            self.order.retain(|u| u != url);
            self.order.push_back(url.to_string());
        }
    }

    pub fn total(&self) -> usize {
        self.bytes
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// RGBA bytes egui keeps for one image in its texture manager.
pub fn pixel_bytes(image: &ColorImage) -> usize {
    image.size[0] * image.size[1] * 4
}

/// Decodes JPEG/PNG bytes and scales to `MAX_COVER_HEIGHT` at most.
pub fn thumbnail(bytes: &[u8]) -> anyhow::Result<Arc<ColorImage>> {
    use anyhow::Context as _;
    let image = image::load_from_memory(bytes).context("decoding cover image")?;
    let (w, h) = (image.width(), image.height());
    if w == 0 || h == 0 {
        anyhow::bail!("cover image has zero size");
    }
    let (w, h) = scale_to_max_height(w, h);
    let small = image.resize(w, h, image::imageops::FilterType::Lanczos3);
    let rgba = small.to_rgba8();
    Ok(Arc::new(ColorImage::from_rgba_unmultiplied(
        [w as usize, h as usize],
        rgba.as_raw(),
    )))
}

/// Target size keeping the aspect ratio, with the height capped at `MAX_COVER_HEIGHT`.
pub fn scale_to_max_height(w: u32, h: u32) -> (u32, u32) {
    if h <= MAX_COVER_HEIGHT {
        return (w, h);
    }
    let w = ((w as f64) * (MAX_COVER_HEIGHT as f64) / (h as f64)).round() as u32;
    (w.max(1), MAX_COVER_HEIGHT)
}
