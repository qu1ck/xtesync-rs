//! Ported from image_processor.py: baseline JPEG conversion, resize to the device
//! box, Floyd-Steinberg dithering to the 4-level e-ink palette, contrast, Light
//! Novel mode, and generated covers.

use ab_glyph::{Font, FontArc, OutlineCurve, point};
use anyhow::{Context as _, Result};
use egui::FontDefinitions;
use image::codecs::jpeg::JpegEncoder;
use image::{
    ColorType, ExtendedColorType, GrayImage as Gray8, ImageEncoder, Luma, Rgb, RgbImage as Rgb8,
};

use super::OptimizeOptions;

pub const DEVICE_X4: (u32, u32) = (480, 800);
pub const DEVICE_X3: (u32, u32) = (528, 792);
pub const MAX_DIM: u32 = 1024;
pub const GRAY_LEVELS: [u8; 4] = [0, 85, 170, 255];

pub const SUPPORTED_EXTS: [&str; 8] = [
    ".png", ".gif", ".webp", ".bmp", ".jpeg", ".jpg", ".tif", ".tiff",
];

pub fn should_process(name: &str) -> bool {
    let lower = name.to_lowercase();
    SUPPORTED_EXTS.iter().any(|ext| lower.ends_with(ext))
}

#[derive(Debug, Clone, PartialEq)]
pub struct ImageResult {
    pub bytes: Vec<u8>,
    pub new_filename: String,
    pub format_key: String,
    pub details: String,
    pub was_converted: bool,
}

#[derive(Clone)]
enum Img {
    L(Gray8),
    Rgb(Rgb8),
}

impl Img {
    fn size(&self) -> (u32, u32) {
        match self {
            Img::L(g) => g.dimensions(),
            Img::Rgb(r) => r.dimensions(),
        }
    }

    fn into_luma(self) -> Img {
        match self {
            Img::L(g) => Img::L(g),
            Img::Rgb(r) => Img::L(rgb_to_luma(&r)),
        }
    }

    fn resize(self, w: u32, h: u32) -> Img {
        match self {
            Img::L(g) => Img::L(image::imageops::resize(
                &g,
                w,
                h,
                image::imageops::FilterType::Lanczos3,
            )),
            Img::Rgb(r) => Img::Rgb(image::imageops::resize(
                &r,
                w,
                h,
                image::imageops::FilterType::Lanczos3,
            )),
        }
    }

    fn crop(self, x: u32, y: u32, w: u32, h: u32) -> Img {
        match self {
            Img::L(g) => Img::L(image::imageops::crop_imm(&g, x, y, w, h).to_image()),
            Img::Rgb(r) => Img::Rgb(image::imageops::crop_imm(&r, x, y, w, h).to_image()),
        }
    }

    fn rotate_ccw(self) -> Img {
        match self {
            Img::L(g) => Img::L(image::imageops::rotate270(&g)),
            Img::Rgb(r) => Img::Rgb(image::imageops::rotate270(&r)),
        }
    }
}

/// PIL `thumbnail((max_w, max_h), LANCZOS)` semantics: shrink in place only
/// when the image exceeds the box; ratio keeps the aspect, never upscales.
fn fit_down(img: &mut Img, max_w: u32, max_h: u32) -> (u32, u32, bool) {
    let (w, h) = img.size();
    let ratio = (max_w as f64 / w as f64)
        .min(max_h as f64 / h as f64)
        .min(1.0);
    if ratio >= 1.0 {
        return (w, h, false);
    }
    let nw = ((w as f64 * ratio).round().max(1.0)) as u32;
    let nh = ((h as f64 * ratio).round().max(1.0)) as u32;
    *img = std::mem::replace(img, Img::L(Gray8::new(1, 1))).resize(nw, nh);
    (nw, nh, true)
}

/// ITU-R luminance, as PIL's `convert('L')`.
fn rgb_to_luma(r: &Rgb8) -> Gray8 {
    let (w, h) = r.dimensions();
    let mut out = Gray8::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let p = r.get_pixel(x, y);
            let l = (0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32) as u8;
            out[(x, y)] = Luma([l]);
        }
    }
    out
}

fn nearest_level(levels: &[u8], v: u8) -> u8 {
    levels
        .iter()
        .min_by_key(|l| ((**l) as i32 - v as i32).abs())
        .copied()
        .unwrap_or(v)
}

