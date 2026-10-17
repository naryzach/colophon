//! Pixels: rendering a page to a picture, extracting embedded images, and encoding both.

use super::collect::ComplexRec;
use colophon_core::geom::{Color, Rect};
use hayro::hayro_interpret::util::x_y_advances;
use hayro::hayro_interpret::{CacheKey, FillRule, Image, ImageData, InterpreterSettings, Paint};
use hayro::hayro_syntax::Filter;
use hayro::hayro_syntax::page::Page;
use hayro::kurbo::{Affine, Point, Rect as KRect};
use hayro::vello_cpu::color::palette::css::{TRANSPARENT, WHITE};
use hayro::vello_cpu::color::{AlphaColor, Srgb};
use hayro::vello_cpu::peniko::Fill;
use hayro::vello_cpu::{Pixmap, RasterizerSettings, RenderContext, Resources, TargetInit};
use hayro::{PixmapSettings, RenderCache, RenderSettings};
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::{CompressionType, FilterType as PngFilter, PngEncoder};
use image::imageops::{self, FilterType};
use image::{ExtendedColorType, GrayImage, ImageEncoder, RgbImage, RgbaImage};
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

/// Where assets are written, shared by all workers.
pub(crate) struct Assets {
    dir: PathBuf,
    written: Mutex<HashSet<String>>,
    pub count: AtomicUsize,
    pub bytes: AtomicU64,
}

impl Assets {
    pub fn new(dir: PathBuf) -> Assets {
        Assets { dir, written: Mutex::new(HashSet::new()), count: AtomicUsize::new(0), bytes: AtomicU64::new(0) }
    }

    /// Writes `data` as `rel` (an asset path such as `images/p1.png`) unless that path was already written.
    pub fn store(&self, rel: &str, data: &[u8]) -> io::Result<()> {
        if !self.written.lock().unwrap_or_else(PoisonError::into_inner).insert(rel.to_string()) {
            return Ok(());
        }
        let path = self.dir.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, data)?;
        self.count.fetch_add(1, Ordering::Relaxed);
        self.bytes.fetch_add(data.len() as u64, Ordering::Relaxed);
        Ok(())
    }
}

/// What image extraction needs: where to write, and which pictures were already written.
pub(crate) struct ImageCtx<'s> {
    pub assets: &'s Assets,
    /// Variant key -> (asset path, has alpha).
    pub known: &'s Mutex<HashMap<String, (String, bool)>>,
    pub jpeg_quality: u8,
}

/// An embedded picture placed on a page.
#[derive(Debug, Clone)]
pub(crate) struct ImageRec {
    pub seq: u32,
    /// The box before rotation.
    pub frame: Rect,
    pub rotation: f32,
    pub asset: String,
    pub opacity: f32,
}

pub(crate) enum Pix {
    Gray(GrayImage),
    Rgb(RgbImage),
    Rgba(RgbaImage),
}

impl Pix {
    fn dims(&self) -> (u32, u32) {
        match self {
            Pix::Gray(i) => i.dimensions(),
            Pix::Rgb(i) => i.dimensions(),
            Pix::Rgba(i) => i.dimensions(),
        }
    }

    fn resize(self, w: u32, h: u32) -> Pix {
        match self {
            Pix::Gray(i) => Pix::Gray(imageops::resize(&i, w, h, FilterType::Lanczos3)),
            Pix::Rgb(i) => Pix::Rgb(imageops::resize(&i, w, h, FilterType::Lanczos3)),
            Pix::Rgba(i) => Pix::Rgba(imageops::resize(&i, w, h, FilterType::Lanczos3)),
        }
    }

    fn crop(self, x: u32, y: u32, w: u32, h: u32) -> Pix {
        match self {
            Pix::Gray(i) => Pix::Gray(imageops::crop_imm(&i, x, y, w, h).to_image()),
            Pix::Rgb(i) => Pix::Rgb(imageops::crop_imm(&i, x, y, w, h).to_image()),
            Pix::Rgba(i) => Pix::Rgba(imageops::crop_imm(&i, x, y, w, h).to_image()),
        }
    }

    fn flip_vertical(self) -> Pix {
        match self {
            Pix::Gray(mut i) => {
                imageops::flip_vertical_in_place(&mut i);
                Pix::Gray(i)
            }
            Pix::Rgb(mut i) => {
                imageops::flip_vertical_in_place(&mut i);
                Pix::Rgb(i)
            }
            Pix::Rgba(mut i) => {
                imageops::flip_vertical_in_place(&mut i);
                Pix::Rgba(i)
            }
        }
    }
}

