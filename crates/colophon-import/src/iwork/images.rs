//! Pictures that browsers and EPUB readers cannot show are converted to PNG.
//!
//! Keynote keeps what was pasted or dropped in as is: PNG and JPEG (copied unchanged), **TIFF**
//! (decoded here) and **PDF** (macOS pastes pictures as a one-page PDF that wraps a single Flate
//! compressed bitmap plus a grey soft mask; that bitmap is extracted). Any other PDF (vector
//! artwork, several pictures) cannot be drawn without a PDF renderer and is reported as unsupported.

use flate2::read::ZlibDecoder;
use std::collections::HashMap;
use std::io::{Cursor, Read};

/// Largest bitmap this converter will expand (pixels).
const MAX_PIXELS: u64 = 120_000_000;

pub fn encode_png(w: u32, h: u32, color: png::ColorType, data: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(color);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().map_err(|e| e.to_string())?;
        writer.write_image_data(data).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

/// TIFF -> PNG (8-bit grey, grey+alpha, RGB or RGBA; 16-bit samples are reduced to 8 bits).
pub fn tiff_to_png(bytes: &[u8]) -> Result<Vec<u8>, String> {
    use tiff::ColorType;
    use tiff::decoder::{Decoder, DecodingResult};
    let mut dec = Decoder::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let (w, h) = dec.dimensions().map_err(|e| e.to_string())?;
    if u64::from(w) * u64::from(h) > MAX_PIXELS {
        return Err(format!("{w}x{h} pixels is too large"));
    }
    let color = dec.colortype().map_err(|e| e.to_string())?;
    let samples: Vec<u8> = match dec.read_image().map_err(|e| e.to_string())? {
        DecodingResult::U8(v) => v,
        DecodingResult::U16(v) => v.iter().map(|s| (s >> 8) as u8).collect(),
        _ => return Err("unsupported TIFF sample type".into()),
    };
    let (ct, data) = match color {
        ColorType::Gray(_) => (png::ColorType::Grayscale, samples),
        ColorType::GrayA(_) => (png::ColorType::GrayscaleAlpha, samples),
        ColorType::RGB(_) => (png::ColorType::Rgb, samples),
        ColorType::RGBA(_) => (png::ColorType::Rgba, samples),
        ColorType::CMYK(_) => {
            let mut rgb = Vec::with_capacity(samples.len() / 4 * 3);
            for px in samples.chunks_exact(4) {
                let k = 255 - u32::from(px[3]);
                rgb.extend([0, 1, 2].map(|i| ((255 - u32::from(px[i])) * k / 255) as u8));
            }
            (png::ColorType::Rgb, rgb)
        }
        other => return Err(format!("unsupported TIFF colour type {other:?}")),
    };
    encode_png(w, h, ct, &data)
}

// ---------------------------------------------------------------------------------------
// PDF
// ---------------------------------------------------------------------------------------

fn find(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || from >= hay.len() {
        return None;
    }
    hay[from..].windows(needle.len()).position(|w| w == needle).map(|p| p + from)
}

fn rfind(hay: &[u8], needle: &[u8], before: usize) -> Option<usize> {
    let end = before.min(hay.len());
    hay[..end].windows(needle.len()).rposition(|w| w == needle)
}

struct PdfImage {
    num: u32,
    dict: String,
    data: Vec<u8>,
}

/// Every `/Subtype /Image` object with a stream.
fn pdf_images(pdf: &[u8]) -> Vec<PdfImage> {
    let mut out = vec![];
    let mut at = 0;
    while let Some(p) = find(pdf, b"/Image", at) {
        at = p + 6;
        // Look back for "<n> <g> obj" and forward for "stream".
        let Some(obj) = rfind(pdf, b" obj", p) else { continue };
        let line_start = pdf[..obj].iter().rposition(|b| *b == b'\n' || *b == b'\r').map_or(0, |i| i + 1);
        let head = String::from_utf8_lossy(&pdf[line_start..obj]).to_string();
        let Some(num) = head.split_whitespace().next().and_then(|n| n.parse::<u32>().ok()) else { continue };
        let Some(stream_kw) = find(pdf, b"stream", p) else { continue };
        if find(pdf, b"endobj", p).is_some_and(|e| e < stream_kw) {
            continue;
        }
        let dict = String::from_utf8_lossy(&pdf[obj + 4..stream_kw]).to_string();
        if !dict.contains("/Subtype") || !dict.contains("/Image") {
            continue;
        }
        let mut start = stream_kw + 6;
        if pdf.get(start) == Some(&b'\r') {
            start += 1;
        }
        if pdf.get(start) == Some(&b'\n') {
            start += 1;
        }
        let Some(end) = find(pdf, b"endstream", start) else { continue };
        let mut e = end;
        while e > start && matches!(pdf[e - 1], b'\n' | b'\r') {
            e -= 1;
        }
        out.push(PdfImage { num, dict, data: pdf[start..e].to_vec() });
    }
    out
}

fn dict_int(dict: &str, key: &str) -> Option<u32> {
    let i = dict.find(key)? + key.len();
    dict[i..].trim_start().split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
}

fn smask_ref(dict: &str) -> Option<u32> {
    let i = dict.find("/SMask")? + 6;
    dict[i..].split_whitespace().next()?.parse().ok()
}

fn inflate(data: &[u8], limit: usize) -> Result<Vec<u8>, String> {
    let mut out = vec![];
    ZlibDecoder::new(data).take(limit as u64 + 1).read_to_end(&mut out).map_err(|e| e.to_string())?;
    if out.len() > limit {
        return Err("image data larger than declared".into());
    }
    Ok(out)
}

/// Extracts the single bitmap of a one-picture PDF and returns it as PNG (or as JPEG for DCT data
/// without a mask, with the second value `true`).
pub fn pdf_to_image(pdf: &[u8]) -> Result<(Vec<u8>, bool), String> {
    if !pdf.starts_with(b"%PDF") {
        return Err("not a PDF".into());
    }
    let images = pdf_images(pdf);
    let by_num: HashMap<u32, &PdfImage> = images.iter().map(|i| (i.num, i)).collect();
    let masks: Vec<u32> = images.iter().filter_map(|i| smask_ref(&i.dict)).collect();
    let pictures: Vec<&PdfImage> = images.iter().filter(|i| !masks.contains(&i.num)).collect();
    let [pic] = pictures.as_slice() else {
        return Err(if pictures.is_empty() { "the PDF holds no bitmap (it is vector artwork)".into() } else { "the PDF holds several pictures".into() });
    };
    let (w, h) = (dict_int(&pic.dict, "/Width").ok_or("no /Width")?, dict_int(&pic.dict, "/Height").ok_or("no /Height")?);
    if u64::from(w) * u64::from(h) > MAX_PIXELS {
        return Err(format!("{w}x{h} pixels is too large"));
    }
    let n = (w * h) as usize;
    if pic.dict.contains("/DCTDecode") {
        if smask_ref(&pic.dict).is_some() {
            return Err("a JPEG picture with a soft mask".into());
        }
        return Ok((pic.data.clone(), true));
    }
    if !pic.dict.contains("/FlateDecode") || pic.dict.contains("/Predictor") {
        return Err("the picture uses a compression this importer does not read".into());
    }
    if dict_int(&pic.dict, "/BitsPerComponent") != Some(8) {
        return Err("the picture is not 8 bits per component".into());
    }
    let pix = inflate(&pic.data, n * 4)?;
    let comps = if pix.len() == n * 3 {
        3
    } else if pix.len() == n {
        1
    } else if pix.len() == n * 4 {
        4
    } else {
        return Err(format!("unexpected bitmap size {} for {w}x{h}", pix.len()));
    };
    let alpha: Option<Vec<u8>> = match smask_ref(&pic.dict).and_then(|r| by_num.get(&r)) {
        Some(m) if m.dict.contains("/FlateDecode") && dict_int(&m.dict, "/Width") == Some(w) && dict_int(&m.dict, "/Height") == Some(h) => Some(inflate(&m.data, n)?).filter(|a| a.len() == n),
        Some(_) => return Err("the picture's soft mask could not be read".into()),
        None => None,
    };
    let png = match (comps, alpha) {
        (3, None) => encode_png(w, h, png::ColorType::Rgb, &pix)?,
        (3, Some(a)) => {
            let mut rgba = Vec::with_capacity(n * 4);
            for (px, al) in pix.chunks_exact(3).zip(a) {
                rgba.extend_from_slice(px);
                rgba.push(al);
            }
            encode_png(w, h, png::ColorType::Rgba, &rgba)?
        }
        (1, None) => encode_png(w, h, png::ColorType::Grayscale, &pix)?,
        (1, Some(a)) => {
            let mut ga = Vec::with_capacity(n * 2);
            for (g, al) in pix.iter().zip(a) {
                ga.extend([*g, al]);
            }
            encode_png(w, h, png::ColorType::GrayscaleAlpha, &ga)?
        }
        _ => return Err("CMYK pictures in PDFs are not supported".into()),
    };
    Ok((png, false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::ZlibEncoder;
    use std::io::Write;

    fn deflate(data: &[u8]) -> Vec<u8> {
        let mut e = ZlibEncoder::new(Vec::new(), Compression::fast());
        e.write_all(data).unwrap();
        e.finish().unwrap()
    }

    /// A Quartz-style one-picture PDF: a 2x2 RGB image with a 2x2 grey soft mask.
    fn quartz_pdf(with_mask: bool) -> Vec<u8> {
        let rgb: Vec<u8> = vec![255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255];
        let alpha: Vec<u8> = vec![255, 128, 64, 0];
        let mut pdf = b"%PDF-1.3\n".to_vec();
        let pic = deflate(&rgb);
        let mask_ref = if with_mask { " /SMask 10 0 R" } else { "" };
        pdf.extend(format!("9 0 obj\n<< /Length {} /Type /XObject /Subtype /Image /Width 2 /Height 2 /Interpolate true /ColorSpace /DeviceRGB{mask_ref} /BitsPerComponent 8 /Filter /FlateDecode >>\nstream\n", pic.len()).into_bytes());
        pdf.extend(&pic);
        pdf.extend(b"\nendstream\nendobj\n");
        if with_mask {
            let m = deflate(&alpha);
            pdf.extend(format!("10 0 obj\n<< /Length {} /Type /XObject /Subtype /Image /Width 2 /Height 2 /ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /FlateDecode >>\nstream\n", m.len()).into_bytes());
            pdf.extend(&m);
            pdf.extend(b"\nendstream\nendobj\n");
        }
        pdf.extend(b"trailer\n<< >>\n%%EOF\n");
        pdf
    }

    fn decode_png(bytes: &[u8]) -> (png::OutputInfo, Vec<u8>) {
        let mut r = png::Decoder::new(Cursor::new(bytes)).read_info().unwrap();
        let mut buf = vec![0; r.output_buffer_size().unwrap()];
        let info = r.next_frame(&mut buf).unwrap();
        buf.truncate(info.buffer_size());
        (info, buf)
    }

    #[test]
    fn pdf_bitmap_with_soft_mask_becomes_rgba_png() {
        let (png, jpeg) = pdf_to_image(&quartz_pdf(true)).unwrap();
        assert!(!jpeg);
        let (info, px) = decode_png(&png);
        assert_eq!((info.width, info.height, info.color_type), (2, 2, png::ColorType::Rgba));
        assert_eq!(px, vec![255, 0, 0, 255, 0, 255, 0, 128, 0, 0, 255, 64, 255, 255, 255, 0]);
    }

    #[test]
    fn pdf_bitmap_without_mask_is_rgb() {
        let (png, _) = pdf_to_image(&quartz_pdf(false)).unwrap();
        let (info, px) = decode_png(&png);
        assert_eq!(info.color_type, png::ColorType::Rgb);
        assert_eq!(px.len(), 12);
    }

    #[test]
    fn other_pdfs_are_refused_with_a_reason() {
        assert!(pdf_to_image(b"hello").is_err());
        let vector = b"%PDF-1.4\n1 0 obj\n<< /Type /Page >>\nendobj\n%%EOF".to_vec();
        assert!(pdf_to_image(&vector).unwrap_err().contains("vector"));
        let mut two = quartz_pdf(true);
        two.extend(b"11 0 obj\n<< /Type /XObject /Subtype /Image /Width 2 /Height 2 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode >>\nstream\nxx\nendstream\nendobj\n");
        assert!(pdf_to_image(&two).unwrap_err().contains("several"));
    }

    #[test]
    fn tiff_round_trips_to_png() {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut enc = tiff::encoder::TiffEncoder::new(&mut buf).unwrap();
            let px: Vec<u8> = vec![1, 2, 3, 255, 4, 5, 6, 128];
            enc.write_image::<tiff::encoder::colortype::RGBA8>(2, 1, &px).unwrap();
        }
        let png = tiff_to_png(&buf.into_inner()).unwrap();
        let (info, px) = decode_png(&png);
        assert_eq!((info.width, info.height, info.color_type), (2, 1, png::ColorType::Rgba));
        assert_eq!(px, vec![1, 2, 3, 255, 4, 5, 6, 128]);
        assert!(tiff_to_png(b"not a tiff").is_err());
    }
}