/// Floyd-Steinberg dithering to the device levels, raster order, error clamped
/// into 0..=255 (PIL's quantize dither).
fn floyd_steinberg_to_levels(img: &mut Gray8, levels: &[u8]) {
    let (w, h) = img.dimensions();
    let mut buf = img.to_vec();
    for y in 0..h {
        for x in 0..w {
            let old = buf[(x + y * w) as usize] as i32;
            let new = nearest_level(levels, buf[(x + y * w) as usize]) as i32;
            buf[(x + y * w) as usize] = new as u8;
            let e = old - new;
            let mut spread = |dx: i32, dy: i32, frac: f32| {
                let (nx, ny) = (x as i32 + dx, y as i32 + dy);
                if nx < 0 || ny < 0 || nx as u32 >= w || ny as u32 >= h {
                    return;
                }
                let idx = (nx as u32 + ny as u32 * w) as usize;
                let v = (buf[idx] as f32 + e as f32 * frac)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                buf[idx] = v;
            };
            spread(1, 0, 7.0 / 16.0);
            spread(0, 1, 5.0 / 16.0);
            spread(-1, 1, 3.0 / 16.0);
            spread(1, 1, 1.0 / 16.0);
        }
    }
    *img = Gray8::from_raw(w, h, buf).expect("buffer size matches");
}

fn quantize_nearest(img: &mut Gray8, levels: &[u8]) {
    for px in img.pixels_mut() {
        px[0] = nearest_level(levels, px[0]);
    }
}

/// PIL `ImageOps.autocontrast(img, cutoff=1)`: 1% of pixels at each histogram
/// end define lo/hi, mapped linearly to 0..255.
fn autocontrast(img: &mut Gray8, cutoff: usize) {
    let mut hist = [0usize; 256];
    for px in img.pixels() {
        hist[px[0] as usize] += 1;
    }
    let total = (img.width() * img.height()) as usize;
    let cutoff_count = total * cutoff / 100;
    let mut cum = 0usize;
    let mut lo = 0usize;
    for (i, &c) in hist.iter().enumerate() {
        cum += c;
        if cum > cutoff_count {
            lo = i;
            break;
        }
    }
    cum = 0;
    let mut hi = 255usize;
    for (i, &c) in hist.iter().enumerate() {
        cum += c;
        if cum > total - cutoff_count {
            hi = i;
            break;
        }
    }
    if lo >= hi {
        return;
    }
    let lut: Vec<u8> = (0..256)
        .map(|i| ((i - lo as i32) * 255 / (hi - lo) as i32).clamp(0, 255) as u8)
        .collect();
    for px in img.pixels_mut() {
        px[0] = lut[px[0] as usize];
    }
}

/// PIL `ImageEnhance.Contrast.enhance(factor)`: blend toward the mean gray.
fn contrast_boost(img: &mut Gray8, factor: f32) {
    let sum: u64 = img.pixels().map(|p| p[0] as u64).sum();
    let mean = sum as f32 / (img.width() * img.height()) as f32;
    for px in img.pixels_mut() {
        let v = mean + (px[0] as f32 - mean) * factor;
        px[0] = v.round().clamp(0.0, 255.0) as u8;
    }
}

fn encode_jpeg(img: &Img, quality: u8) -> Result<Vec<u8>> {
    let mut buf = Vec::new();
    match img {
        Img::L(g) => {
            let enc = JpegEncoder::new_with_quality(&mut buf, quality);
            let (w, h) = g.dimensions();
            enc.write_image(g.as_raw(), w, h, ExtendedColorType::L8)
                .context("encoding L8 jpeg")?;
        }
        Img::Rgb(r) => {
            // epubkit saves color JPEGs with subsampling=0 (4:4:4); the image
            // crate encoder is fixed at 4:2:2, which blurs chroma edges.
            let mut enc = jpeg_encoder::Encoder::new(&mut buf, quality);
            enc.set_sampling_factor(jpeg_encoder::SamplingFactor::R_4_4_4);
            let (w, h) = r.dimensions();
            enc.encode(r.as_raw(), w as u16, h as u16, jpeg_encoder::ColorType::Rgb)
                .context("encoding rgb jpeg")?;
            // jpeg_encoder writes component IDs 0,1,2; baseline JFIF requires
            // 1,2,3 (libjpeg decodes, strict firmware parsers may not).
            fix_component_ids(&mut buf);
        }
    }
    Ok(buf)
}