fn png_bytes(raw: &[u8], w: u32, h: u32, color: ExtendedColorType) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    PngEncoder::new_with_quality(&mut out, CompressionType::Default, PngFilter::Adaptive).write_image(raw, w, h, color).map_err(|e| format!("PNG encoding failed: {e}"))?;
    Ok(out)
}

fn jpeg_bytes(raw: &[u8], w: u32, h: u32, color: ExtendedColorType, quality: u8) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, quality).write_image(raw, w, h, color).map_err(|e| format!("JPEG encoding failed: {e}"))?;
    Ok(out)
}

/// Picks PNG for flat artwork and text, JPEG for continuous-tone pictures. Returns the bytes and extension.
pub(crate) fn encode(pix: &Pix, quality: u8) -> Result<(Vec<u8>, &'static str), String> {
    let (w, h) = pix.dims();
    let (raw, color): (&[u8], ExtendedColorType) = match pix {
        Pix::Gray(i) => (i.as_raw(), ExtendedColorType::L8),
        Pix::Rgb(i) => (i.as_raw(), ExtendedColorType::Rgb8),
        Pix::Rgba(i) => (i.as_raw(), ExtendedColorType::Rgba8),
    };
    let png = png_bytes(raw, w, h, color)?;
    if matches!(pix, Pix::Rgba(_)) {
        return Ok((png, "png"));
    }
    let pixels = u64::from(w) * u64::from(h);
    // Text and flat artwork compress to a few hundredths of a byte per pixel as PNG; a page with a photograph on it
    // needs 0.25 or more, and as a JPEG it is a third of the size.
    if pixels > 40_000 && png.len() as f64 > 0.12 * pixels as f64 {
        let jpg = jpeg_bytes(raw, w, h, color, quality)?;
        if jpg.len() < png.len() {
            return Ok((jpg, "jpg"));
        }
    }
    Ok((png, "png"))
}

/// Renders a page at `px_per_pt` pixels per PDF point on a white background.
pub(crate) fn render_page<'a>(page: &'a Page<'a>, cache: &RenderCache<'a>, settings: &InterpreterSettings, px_per_pt: f32) -> Pix {
    let pm = hayro::render(page, cache, settings, &RenderSettings::default(), &PixmapSettings { x_scale: px_per_pt, y_scale: px_per_pt, bg_color: WHITE });
    let (w, h) = (u32::from(pm.width()), u32::from(pm.height()));
    let src = pm.data_as_u8_slice();
    let mut rgb = Vec::with_capacity((w * h * 3) as usize);
    for px in src.as_chunks::<4>().0 {
        // The background is opaque white, so premultiplied and straight alpha agree.
        rgb.extend_from_slice(&px[..3]);
    }
    Pix::Rgb(RgbImage::from_raw(w, h, rgb).unwrap_or_else(|| RgbImage::new(w.max(1), h.max(1))))
}

