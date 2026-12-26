//! What the interface needs to know about layers: position, size, order, names and icons.

use rattlecraft_engine::doc::{AdjustmentParams, Document, Layer, LayerKind, ShapeKind};
use rattlecraft_engine::raster::Surface;
use rattlecraft_engine::studio5::vector::simple;
use rattlecraft_engine::text_engine::{TextAlign, TypeLayerSpec};
use rune::Icon;

use crate::geometry::Rect;
use crate::ui::icons;

pub fn name(l: &Layer) -> String {
    String::from_utf8_lossy(&l.name).into_owned()
}

/// The part of a surface that is not transparent. The search starts at the edges, so it is fast for a full layer.
pub fn opaque_rect(s: &Surface) -> Option<Rect> {
    let (w, h) = (s.w as usize, s.h as usize);
    let row = |y: usize| &s.data[y * w * 4..(y + 1) * w * 4];
    let used = |y: &usize| row(*y).chunks_exact(4).any(|p| p[3] > 0);
    let top = (0..h).find(used)?;
    let bottom = (top..h).rev().find(used)? + 1;
    let (mut left, mut right) = (w, 0);
    for y in top..bottom {
        let line = row(y);
        if let Some(x) = line[..left * 4].chunks_exact(4).position(|p| p[3] > 0) {
            left = x;
        }
        if let Some(x) = line[right * 4..].chunks_exact(4).rposition(|p| p[3] > 0) {
            right += x + 1;
        }
    }
    (right > left).then(|| Rect::new(left as f32, top as f32, (right - left) as f32, (bottom - top) as f32))
}

/// The layer and all layers inside it, if it is a group.
pub fn family(doc: &Document, id: u32) -> Vec<u32> {
    let mut out = vec![id];
    let mut next = 0;
    while next < out.len() {
        let parent = out[next];
        out.extend(doc.layers.iter().filter(|l| l.parent_id == parent && l.id != parent && !out.contains(&l.id)).map(|l| l.id).collect::<Vec<_>>());
        next += 1;
    }
    out
}

/// How deep a layer is inside groups. A wrong parent gives zero.
pub fn depth(doc: &Document, l: &Layer) -> usize {
    let mut n = 0;
    let mut at = l.parent_id;
    while at != 0 && n < 16 {
        match doc.layers.iter().find(|p| p.id == at && p.kind == LayerKind::Group) {
            Some(p) => {
                n += 1;
                at = p.parent_id;
            }
            None => break,
        }
    }
    n
}

#[cfg(test)]
pub fn position(l: &Layer) -> [i32; 2] {
    if l.kind == LayerKind::Shape { [l.shape.x, l.shape.y] } else { [l.offset_x, l.offset_y] }
}

/// The place of the visible content of a layer in the document. A group has the size of its content.
pub fn bounds(doc: &Document, id: u32) -> Option<Rect> {
    let l = &doc.layers[doc.find_layer_index(id)?];
    match l.kind {
        LayerKind::Shape => Some(Rect::new(l.shape.x as f32, l.shape.y as f32, l.shape.w as f32, l.shape.h as f32)),
        LayerKind::Group => {
            let parts: Vec<[f32; 2]> = family(doc, id).into_iter().skip(1).filter_map(|c| bounds(doc, c)).flat_map(|r| r.corners()).collect();
            Rect::around(&parts)
        }
        _ if l.has_pixels => opaque_rect(&l.pixels).map(|r| Rect::new(r.x + l.offset_x as f32, r.y + l.offset_y as f32, r.w, r.h)),
        _ => None,
    }
}

/// The highest visible layer with a pixel at this position.
pub fn at(doc: &Document, p: [i32; 2]) -> Option<usize> {
    (0..doc.layers.len()).rev().find(|i| {
        let l = &doc.layers[*i];
        if !l.flags.visible {
            return false;
        }
        match l.kind {
            LayerKind::Shape => {
                let d = simple::draw(&l.shape, doc.w, doc.h);
                // A thin line is easier to find with some pixels around it.
                let reach = if l.shape.kind == ShapeKind::Line { 2 } else { 0 };
                let shows = |x: i32, y: i32| {
                    x >= 0 && y >= 0 && (x as u32) < d.pixels.w && (y as u32) < d.pixels.h && d.pixels.get_pixel(x as u32, y as u32).a > 12
                };
                (-reach..=reach).any(|dy| (-reach..=reach).any(|dx| shows(p[0] - d.x + dx, p[1] - d.y + dy)))
            }
            _ if l.has_pixels => {
                let (x, y) = (p[0] - l.offset_x, p[1] - l.offset_y);
                x >= 0 && y >= 0 && (x as u32) < l.pixels.w && (y as u32) < l.pixels.h && l.pixels.get_pixel(x as u32, y as u32).a > 12
            }
            _ => false,
        }
    })
}