/// Renumber component IDs 0,1,2 → 1,2,3 in the SOF0, DHT, and SOS segments.
/// Walks markers segment by segment; entropy-coded data contains only 0xFF00
/// fill, which the walk skips.
fn fix_component_ids(buf: &mut [u8]) {
    let mut i = 0;
    while i + 1 < buf.len() {
        if buf[i] != 0xFF {
            i += 1;
            continue;
        }
        let m = buf[i + 1];
        if m == 0x00 || m == 0xD8 || (0xD0..=0xD7).contains(&m) {
            i += 2;
            continue;
        }
        if m == 0xD9 {
            return;
        }
        if i + 4 > buf.len() {
            return;
        }
        let len = u16::from_be_bytes([buf[i + 2], buf[i + 3]]) as usize;
        let payload = i + 4;
        let end = payload + len - 2;
        if end > buf.len() {
            return;
        }
        match m {
            0xC0 => {
                let n = buf[payload + 5] as usize;
                let mut p = payload + 6;
                for _ in 0..n {
                    if p < end {
                        buf[p] += 1;
                    }
                    p += 3;
                }
            }
            0xC4 => {
                if payload < end {
                    buf[payload] = (buf[payload] & 0xF0) | ((buf[payload] & 0xF) + 1);
                }
            }
            0xDA => {
                let ns = buf[payload] as usize;
                let mut p = payload + 1;
                for _ in 0..ns {
                    if p + 1 < end {
                        buf[p] += 1;
                        // Td = (dc_table << 4) | ac_table references the DHT
                        // ids, so its nibbles get renumbered too
                        let td = buf[p + 1];
                        buf[p + 1] = ((td >> 4) + 1) << 4 | ((td & 0xF) + 1);
                    }
                    p += 2;
                }
            }
            _ => {}
        }
        i = end;
    }
}

/// PIL `_handle_transparency`: composite alpha onto white.
fn normalize(img: image::DynamicImage) -> Img {
    match img.color() {
        ColorType::Rgba8 | ColorType::La8 => {
            let rgba = img.to_rgba8();
            let (w, h) = rgba.dimensions();
            let mut rgb = Rgb8::new(w, h);
            for y in 0..h {
                for x in 0..w {
                    let p = rgba.get_pixel(x, y);
                    let a = p[3] as f32 / 255.0;
                    rgb[(x, y)] = Rgb([
                        (255.0 * (1.0 - a) + p[0] as f32 * a) as u8,
                        (255.0 * (1.0 - a) + p[1] as f32 * a) as u8,
                        (255.0 * (1.0 - a) + p[2] as f32 * a) as u8,
                    ]);
                }
            }
            Img::Rgb(rgb)
        }
        ColorType::L8 => Img::L(img.to_luma8()),
        _ => Img::Rgb(img.to_rgb8()),
    }
}