/// Draws recorded vector paths again, alone, into a transparent picture covering `region` (book px).
///
/// `scale` is the number of picture pixels per book pixel. Returns the PNG bytes.
pub(crate) fn render_vectors(ops: &[&ComplexRec], region: Rect, scale: f32) -> Option<Vec<u8>> {
    let scale = scale.min(8000.0 / region.w.max(region.h).max(1.0)).max(0.1);
    let (w, h) = ((region.w * scale).ceil().max(1.0) as u32, (region.h * scale).ceil().max(1.0) as u32);
    let (w16, h16) = (u16::try_from(w).ok()?, u16::try_from(h).ok()?);
    let mut ctx = RenderContext::new(w16, h16);
    let base = Affine::scale(f64::from(scale)) * Affine::translate((-f64::from(region.x), -f64::from(region.y)));
    for op in ops {
        if op.pattern {
            continue;
        }
        ctx.set_transform(Affine::IDENTITY);
        if let Some(c) = op.clip {
            ctx.set_fill_rule(Fill::NonZero);
            ctx.push_clip_rect(&(base.transform_rect_bbox(c)));
        }
        ctx.set_transform(base);
        ctx.set_paint(AlphaColor::<Srgb>::from_rgba8(op.color.r, op.color.g, op.color.b, op.color.a));
        if let Some(rule) = op.fill {
            ctx.set_fill_rule(if rule == FillRule::EvenOdd { Fill::EvenOdd } else { Fill::NonZero });
            ctx.fill_path(&op.path);
        }
        if let Some(stroke) = &op.stroke {
            ctx.set_stroke(stroke.clone());
            ctx.stroke_path(&op.path);
        }
        if op.clip.is_some() {
            ctx.pop_clip();
        }
    }
    ctx.flush();
    let mut pm = Pixmap::new(w16, h16);
    ctx.render_with(&mut pm, &mut Resources::default(), RasterizerSettings { target_init: TargetInit::Clear(TRANSPARENT), ..Default::default() });
    let mut raw = Vec::with_capacity((w * h * 4) as usize);
    for px in pm.data_as_u8_slice().as_chunks::<4>().0 {
        let a = u32::from(px[3]);
        if a == 0 {
            raw.extend_from_slice(&[0, 0, 0, 0]);
        } else {
            // Premultiplied -> straight alpha.
            let un = |c: u8| ((u32::from(c) * 255 + a / 2) / a).min(255) as u8;
            raw.extend_from_slice(&[un(px[0]), un(px[1]), un(px[2]), px[3]]);
        }
    }
    png_bytes(&raw, w, h, ExtendedColorType::Rgba8).ok()
}

/// Components of a JPEG (1 gray, 3 colour, 4 CMYK) and its size, read from the first SOF marker.
fn jpeg_info(d: &[u8]) -> Option<(u8, u32, u32)> {
    if d.get(..2)? != [0xFF, 0xD8] {
        return None;
    }
    let mut i = 2;
    while i + 4 <= d.len() {
        if d[i] != 0xFF {
            i += 1;
            continue;
        }
        let m = d[i + 1];
        if m == 0xFF {
            i += 1;
            continue;
        }
        if (0xD0..=0xD9).contains(&m) || m == 0x01 {
            i += 2;
            continue;
        }
        let len = usize::from(u16::from_be_bytes([d[i + 2], d[i + 3]]));
        if (0xC0..=0xCF).contains(&m) && !matches!(m, 0xC4 | 0xC8 | 0xCC) {
            let s = d.get(i + 4..i + 4 + 6)?;
            let h = u32::from(u16::from_be_bytes([s[1], s[2]]));
            let w = u32::from(u16::from_be_bytes([s[3], s[4]]));
            return Some((s[5], w, h));
        }
        i += 2 + len;
    }
    None
}

fn variant_name(key: &str) -> String {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    key.hash(&mut h);
    format!("{:016x}", h.finish())
}