/// The box a type layer occupies, estimated from its spec: every line at its full width and
/// height, spaces and empty lines included. A finger must find the whole text, not only the
/// strokes of the glyphs.
pub fn text_bounds(spec: &TypeLayerSpec) -> Rect {
    let rows = spec.text.split('\n').count().max(1) as f32;
    let width = |line: &str| line.chars().map(|c| if c == ' ' { 0.32 } else { 0.58 }).sum::<f32>() * spec.size_px + line.chars().count() as f32 * spec.tracking;
    let widest = spec.text.split('\n').map(width).fold(spec.size_px * 0.5, f32::max);
    let left = match spec.align {
        TextAlign::Left => spec.x as f32,
        TextAlign::Center => spec.x as f32 - widest * 0.5,
        TextAlign::Right => spec.x as f32 - widest,
    };
    Rect::new(left, spec.y as f32, widest, rows * spec.size_px * spec.line_height.clamp(0.8, 3.0))
}

/// How far a point is from a rectangle: zero inside.
fn rect_distance(r: Rect, p: [f32; 2]) -> f32 {
    let dx = (r.x - p[0]).max(p[0] - r.right()).max(0.0);
    let dy = (r.y - p[1]).max(p[1] - r.bottom()).max(0.0);
    dx.hypot(dy)
}

/// True when the point is inside the whole box of a text or shape layer, gaps between glyphs
/// and the inside of an outline included.
fn box_at(doc: &Document, i: usize, p: [f32; 2], text_boxes: &[(u32, Rect)]) -> bool {
    let l = &doc.layers[i];
    if !l.flags.visible {
        return false;
    }
    match l.kind {
        LayerKind::Text => text_boxes
            .iter()
            .find(|(id, _)| *id == l.id)
            .map(|(_, r)| *r)
            .or_else(|| bounds(doc, l.id))
            .is_some_and(|r| r.contains(p)),
        LayerKind::Shape => bounds(doc, l.id).is_some_and(|r| r.contains(p)),
        _ => false,
    }
}

/// True when the layer has a visible pixel at this document position.
fn pixel_at(doc: &Document, i: usize, p: [f32; 2]) -> bool {
    let l = &doc.layers[i];
    if !l.flags.visible {
        return false;
    }
    match l.kind {
        LayerKind::Shape => {
            let d = simple::draw(&l.shape, doc.w, doc.h);
            let reach = if l.shape.kind == ShapeKind::Line { 2 } else { 0 };
            let (px, py) = (p[0].floor() as i32, p[1].floor() as i32);
            let shows = |x: i32, y: i32| {
                x >= 0 && y >= 0 && (x as u32) < d.pixels.w && (y as u32) < d.pixels.h && d.pixels.get_pixel(x as u32, y as u32).a > 12
            };
            (-reach..=reach).any(|dy| (-reach..=reach).any(|dx| shows(px - d.x + dx, py - d.y + dy)))
        }
        LayerKind::Group | LayerKind::Adjustment | LayerKind::Fill => false,
        _ if l.has_pixels => {
            let (x, y) = (p[0].floor() as i32 - l.offset_x, p[1].floor() as i32 - l.offset_y);
            x >= 0 && y >= 0 && (x as u32) < l.pixels.w && (y as u32) < l.pixels.h && l.pixels.get_pixel(x as u32, y as u32).a > 12
        }
        _ => false,
    }
}

/// A layer that covers the whole canvas, like a background or a sky. Its exact pixel must not
/// beat the box of a text or shape layer above it, or a finger between glyphs selects it.
fn background_like(doc: &Document, i: usize) -> bool {
    bounds(doc, doc.layers[i].id).is_some_and(|r| r.w >= doc.w as f32 * 0.95 && r.h >= doc.h as f32 * 0.95)
}