pub fn process_image(bytes: &[u8], filename: &str, opts: &OptimizeOptions) -> Vec<ImageResult> {
    let ext = filename
        .rsplit('.')
        .next()
        .map(|e| format!(".{}", e.to_lowercase()))
        .unwrap_or_default();
    let stem = filename
        .rsplit_once('.')
        .map(|(s, _)| s)
        .unwrap_or(filename);

    let img = match image::load_from_memory(bytes) {
        Ok(img) => img,
        Err(e) => {
            return vec![ImageResult {
                bytes: bytes.to_vec(),
                new_filename: filename.to_string(),
                format_key: String::new(),
                details: format!("Skipped (corrupt: {e})"),
                was_converted: false,
            }];
        }
    };

    let base = normalize(img);

    // Light Novel mode: landscape images are split (very wide) or rotated 90° CCW.
    let parts: Vec<Img> = {
        let (w, h) = base.size();
        if opts.light_novel && w > h {
            if (w as f64 / h as f64) > 1.8 {
                let mid = w / 2;
                let right = base.clone().crop(mid, 0, w - mid, h);
                let left = base.crop(0, 0, mid, h);
                vec![right, left]
            } else {
                vec![base.rotate_ccw()]
            }
        } else {
            vec![base]
        }
    };

    let n = parts.len();
    let mut results = Vec::new();
    for (i, mut part) in parts.into_iter().enumerate() {
        let mut details_parts: Vec<String> = Vec::new();
        if ext != ".jpg" && ext != ".jpeg" {
            details_parts.push(format!(
                "{}->JPEG",
                ext.to_uppercase().trim_start_matches('.')
            ));
        }
        let (w, h) = part.size();
        if w > MAX_DIM || h > MAX_DIM {
            let (nw, nh, _) = fit_down(&mut part, MAX_DIM, MAX_DIM);
            details_parts.push(format!("clamped {w}x{h}->{nw}x{nh}"));
        }
        let (w, h) = part.size();
        if w > opts.width || h > opts.height {
            let (nw, nh, _) = fit_down(&mut part, opts.width, opts.height);
            details_parts.push(format!("resized {w}x{h}->{nw}x{nh}"));
        }

        let mut gray: Option<Gray8> = None;
        if opts.grayscale {
            part = part.into_luma();
            let mut g = match &part {
                Img::L(g) => g.clone(),
                Img::Rgb(r) => rgb_to_luma(r),
            };
            if opts.contrast {
                if opts.quantize {
                    autocontrast(&mut g, 1);
                }
                contrast_boost(&mut g, opts.contrast_factor);
            }
            if opts.quantize {
                if opts.dither {
                    floyd_steinberg_to_levels(&mut g, &opts.gray_levels);
                } else {
                    quantize_nearest(&mut g, &opts.gray_levels);
                }
                details_parts.push(format!("{}-level grayscale", opts.gray_levels.len()));
            } else {
                details_parts.push("grayscale".to_string());
            }
            if opts.contrast {
                details_parts.push(format!("contrast {}x", trim_float(opts.contrast_factor)));
            }
            gray = Some(g);
        }

        let encoded = match gray {
            Some(g) => {
                part = Img::L(g);
                encode_jpeg(&part, opts.quality)
            }
            None => {
                if opts.contrast {
                    // Contrast on color images approximated by boosting luminance
                    // deviation; keep the rgb channels, apply per channel.
                    if let Img::Rgb(r) = &mut part {
                        contrast_boost_rgb(r, opts.contrast_factor);
                    }
                    details_parts.push(format!("contrast {}x", trim_float(opts.contrast_factor)));
                }
                encode_jpeg(&part, opts.quality)
            }
        };

        let new_filename = if n > 1 {
            format!("{stem}_part{}.jpg", i + 1)
        } else {
            format!("{stem}.jpg")
        };
        if n > 1 {
            details_parts.insert(0, format!("split part {}/{}", i + 1, n));
        }
        match encoded {
            Ok(b) => {
                let details = if details_parts.is_empty() {
                    "baseline JPEG".to_string()
                } else {
                    details_parts.join(", ")
                };
                results.push(ImageResult {
                    bytes: b,
                    new_filename,
                    format_key: details.split(',').next().unwrap_or("").trim().to_string(),
                    details,
                    was_converted: true,
                });
            }
            Err(e) => results.push(ImageResult {
                bytes: Vec::new(),
                new_filename,
                format_key: String::new(),
                details: format!("Skipped (corrupt: {e})"),
                was_converted: false,
            }),
        }
    }
    results
}

fn trim_float(f: f32) -> String {
    if f == f.round() {
        format!("{}", f.round() as i32)
    } else {
        format!("{f}")
    }
}

/// PIL `ImageEnhance.Contrast.enhance(factor)` on an RGB image: every channel
/// blends toward one shared scalar, the rounded luminance mean
/// (`int(Stat(convert('L')).mean + 0.5)`). Centering per-channel on the L mean
/// is what stretches channel means apart and gains saturation; boosting each
/// channel toward its own mean leaves color separation frozen (washed-out).
fn contrast_boost_rgb(r: &mut Rgb8, factor: f32) {
    let (w, h) = r.dimensions();
    let total = (w * h) as f64;
    let mut sum: u64 = 0;
    for p in r.pixels() {
        sum += (0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32) as u8 as u64;
    }
    let mean = (sum as f64 / total + 0.5) as f32;
    for px in r.pixels_mut() {
        for c in 0..3 {
            let v = mean + (px[c] as f32 - mean) * factor;
            px[c] = v.round().clamp(0.0, 255.0) as u8;
        }
    }
}

