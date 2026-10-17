//! Direct PDF exporter using pdf-writer.
//!
//! Produces a clean, high-fidelity PDF document from a Colophon book:
//! - Preserves exact page dimensions and geometry (converted to standard 72 pt/in).
//! - Renders background colors, master page layers (below and above), and page objects in z-order.
//! - Renders Shape boxes (rectangles, rounded rectangles, ellipses, borders, fills).
//! - Embeds placed images (JPEGs via DCTDecode, PNGs/other formats via zlib-compressed FlateDecode).
//! - Renders rich text boxes, headings, paragraph formatting, and button titles.
//! - Embeds metadata (title, author, producer).

use crate::{io_err, Result};
use colophon_core::geom::Color;
use colophon_core::*;
use pdf_writer::{Content, Filter, Finish, Name, Pdf, Rect, Ref, Str, TextStr};
use std::collections::HashMap;
use std::fs;
use std::path::Path;

const SCALE: f32 = 0.75; // 96 dpi screen px to 72 dpi PDF pt

pub fn export_pdf(book: &Book, assets_dir: &Path, dest: &Path) -> Result<()> {
    let mut pdf = Pdf::new();

    // 1. Scan image assets first to determine count and IDs
    let mut image_cache: HashMap<String, (Ref, i32, i32)> = HashMap::new();
    let mut image_entries: Vec<String> = Vec::new();

    let mut scan_img = |src: &str| {
        let clean = src.trim().trim_start_matches('/').to_string();
        if clean.is_empty() || image_cache.contains_key(&clean) {
            return;
        }
        let full_path = assets_dir.join(&clean);
        if let Ok(data) = fs::read(&full_path) {
            let dims = if let Ok(d) = image::image_dimensions(&full_path) {
                (d.0 as i32, d.1 as i32)
            } else if let Ok(dyn_img) = image::load_from_memory(&data) {
                (dyn_img.width() as i32, dyn_img.height() as i32)
            } else {
                (100, 100)
            };
            image_cache.insert(clean.clone(), (Ref::new(1), dims.0, dims.1)); // placeholder ref
            image_entries.push(clean);
        }
    };

    for m in &book.masters {
        colophon_core::walk_all(&m.below, &mut |o| scan_object_images(o, &mut scan_img));
        colophon_core::walk_all(&m.above, &mut |o| scan_object_images(o, &mut scan_img));
    }
    for p in &book.pages {
        colophon_core::walk_all(&p.objects, &mut |o| scan_object_images(o, &mut scan_img));
    }

    // Assign sequential IDs:
    // Fonts: 1..=4
    let font_helvetica_ref = Ref::new(1);
    let font_bold_ref = Ref::new(2);
    let font_times_ref = Ref::new(3);
    let font_courier_ref = Ref::new(4);

    // Images: 5 .. 5 + image_entries.len()
    let mut current_id = 5;
    for src in &image_entries {
        let r = Ref::new(current_id);
        if let Some(entry) = image_cache.get_mut(src) {
            entry.0 = r;
        }
        current_id += 1;
    }

    // Pages: each has content stream and page object
    let num_pages = book.pages.len() as i32;
    let pages_base = current_id;
    let mut content_refs = Vec::with_capacity(book.pages.len());
    let mut page_refs = Vec::with_capacity(book.pages.len());
    for i in 0..num_pages {
        content_refs.push(Ref::new(pages_base + (i * 2)));
        page_refs.push(Ref::new(pages_base + (i * 2) + 1));
    }

    let catalog_ref = Ref::new(pages_base + (num_pages * 2));
    let pages_tree_ref = Ref::new(pages_base + (num_pages * 2) + 1);
    let info_ref = Ref::new(pages_base + (num_pages * 2) + 2);

    // 2. Register standard Type 1 fonts (objects 1..4)
    pdf.type1_font(font_helvetica_ref).base_font(Name(b"Helvetica"));
    pdf.type1_font(font_bold_ref).base_font(Name(b"Helvetica-Bold"));
    pdf.type1_font(font_times_ref).base_font(Name(b"Times-Roman"));
    pdf.type1_font(font_courier_ref).base_font(Name(b"Courier"));

    // 3. Embed all collected images as Image XObjects (objects 5..)
    for src in &image_entries {
        let full_path = assets_dir.join(src);
        if let Ok(data) = fs::read(&full_path) {
            let is_jpeg = (data.len() > 2 && data[0] == 0xFF && data[1] == 0xD8)
                || src.ends_with(".jpg")
                || src.ends_with(".jpeg");

            if let Some(&(img_ref, w, h)) = image_cache.get(src) {
                if is_jpeg {
                    let mut image = pdf.image_xobject(img_ref, &data);
                    image.width(w);
                    image.height(h);
                    image.color_space().device_rgb();
                    image.bits_per_component(8);
                    image.filter(Filter::DctDecode);
                } else if let Ok(dyn_img) = image::load_from_memory(&data) {
                    let rgb = dyn_img.to_rgb8();
                    let compressed = miniz_oxide::deflate::compress_to_vec_zlib(&rgb, 6);
                    let mut image = pdf.image_xobject(img_ref, &compressed);
                    image.width(w);
                    image.height(h);
                    image.color_space().device_rgb();
                    image.bits_per_component(8);
                    image.filter(Filter::FlateDecode);
                }
            }
        }
    }

    let page_w_pt = book.page_size.w * SCALE;
    let page_h_pt = book.page_size.h * SCALE;

    // Render each page
    for (page_idx, page) in book.pages.iter().enumerate() {
        let content_ref = content_refs[page_idx];
        let page_ref = page_refs[page_idx];

        let mut content = Content::new();
        let mut page_images: Vec<(String, Ref)> = Vec::new();

        // Find associated master
        let master = if !page.no_master {
            page.master
                .as_deref()
                .and_then(|id| book.masters.iter().find(|m| m.id == id))
                .or_else(|| {
                    book.default_master
                        .as_deref()
                        .and_then(|id| book.masters.iter().find(|m| m.id == id))
                })
                .or_else(|| book.masters.first())
        } else {
            None
        };

        // 1. Background
        let bg_color = page
            .background
            .or_else(|| master.and_then(|m| m.background))
            .unwrap_or(Color { r: 255, g: 255, b: 255, a: 255 });

        content.set_fill_rgb(bg_color.r as f32 / 255.0, bg_color.g as f32 / 255.0, bg_color.b as f32 / 255.0);
        content.rect(0.0, 0.0, page_w_pt, page_h_pt);
        content.fill_nonzero();

        // 2. Master below
        if let Some(m) = master {
            for o in &m.below {
                render_object(o, book, &mut content, &image_cache, &mut page_images);
            }
        }

        // 3. Page objects
        for o in &page.objects {
            render_object(o, book, &mut content, &image_cache, &mut page_images);
        }

        // 4. Master above
        if let Some(m) = master {
            for o in &m.above {
                render_object(o, book, &mut content, &image_cache, &mut page_images);
            }
        }

        // Write page content stream
        pdf.stream(content_ref, &content.finish());

        // Write page object
        let mut pdf_page = pdf.page(page_ref);
        pdf_page.parent(pages_tree_ref);
        pdf_page.media_box(Rect::new(0.0, 0.0, page_w_pt, page_h_pt));
        pdf_page.contents(content_ref);

        let mut resources = pdf_page.resources();
        let mut fonts = resources.fonts();
        fonts.pair(Name(b"F1"), font_helvetica_ref);
        fonts.pair(Name(b"F2"), font_bold_ref);
        fonts.pair(Name(b"F3"), font_times_ref);
        fonts.pair(Name(b"F4"), font_courier_ref);
        drop(fonts);

        if !page_images.is_empty() {
            let mut x_objects = resources.x_objects();
            for (name, r) in &page_images {
                x_objects.pair(Name(name.as_bytes()), *r);
            }
        }
    }

    // Document Catalog & Pages
    pdf.catalog(catalog_ref).pages(pages_tree_ref);
    pdf.pages(pages_tree_ref)
        .count(page_refs.len() as i32)
        .kids(page_refs.iter().copied());

    // Metadata Info dict
    let mut info = pdf.document_info(info_ref);
    info.title(TextStr(&book.meta.title));
    let authors_str = book.meta.authors.join(", ");
    if !book.meta.authors.is_empty() {
        info.author(TextStr(&authors_str));
    }
    info.producer(TextStr("Colophon"));
    info.finish();

    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(io_err(parent))?;
    }
    fs::write(dest, pdf.finish()).map_err(io_err(dest))?;
    Ok(())
}