/// The distance from a point to the nearest visible pixel of a layer, up to `radius`.
/// Text and shape layers measure to their whole bounds. A large radius (a small zoom) samples
/// the pixels instead of reading every one.
fn near_distance(doc: &Document, i: usize, p: [f32; 2], radius: f32, text_boxes: &[(u32, Rect)]) -> Option<f32> {
    let l = &doc.layers[i];
    if !l.flags.visible {
        return None;
    }
    match l.kind {
        LayerKind::Text => {
            let r = text_boxes.iter().find(|(id, _)| *id == l.id).map(|(_, r)| *r).or_else(|| bounds(doc, l.id))?;
            Some(rect_distance(r, p)).filter(|d| *d <= radius)
        }
        LayerKind::Shape => bounds(doc, l.id).map(|r| rect_distance(r, p)).filter(|d| *d <= radius),
        LayerKind::Raster | LayerKind::SmartObject if l.has_pixels => {
            let (w, h) = (l.pixels.w as i32, l.pixels.h as i32);
            let step = ((radius / 64.0).ceil() as i32).max(1);
            let (x0, x1) = (((p[0] - radius).floor() as i32 - l.offset_x).max(0), ((p[0] + radius).ceil() as i32 - l.offset_x).min(w - 1));
            let (y0, y1) = (((p[1] - radius).floor() as i32 - l.offset_y).max(0), ((p[1] + radius).ceil() as i32 - l.offset_y).min(h - 1));
            if x1 < x0 || y1 < y0 {
                return None;
            }
            let mut best = f32::MAX;
            let mut y = y0;
            while y <= y1 {
                let mut x = x0;
                while x <= x1 {
                    if l.pixels.get_pixel(x as u32, y as u32).a > 12 {
                        let d = ((x + l.offset_x) as f32 + 0.5 - p[0]).hypot((y + l.offset_y) as f32 + 0.5 - p[1]);
                        best = best.min(d);
                    }
                    x += step;
                }
                y += step;
            }
            // A sampled search can overstate the distance by up to a step; forgive that much.
            (best <= radius + step as f32).then_some((best - step as f32 * 0.5).max(0.0))
        }
        _ => None,
    }
}

/// The layer a finger means at this document position. `radius` is the finger reach in document
/// pixels (the caller converts from stage points). A chosen text or shape box wins first,
/// then an exact content pixel, then a text or shape box, then the background. Without an
/// exact hit the nearest layer within the radius wins, the topmost on a
/// tie, and a chosen layer within the radius stays chosen unless another layer is much nearer.
pub fn at_touch(doc: &Document, p: [f32; 2], radius: f32, selected: &[u32], text_boxes: &[(u32, Rect)]) -> Option<usize> {
    let chosen = |i: usize| selected.contains(&doc.layers[i].id);
    let top = |f: &dyn Fn(usize) -> bool| (0..doc.layers.len()).rev().find(|i| f(*i));
    // A chosen text or shape layer keeps presses inside its box, where the glyphs and the
    // outline have gaps.
    if let Some(i) = top(&|i| chosen(i) && box_at(doc, i, p, text_boxes)) {
        return Some(i);
    }
    // Then an exact pixel of a real content layer: a press on a card under a caption's text
    // box means the card. A background-like layer waits until after the boxes, so a press
    // between glyphs over the background still means the text.
    if let Some(i) = top(&|i| pixel_at(doc, i, p) && !background_like(doc, i)) {
        return Some(i);
    }
    if let Some(i) = top(&|i| box_at(doc, i, p, text_boxes)) {
        return Some(i);
    }
    if let Some(i) = top(&|i| pixel_at(doc, i, p)) {
        return Some(i);
    }
    let mut near: Vec<(usize, f32)> = (0..doc.layers.len())
        .filter_map(|i| near_distance(doc, i, p, radius, text_boxes).map(|d| (i, d)))
        .collect();
    near.sort_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0)));
    let (best, best_d) = *near.first()?;
    if let Some((i, d)) = near.iter().find(|(i, _)| chosen(*i))
        && *d <= best_d + radius * 0.5
    {
        return Some(*i);
    }
    Some(best)
}

pub fn kind_label(l: &Layer) -> &'static str {
    match l.kind {
        LayerKind::Raster => "Pixel layer",
        LayerKind::Group => "Group",
        LayerKind::Adjustment => adjustment(&l.adjustment).1,
        LayerKind::Fill => "Fill layer",
        LayerKind::Text => "Type layer",
        LayerKind::Shape => "Shape layer",
        LayerKind::SmartObject => "Smart object",
    }
}