/// Generate a device-sized cover from title/author using egui's embedded Hack
/// font (no system fonts in the sandbox), quantized to the device levels.
pub fn generate_cover(
    title: &str,
    author: &str,
    w: u32,
    h: u32,
    levels: Option<&[u8]>,
) -> Result<Vec<u8>> {
    let mut img = Gray8::from_pixel(w, h, Luma([255]));
    // 2px rectangle outline at inset 20, value 180
    for t in 0..2u32 {
        for x in 20..w - 20 {
            img[(x, 20 + t)] = Luma([180]);
            img[(x, h - 21 - t)] = Luma([180]);
        }
        for y in 20..h - 20 {
            img[(20 + t, y)] = Luma([180]);
            img[(w - 21 - t, y)] = Luma([180]);
        }
    }

    let font_data = FontDefinitions::default().font_data["Hack"].font.clone();
    let font = FontArc::try_from_vec(font_data.as_ref().to_vec()).context("Hack font")?;

    let title_size = 36.0;
    let author_size = 24.0;
    let max_text_width = w as f32 - 80.0;
    let mut y = h as f32 / 3.0;

    for line in wrap(&font, title, title_size, max_text_width) {
        let x = (w as f32 - measure(&font, &line, title_size)) / 2.0;
        draw_line(&mut img, &font, &line, title_size, x, y + title_size, 30);
        y += title_size + 8.0;
    }
    if !author.is_empty() {
        y += 40.0;
        for line in wrap(&font, author, author_size, max_text_width) {
            let x = (w as f32 - measure(&font, &line, author_size)) / 2.0;
            draw_line(&mut img, &font, &line, author_size, x, y + author_size, 100);
            y += author_size + 6.0;
        }
    }

    if let Some(levels) = levels {
        floyd_steinberg_to_levels(&mut img, levels);
    }

    let mut buf = Vec::new();
    let enc = JpegEncoder::new_with_quality(&mut buf, 85);
    enc.write_image(img.as_raw(), w, h, ExtendedColorType::L8)
        .context("encoding cover")?;
    Ok(buf)
}

fn measure(font: &FontArc, text: &str, size: f32) -> f32 {
    let scale = size / font.units_per_em().unwrap_or(1000.0);
    text.chars()
        .map(|c| font.h_advance_unscaled(font.glyph_id(c)) * scale)
        .sum()
}

fn wrap(font: &FontArc, text: &str, size: f32, max_w: f32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        let test = if current.is_empty() {
            word.to_string()
        } else {
            format!("{current} {word}")
        };
        if measure(font, &test, size) <= max_w {
            current = test;
        } else {
            if !current.is_empty() {
                lines.push(std::mem::take(&mut current));
            }
            current = word.to_string();
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}

fn draw_line(
    img: &mut Gray8,
    font: &FontArc,
    text: &str,
    size: f32,
    x: f32,
    baseline: f32,
    fill: u8,
) {
    let (w, h) = img.dimensions();
    let mut raster = ab_glyph_rasterizer::Rasterizer::new(w as usize, h as usize);
    let scale = size / font.units_per_em().unwrap_or(1000.0);
    let mut pen = x;
    for c in text.chars() {
        let id = font.glyph_id(c);
        if let Some(outline) = font.outline(id) {
            for curve in &outline.curves {
                let transform =
                    |p: ab_glyph::Point| point(p.x * scale + pen, baseline - p.y * scale);
                match curve {
                    OutlineCurve::Line(p0, p1) => raster.draw_line(transform(*p0), transform(*p1)),
                    OutlineCurve::Quad(p0, p1, p2) => {
                        raster.draw_quad(transform(*p0), transform(*p1), transform(*p2))
                    }
                    OutlineCurve::Cubic(p0, p1, p2, p3) => raster.draw_cubic(
                        transform(*p0),
                        transform(*p1),
                        transform(*p2),
                        transform(*p3),
                    ),
                }
            }
        }
        pen += font.h_advance_unscaled(id) * scale;
    }
    raster.for_each_pixel(|idx, alpha| {
        let px = idx as u32;
        let x = px % w;
        let y = px / w;
        if x < w && y < h {
            let v = (255.0 * (1.0 - alpha) + fill as f32 * alpha).round() as u8;
            img[(x, y)] = Luma([v]);
        }
    });
}