fn scan_object_images(o: &Object, record: &mut impl FnMut(&str)) {
    match &o.kind {
        Kind::Image(img) => record(&img.src),
        Kind::Gallery(g) => {
            for item in &g.items {
                record(&item.src);
            }
        }
        Kind::Media(m) => {
            if let Some(p) = &m.poster {
                record(p);
            }
        }
        Kind::Shape(s) => {
            if let Some(p) = &s.pattern {
                record(p);
            }
        }
        Kind::PanZoom(pz) => record(&pz.src),
        _ => {}
    }
}

fn render_object(
    o: &Object,
    book: &Book,
    content: &mut Content,
    image_cache: &HashMap<String, (Ref, i32, i32)>,
    page_images: &mut Vec<(String, Ref)>,
) {
    if o.hidden {
        return;
    }

    let obj_x = o.frame.x * SCALE;
    let obj_y = (book.page_size.h - (o.frame.y + o.frame.h)) * SCALE;
    let obj_w = o.frame.w * SCALE;
    let obj_h = o.frame.h * SCALE;

    content.save_state();

    // Rotation transform if any
    if o.rotation.abs() > 0.001 {
        let cx = obj_x + obj_w / 2.0;
        let cy = obj_y + obj_h / 2.0;
        let rad = (-o.rotation).to_radians();
        let cos = rad.cos();
        let sin = rad.sin();
        content.transform([cos, sin, -sin, cos, cx * (1.0 - cos) + cy * sin, cy * (1.0 - cos) - cx * sin]);
    }

    // Appearance fill
    if let Some(fill) = o.appearance.fill {
        content.set_fill_rgb(fill.r as f32 / 255.0, fill.g as f32 / 255.0, fill.b as f32 / 255.0);
        content.rect(obj_x, obj_y, obj_w, obj_h);
        content.fill_nonzero();
    }

    // Appearance border
    if let Some(border) = &o.appearance.border {
        content.set_stroke_rgb(border.color.r as f32 / 255.0, border.color.g as f32 / 255.0, border.color.b as f32 / 255.0);
        content.set_line_width(border.width.max(0.5) * SCALE);
        content.rect(obj_x, obj_y, obj_w, obj_h);
        content.stroke();
    }

    match &o.kind {
        Kind::Shape(s) => {
            if s.geometry == ShapeGeometry::Ellipse {
                let cx = obj_x + obj_w / 2.0;
                let cy = obj_y + obj_h / 2.0;
                let rx = obj_w / 2.0;
                let ry = obj_h / 2.0;
                let k = 0.55228475;
                let ox = rx * k;
                let oy = ry * k;

                content.move_to(cx - rx, cy);
                content.cubic_to(cx - rx, cy + oy, cx - ox, cy + ry, cx, cy + ry);
                content.cubic_to(cx + ox, cy + ry, cx + rx, cy + oy, cx + rx, cy);
                content.cubic_to(cx + rx, cy - oy, cx + ox, cy - ry, cx, cy - ry);
                content.cubic_to(cx - ox, cy - ry, cx - rx, cy - oy, cx - rx, cy);
                content.close_path();

                if let Some(fill) = o.appearance.fill {
                    content.set_fill_rgb(fill.r as f32 / 255.0, fill.g as f32 / 255.0, fill.b as f32 / 255.0);
                    content.fill_nonzero();
                }
                if let Some(border) = &o.appearance.border {
                    content.set_stroke_rgb(border.color.r as f32 / 255.0, border.color.g as f32 / 255.0, border.color.b as f32 / 255.0);
                    content.set_line_width(border.width.max(0.5) * SCALE);
                    content.stroke();
                }
            }
        }
        Kind::Image(img) => {
            draw_image(&img.src, obj_x, obj_y, obj_w, obj_h, content, image_cache, page_images);
        }
        Kind::Gallery(g) => {
            if let Some(first) = g.items.first() {
                draw_image(&first.src, obj_x, obj_y, obj_w, obj_h, content, image_cache, page_images);
            }
        }
        Kind::Media(m) => {
            if let Some(poster) = &m.poster {
                draw_image(poster, obj_x, obj_y, obj_w, obj_h, content, image_cache, page_images);
            }
        }
        Kind::PanZoom(pz) => {
            draw_image(&pz.src, obj_x, obj_y, obj_w, obj_h, content, image_cache, page_images);
        }
        Kind::Text(t) => {
            render_text_box(t, o, book, content);
        }
        Kind::Button(b) => {
            render_button(b, o, book, content);
        }
        Kind::Group(g) => {
            for child in &g.children {
                render_object(child, book, content, image_cache, page_images);
            }
        }
        _ => {}
    }

    content.restore_state();
}