pub fn kind_icon(l: &Layer) -> &'static Icon {
    match l.kind {
        LayerKind::Raster => &icons::IMAGE,
        LayerKind::Group => &icons::FOLDER,
        LayerKind::Adjustment => adjustment(&l.adjustment).0,
        LayerKind::Fill => &icons::BUCKET,
        LayerKind::Text => &icons::TYPE,
        LayerKind::Shape => shape_icon(l.shape.kind),
        LayerKind::SmartObject => &icons::SMART_OBJECT,
    }
}

pub fn shape_icon(k: ShapeKind) -> &'static Icon {
    match k {
        ShapeKind::Rect => &icons::RECT,
        ShapeKind::RoundedRect => &icons::ROUND_RECT,
        ShapeKind::Ellipse => &icons::ELLIPSE,
        ShapeKind::Triangle => &icons::TRIANGLE,
        ShapeKind::Polygon => &icons::POLYGON,
        ShapeKind::Star => &icons::STAR,
        ShapeKind::Line => &icons::LINE,
    }
}

pub fn adjustment(a: &AdjustmentParams) -> (&'static Icon, &'static str) {
    use AdjustmentParams::*;
    match a {
        BrightnessContrast { .. } => (&icons::BRIGHTNESS, "Brightness/Contrast"),
        Levels { .. } => (&icons::LEVELS, "Levels"),
        Curves { .. } => (&icons::CURVES, "Curves"),
        Exposure { .. } => (&icons::EXPOSURE, "Exposure"),
        Vibrance { .. } => (&icons::VIBRANCE, "Vibrance"),
        HueSaturation { .. } => (&icons::HUE, "Hue/Saturation"),
        ColorBalance { .. } => (&icons::BALANCE, "Color Balance"),
        BlackWhite { .. } => (&icons::BLACK_WHITE, "Black & White"),
        PhotoFilter { .. } => (&icons::PHOTO_FILTER, "Photo Filter"),
        ChannelMixer { .. } => (&icons::MIXER, "Channel Mixer"),
        Invert => (&icons::INVERT, "Invert"),
        Posterize { .. } => (&icons::POSTERIZE, "Posterize"),
        Threshold { .. } => (&icons::THRESHOLD, "Threshold"),
        GradientMap { .. } => (&icons::GRADIENT_MAP, "Gradient Map"),
        SelectiveColor { .. } => (&icons::SELECTIVE_COLOR, "Selective Color"),
        ColorLookup { .. } => (&icons::LUT, "Color Lookup"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rattlecraft_engine::color::Rgba8;

    #[test]
    fn the_opaque_part_is_exact() {
        let mut s = Surface::blank(20, 12);
        assert_eq!(opaque_rect(&s), None);
        s.set_pixel(5, 3, Rgba8::white());
        assert_eq!(opaque_rect(&s), Some(Rect::new(5.0, 3.0, 1.0, 1.0)));
        s.set_pixel(17, 10, Rgba8::white());
        s.set_pixel(2, 7, Rgba8::white());
        assert_eq!(opaque_rect(&s), Some(Rect::new(2.0, 3.0, 16.0, 8.0)));
        assert_eq!(opaque_rect(&Surface::new(4, 4, Rgba8::white())), Some(Rect::new(0.0, 0.0, 4.0, 4.0)));
    }

    #[test]
    fn a_group_contains_the_layers_inside_its_groups() {
        let mut d = Document::new(40, 40, Rgba8::transparent());
        d.layers.clear();
        for (id, parent, kind) in [(1, 0, LayerKind::Raster), (2, 3, LayerKind::Raster), (3, 4, LayerKind::Group), (4, 0, LayerKind::Group)] {
            let mut l = Layer::new_raster(id, b"x", 4, 4, Rgba8::white());
            (l.id, l.parent_id, l.kind, l.offset_x) = (id, parent, kind, id as i32 * 5);
            d.layers.push(l);
        }
        let mut f = family(&d, 4);
        f.sort();
        assert_eq!(f, [2, 3, 4]);
        assert_eq!(depth(&d, &d.layers[1]), 2);
        assert_eq!(bounds(&d, 4), Some(Rect::new(10.0, 0.0, 4.0, 4.0)));
        assert_eq!(at(&d, [6, 1]), Some(0));
    }

    /// A white background, a red square at (100, 100), and a text layer whose glyphs are two
    /// thin strokes inside the box (20, 20, 120, 40).
    fn touch_doc() -> (Document, Vec<(u32, Rect)>) {
        let mut d = Document::new(300, 300, Rgba8::white());
        d.layers.clear();
        let mut bg = Layer::new_raster(1, b"bg", 300, 300, Rgba8::white());
        bg.id = 1;
        let mut red = Layer::new_raster(2, b"red", 300, 300, Rgba8::transparent());
        red.id = 2;
        for y in 100..140 {
            for x in 100..140 {
                red.pixels.set_pixel(x, y, Rgba8::new(255, 0, 0, 255));
            }
        }
        let mut text = Layer::new_raster(3, b"text", 300, 300, Rgba8::transparent());
        (text.id, text.kind) = (3, LayerKind::Text);
        for y in 25..55 {
            text.pixels.set_pixel(30, y, Rgba8::black());
            text.pixels.set_pixel(90, y, Rgba8::black());
        }
        let mut shape = Layer::new_raster(4, b"shape", 300, 300, Rgba8::transparent());
        (shape.id, shape.kind) = (4, LayerKind::Shape);
        (shape.shape.x, shape.shape.y, shape.shape.w, shape.shape.h) = (200, 200, 60, 60);
        d.layers = vec![bg, red, text, shape];
        (d, vec![(3, Rect::new(20.0, 20.0, 120.0, 40.0))])
    }

    #[test]
    fn a_finger_finds_text_and_shapes_by_their_whole_box() {
        let (d, boxes) = touch_doc();
        // Between the glyph strokes the old single-pixel test selected the background.
        assert_eq!(at(&d, [60, 40]), Some(0));
        assert_eq!(at_touch(&d, [60.0, 40.0], 26.0, &[], &boxes), Some(2), "the text box, not the layer below");
        // Inside the shape outline, and just outside it within the finger radius.
        assert_eq!(at_touch(&d, [230.0, 230.0], 26.0, &[], &boxes), Some(3));
        // The background is exact everywhere, so a press near the red square but off it is
        // still the background unless the square is the chosen layer.
        assert_eq!(at_touch(&d, [150.0, 120.0], 26.0, &[], &boxes), Some(0));
        assert_eq!(at_touch(&d, [150.0, 120.0], 26.0, &[2], &boxes), Some(0), "exact background beats a near chosen layer off its pixels");
    }

    #[test]
    fn a_finger_reaches_near_pixels_and_prefers_the_chosen_layer() {
        let (mut d, boxes) = touch_doc();
        // Without the background, a press beside the red square finds it within the radius.
        d.layers[0].flags.visible = false;
        assert_eq!(at_touch(&d, [152.0, 120.0], 26.0, &[], &boxes), Some(1), "12 px from the edge");
        assert_eq!(at_touch(&d, [180.0, 120.0], 26.0, &[], &boxes), None, "40 px away is out of reach");
        assert_eq!(at_touch(&d, [120.0, 120.0], 26.0, &[], &boxes), Some(1), "exact");
        // A chosen layer within reach stays chosen over a nearer unchosen one; far away it does not.
        let mut other = Layer::new_raster(5, b"other", 300, 300, Rgba8::transparent());
        other.id = 5;
        for y in 100..140 {
            for x in 160..180 {
                other.pixels.set_pixel(x, y, Rgba8::new(0, 0, 255, 255));
            }
        }
        d.layers.push(other);
        assert_eq!(at_touch(&d, [152.0, 120.0], 26.0, &[2], &boxes), Some(1), "chosen red, though blue is nearer");
        assert_eq!(at_touch(&d, [152.0, 120.0], 26.0, &[], &boxes), Some(4), "nearest wins without a chosen layer");
    }

    #[test]
    fn the_text_box_covers_spaces_and_lines() {
        let spec = TypeLayerSpec { text: "a b\ncd".into(), size_px: 40.0, x: 100, y: 50, ..Default::default() };
        let r = text_bounds(&spec);
        assert_eq!((r.x, r.y), (100.0, 50.0));
        assert!(r.w > 55.0 && r.h >= 96.0, "{r:?}");
        let centered = TypeLayerSpec { align: TextAlign::Center, ..spec };
        assert!(text_bounds(&centered).x < 100.0);
    }
}