/// Extracts an image the interpreter placed with transform `t` (image pixels -> book px).
///
/// Returns `Ok(None)` for images that are invisible or off-page.
pub(crate) fn place_image(ctx: &ImageCtx<'_>, image: &Image<'_, '_>, t: Affine, clip: Option<KRect>, seq: u32, opacity: f32) -> Result<Option<ImageRec>, String> {
    let (w, h) = (image.width(), image.height());
    if w == 0 || h == 0 {
        return Ok(None);
    }
    let c = t.as_coeffs();
    let (xv, yv) = x_y_advances(&t);
    let (fw, fh) = (xv.hypot() * f64::from(w), yv.hypot() * f64::from(h));
    if !(fw.is_finite() && fh.is_finite()) || fw < 0.5 || fh < 0.5 {
        return Ok(None);
    }
    let centre = t * Point::new(f64::from(w) / 2.0, f64::from(h) / 2.0);
    let det = c[0] * c[3] - c[1] * c[2];
    let rotation = if c[1].abs() < 1e-9 && c[0] > 0.0 { 0.0 } else { c[1].atan2(c[0]).to_degrees() };
    let flip = det < 0.0;
    let mut frame = KRect::new(centre.x - fw / 2.0, centre.y - fh / 2.0, centre.x + fw / 2.0, centre.y + fh / 2.0);

    // A rectangular clip that cuts into an upright picture crops it.
    let mut crop: Option<(f64, f64, f64, f64)> = None;
    if let Some(cl) = clip
        && rotation == 0.0
        && !flip
    {
        let vis = frame.intersect(cl);
        if vis.width() < 1.0 || vis.height() < 1.0 {
            return Ok(None);
        }
        if vis.width() < frame.width() - 1.0 || vis.height() < frame.height() - 1.0 {
            crop = Some(((vis.x0 - frame.x0) / frame.width(), (vis.y0 - frame.y0) / frame.height(), (vis.x1 - frame.x0) / frame.width(), (vis.y1 - frame.y0) / frame.height()));
            frame = vis;
        }
    }
    let (tw, th) = ((frame.width() * 2.0).ceil().max(1.0) as u32, (frame.height() * 2.0).ceil().max(1.0) as u32);
    let crop_name = crop.map_or(String::new(), |(a, b, c, d)| format!("c{:.3},{:.3},{:.3},{:.3}", a, b, c, d));
    let key = format!("{:032x}-{tw}x{th}-{}{}", image.cache_key(), if flip { "f" } else { "" }, crop_name);

    let rec = |asset: String| ImageRec { seq, frame: Rect::new(frame.x0 as f32, frame.y0 as f32, frame.width() as f32, frame.height() as f32), rotation: rotation as f32, asset, opacity };
    if let Some((asset, _)) = ctx.known.lock().unwrap_or_else(PoisonError::into_inner).get(&key) {
        return Ok(Some(rec(asset.clone())));
    }

    // Straight copy of a JPEG when nothing has to change.
    if let (Image::Raster(r), None, false) = (image, crop, flip) {
        let stream = r.stream();
        let d = stream.dict();
        let plain = stream.filters().as_slice() == [Filter::DctDecode] && !["SMask", "Mask", "Decode", "ImageMask"].iter().any(|k| d.contains_key(k));
        if plain {
            let raw = stream.raw_data();
            if let Some((comps, jw, jh)) = jpeg_info(&raw)
                && matches!(comps, 1 | 3)
                && f64::from(jw) <= f64::from(tw) * 1.25
                && f64::from(jh) <= f64::from(th) * 1.25
            {
                let asset = format!("images/pdf-{}.jpg", variant_name(&key));
                ctx.assets.store(&asset, &raw).map_err(|e| format!("could not write {asset}: {e}"))?;
                ctx.known.lock().unwrap_or_else(PoisonError::into_inner).insert(key, (asset.clone(), false));
                return Ok(Some(rec(asset)));
            }
        }
    }

    let mut pix: Option<Pix> = None;
    match image {
        Image::Raster(r) => {
            r.with_rgba(
                |data, alpha| {
                    let base = match data {
                        ImageData::Rgb(d) => RgbImage::from_raw(d.width, d.height, d.data).map(Pix::Rgb),
                        ImageData::Luma(d) => GrayImage::from_raw(d.width, d.height, d.data).map(Pix::Gray),
                    };
                    pix = base.map(|b| match (b, alpha) {
                        (b, None) => b,
                        (b, Some(a)) => {
                            let (bw, bh) = b.dims();
                            let mask = GrayImage::from_raw(a.width, a.height, a.data).map(|m| if m.dimensions() == (bw, bh) { m } else { imageops::resize(&m, bw, bh, FilterType::Triangle) });
                            match (b, mask) {
                                (Pix::Rgb(rgb), Some(m)) => {
                                    let mut out = RgbaImage::new(bw, bh);
                                    for (x, y, p) in out.enumerate_pixels_mut() {
                                        let s = rgb.get_pixel(x, y);
                                        *p = image::Rgba([s[0], s[1], s[2], m.get_pixel(x, y)[0]]);
                                    }
                                    Pix::Rgba(out)
                                }
                                (Pix::Gray(g), Some(m)) => {
                                    let mut out = RgbaImage::new(bw, bh);
                                    for (x, y, p) in out.enumerate_pixels_mut() {
                                        let v = g.get_pixel(x, y)[0];
                                        *p = image::Rgba([v, v, v, m.get_pixel(x, y)[0]]);
                                    }
                                    Pix::Rgba(out)
                                }
                                (b, _) => b,
                            }
                        }
                    });
                },
                Some((tw, th)),
            );
        }
        Image::Stencil(s) => {
            s.with_stencil(
                |mask, paint| {
                    let col = match paint {
                        Paint::Color(c) => {
                            let [r, g, b, _] = c.to_rgba().to_rgba8();
                            Color::rgb(r, g, b)
                        }
                        Paint::Pattern(_) => Color::BLACK,
                    };
                    let mut out = RgbaImage::new(mask.width, mask.height);
                    for (i, p) in out.pixels_mut().enumerate() {
                        *p = image::Rgba([col.r, col.g, col.b, mask.data.get(i).copied().unwrap_or(0)]);
                    }
                    pix = Some(Pix::Rgba(out));
                },
                Some((tw, th)),
            );
        }
    }
    let Some(mut pix) = pix else { return Err("an image could not be decoded".into()) };

    if let Some((x0, y0, x1, y1)) = crop {
        let (pw, ph) = pix.dims();
        let cx = (x0 * f64::from(pw)).floor() as u32;
        let cy = (y0 * f64::from(ph)).floor() as u32;
        let cw = (((x1 - x0) * f64::from(pw)).ceil() as u32).clamp(1, pw.saturating_sub(cx).max(1));
        let ch = (((y1 - y0) * f64::from(ph)).ceil() as u32).clamp(1, ph.saturating_sub(cy).max(1));
        pix = pix.crop(cx.min(pw.saturating_sub(1)), cy.min(ph.saturating_sub(1)), cw, ch);
    }
    if flip {
        pix = pix.flip_vertical();
    }
    // Do not keep more pixels than twice what the page shows.
    let (pw, ph) = pix.dims();
    let scale = (f64::from(tw) / f64::from(pw)).min(f64::from(th) / f64::from(ph));
    if scale < 0.8 {
        pix = pix.resize(((f64::from(pw) * scale).round() as u32).max(1), ((f64::from(ph) * scale).round() as u32).max(1));
    }
    let alpha = matches!(pix, Pix::Rgba(_));
    let (bytes, ext) = encode(&pix, ctx.jpeg_quality)?;
    let asset = format!("images/pdf-{}.{ext}", variant_name(&key));
    ctx.assets.store(&asset, &bytes).map_err(|e| format!("could not write {asset}: {e}"))?;
    ctx.known.lock().unwrap_or_else(PoisonError::into_inner).insert(key, (asset.clone(), alpha));
    Ok(Some(rec(asset)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jpeg_header_is_read_without_decoding() {
        // SOI, APP0 (16 bytes), SOF0: 8 bit, 20 x 10, 3 components.
        let mut d = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10];
        d.extend_from_slice(&[0; 14]);
        d.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x11, 0x08, 0x00, 0x0A, 0x00, 0x14, 0x03]);
        assert_eq!(jpeg_info(&d), Some((3, 20, 10)));
        assert_eq!(jpeg_info(b"not a jpeg"), None);
    }

    #[test]
    fn flat_images_stay_png_and_noisy_ones_become_jpeg() {
        let flat = Pix::Rgb(RgbImage::from_pixel(300, 300, image::Rgb([200, 30, 30])));
        assert_eq!(encode(&flat, 85).unwrap().1, "png");
        let mut noisy = RgbImage::new(300, 300);
        let mut s = 12345u32;
        for p in noisy.pixels_mut() {
            s = s.wrapping_mul(1664525).wrapping_add(1013904223);
            *p = image::Rgb([(s >> 8) as u8, (s >> 16) as u8, (s >> 24) as u8]);
        }
        assert_eq!(encode(&Pix::Rgb(noisy), 85).unwrap().1, "jpg");
        // Alpha always needs PNG.
        let a = Pix::Rgba(RgbaImage::from_pixel(10, 10, image::Rgba([1, 2, 3, 4])));
        assert_eq!(encode(&a, 85).unwrap().1, "png");
    }

    #[test]
    fn assets_are_written_once() {
        let dir = tempfile::tempdir().unwrap();
        let a = Assets::new(dir.path().to_path_buf());
        a.store("images/x.png", b"abc").unwrap();
        a.store("images/x.png", b"different").unwrap();
        assert_eq!(std::fs::read(dir.path().join("images/x.png")).unwrap(), b"abc");
        assert_eq!(a.count.load(Ordering::Relaxed), 1);
        assert_eq!(a.bytes.load(Ordering::Relaxed), 3);
    }

    #[test]
    fn variant_names_are_stable_and_distinct() {
        assert_eq!(variant_name("a"), variant_name("a"));
        assert_ne!(variant_name("a"), variant_name("b"));
        assert_eq!(variant_name("a").len(), 16);
    }
}