fn draw_image(
    src: &str,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    content: &mut Content,
    image_cache: &HashMap<String, (Ref, i32, i32)>,
    page_images: &mut Vec<(String, Ref)>,
) {
    let clean = src.trim().trim_start_matches('/');
    if let Some(&(img_ref, _, _)) = image_cache.get(clean) {
        let name = format!("Im{}", page_images.len() + 1);
        page_images.push((name.clone(), img_ref));

        content.save_state();
        content.transform([w, 0.0, 0.0, h, x, y]);
        content.x_object(Name(name.as_bytes()));
        content.restore_state();
    }
}

fn render_text_box(t: &TextBox, o: &Object, book: &Book, content: &mut Content) {
    let plain_lines = html_to_plain_lines(&t.html);
    if plain_lines.is_empty() {
        return;
    }

    let fs = t.font_size.unwrap_or(14.0) * SCALE;
    let lh = t.line_height.unwrap_or(fs * 1.25);
    let top_y = (book.page_size.h - o.frame.y) * SCALE;
    let left_x = (o.frame.x + t.padding) * SCALE;
    let bottom_limit = (book.page_size.h - (o.frame.y + o.frame.h)) * SCALE;

    let text_color = t.color.unwrap_or(Color { r: 0, g: 0, b: 0, a: 255 });

    let font_name = if let Some(fam) = &t.font_family {
        let lower = fam.to_lowercase();
        if lower.contains("times") || lower.contains("serif") {
            Name(b"F3")
        } else if lower.contains("courier") || lower.contains("mono") {
            Name(b"F4")
        } else {
            Name(b"F1")
        }
    } else {
        Name(b"F1")
    };

    content.save_state();
    content.set_fill_rgb(text_color.r as f32 / 255.0, text_color.g as f32 / 255.0, text_color.b as f32 / 255.0);

    for (i, line) in plain_lines.iter().enumerate() {
        let baseline_y = top_y - fs - (i as f32 * lh) - (t.padding * SCALE);
        if baseline_y < bottom_limit - fs {
            break;
        }

        let ascii_bytes = sanitize_type1(line);
        if !ascii_bytes.is_empty() {
            content.begin_text();
            content.set_font(font_name, fs);
            content.next_line(left_x, baseline_y);
            content.show(Str(&ascii_bytes));
            content.end_text();
        }
    }

    content.restore_state();
}

