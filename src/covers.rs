//! Cover images: decode, thumbnail to the row's cover slot, and keep in an LRU cache.
//!
//! Covers arrive as JPEG/PNG bytes from the OPDS `image/thumbnail` links. They are decoded
//! once, scaled down to the configured `cover_size` height, and stored as `egui::ColorImage`
//! so rows can paint them without re-decoding. The cache is capped by total pixel bytes; the
//! displayed cover is evicted first.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use egui::ColorImage;
/// The configured cover height is clamped to this range.
pub const MIN_COVER_SIZE: u32 = 30;
pub const MAX_COVER_SIZE: u32 = 1000;
/// Default cover height: width follows the aspect ratio.
pub const DEFAULT_COVER_SIZE: u32 = 250;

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

    /// Drops every cached cover; sizes change with the configured cover height.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.bytes = 0;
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

/// Decodes JPEG/PNG bytes and scales to `max_h` at most.
pub fn thumbnail(bytes: &[u8], max_h: u32) -> anyhow::Result<Arc<ColorImage>> {
    use anyhow::Context as _;
    let image = image::load_from_memory(bytes).context("decoding cover image")?;
    let (w, h) = (image.width(), image.height());
    if w == 0 || h == 0 {
        anyhow::bail!("cover image has zero size");
    }
    let (w, h) = scale_to_max_height(w, h, max_h);
    // `resize` keeps the aspect ratio and can land a pixel short of the target, so the
    // bytes would no longer match `ColorImage::new`'s `[w, h]` assert in epaint.
    let small = image.resize_exact(w, h, image::imageops::FilterType::Lanczos3);
    let rgba = small.to_rgba8();
    debug_assert_eq!(rgba.len(), (w as usize) * (h as usize) * 4);
    Ok(Arc::new(ColorImage::from_rgba_unmultiplied(
        [w as usize, h as usize],
        rgba.as_raw(),
    )))
}

/// Target size keeping the aspect ratio, with the height capped at `max_h`.
pub fn scale_to_max_height(w: u32, h: u32, max_h: u32) -> (u32, u32) {
    if h <= max_h {
        return (w, h);
    }
    let w = ((w as f64) * (max_h as f64) / (h as f64)).round() as u32;
    (w.max(1), max_h)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Regression for the worker panic: a 327×500 cover scaled to height 210 targets
    /// [137, 210], but aspect-preserving `resize` landed at 137×209 — one row short —
    /// and epaint's `ColorImage` size assert failed with exactly the observed sizes.
    #[test]
    fn thumbnail_rgba_matches_the_scaled_size() {
        let buffer = image::ImageBuffer::from_pixel(327, 500, image::Rgb([70, 120, 160]));
        let mut bytes = Vec::new();
        {
            use image::ImageEncoder as _;
            image::codecs::png::PngEncoder::new(&mut bytes)
                .write_image(&buffer, 327, 500, image::ExtendedColorType::Rgb8)
                .expect("encode png");
        }
        let small = thumbnail(&bytes, 210).expect("thumbnail");
        assert_eq!(small.size, [137, 210], "the scaled target size");
        assert_eq!(
            pixel_bytes(&small),
            137 * 210 * 4,
            "bytes fill the size exactly"
        );
    }
}