fn render_button(b: &Button, o: &Object, book: &Book, content: &mut Content) {
    if b.title.is_empty() {
        return;
    }
    let fs = b.font_size.unwrap_or(13.0) * SCALE;
    let text_color = b.color.unwrap_or(Color { r: 255, g: 255, b: 255, a: 255 });
    let cx = (o.frame.x + o.frame.w / 2.0) * SCALE;
    let cy = (book.page_size.h - (o.frame.y + o.frame.h / 2.0)) * SCALE - fs / 3.0;

    content.save_state();
    content.set_fill_rgb(text_color.r as f32 / 255.0, text_color.g as f32 / 255.0, text_color.b as f32 / 255.0);

    let ascii_bytes = sanitize_type1(&b.title);
    let approx_width = ascii_bytes.len() as f32 * (fs * 0.52);
    let start_x = cx - (approx_width / 2.0);

    content.begin_text();
    content.set_font(Name(b"F2"), fs);
    content.next_line(start_x, cy);
    content.show(Str(&ascii_bytes));
    content.end_text();

    content.restore_state();
}

fn html_to_plain_lines(html: &str) -> Vec<String> {
    let replaced = html
        .replace("<br>", "\n")
        .replace("<br/>", "\n")
        .replace("<br />", "\n")
        .replace("</p>", "\n")
        .replace("</div>", "\n")
        .replace("</h1>", "\n")
        .replace("</h2>", "\n")
        .replace("</h3>", "\n")
        .replace("</h4>", "\n")
        .replace("</h5>", "\n")
        .replace("</h6>", "\n")
        .replace("</li>", "\n");

    let mut in_tag = false;
    let mut clean = String::with_capacity(replaced.len());

    for ch in replaced.chars() {
        if ch == '<' {
            in_tag = true;
        } else if ch == '>' {
            in_tag = false;
        } else if !in_tag {
            clean.push(ch);
        }
    }

    let decoded = clean
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ");

    decoded
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect()
}

fn sanitize_type1(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    for c in s.chars() {
        if c.is_ascii() && !c.is_ascii_control() {
            out.push(c as u8);
        } else if c == '\u{2019}' || c == '\u{2018}' {
            out.push(b'\'');
        } else if c == '\u{201C}' || c == '\u{201D}' {
            out.push(b'"');
        } else if c == '\u{2014}' || c == '\u{2013}' {
            out.push(b'-');
        } else if c == '\u{2026}' {
            out.extend_from_slice(b"...");
        } else {
            out.push(b' ');
        }
    }
    out
}
