//! Type layers. A person types on the picture: the keys go to the text at the caret, and the layer changes at once.

use std::cell::RefCell;

use rattlecraft_engine::studio5::typography::{self, layout::Layout, model::TextModel};
use rattlecraft_engine::text_engine::{TextAlign, TypeFont, TypeLayerSpec, caret_offset, line_width};
use rune::{El, Ime, Key, KeyEvent, LineCap, Mods, Shape, el};

use super::{StageInput, Tool, handles, input::key_name};
use crate::app::AppState;
use crate::dialogs::color_picker::{self, Target};
use crate::geometry::{Rect, ViewXform};
use crate::layers;
use crate::ui::kit::{Edit, alpha};
use crate::ui::tokens::rgb;
use crate::ui::{Bar, Button, Look, Num, Ui, icons};

pub const FONTS: [TypeFont; 7] = TypeFont::ALL;
pub const ALIGN: [TextAlign; 3] = [TextAlign::Left, TextAlign::Center, TextAlign::Right];

/// The text that a person types now.
struct Typing {
    layer: u32,
    /// Position in characters.
    caret: usize,
    /// The other end of the selected text. It is the same as the caret if nothing is selected.
    anchor: usize,
    /// The input method's composition (preedit) inside the layer text, if
    /// one is open. The composition is spliced into the text itself so it
    /// shows on the canvas while typing; this range says which part of the
    /// text the next preedit update or commit replaces.
    preedit: Option<Preedit>,
    /// The typography engine's layout of the layer, cached for the caret,
    /// selection and hit testing. The overlay asks every frame, and a full
    /// shaping pass per frame would lag on a phone; the cache is keyed by
    /// everything in the spec that can change the layout.
    layout: RefCell<Option<CachedLayout>>,
}

struct CachedLayout {
    key: (String, TypeFont, u32, u32, TextAlign, i32, i32, u32),
    model: TextModel,
    layout: Layout,
}

/// A composition range in the layer text, in characters.
#[derive(Clone, Copy)]
struct Preedit {
    start: usize,
    len: usize,
}

pub struct State {
    pub font: TypeFont,
    pub size: f32,
    pub align: TextAlign,
    typing: Option<Typing>,
}

impl Default for State {
    fn default() -> Self {
        Self { font: TypeFont::InterSemiBold, size: 64.0, align: TextAlign::Left, typing: None }
    }
}

impl AppState {
    /// The text of the active layer, if it is a type layer.
    pub fn active_type(&self) -> Option<(u32, &TypeLayerSpec)> {
        let id = self.active_layer_id()?;
        self.session().type_specs.get(&id).map(|s| (id, s))
    }

    /// Changes the text style of the active type layer, or the style for new layers.
    pub fn edit_type(&mut self, label: &str, phase: Edit, change: impl Fn(&mut TypeLayerSpec)) {
        let Some((id, spec)) = self.active_type().map(|(id, s)| (id, s.clone())) else {
            let mut spec = TypeLayerSpec { font: self.tools.type_.font, size_px: self.tools.type_.size, align: self.tools.type_.align, ..Default::default() };
            change(&mut spec);
            let o = &mut self.tools.type_;
            (o.font, o.size, o.align) = (spec.font, spec.size_px, spec.align);
            return;
        };
        let mut new = spec.clone();
        change(&mut new);
        let changed = !same(&spec, &new);
        self.edit(label, phase, changed, |s| {
            s.type_specs.insert(id, new);
            s.rerasterize_type_layer(id);
        });
    }

    pub fn is_typing_text(&self) -> bool {
        self.tools.type_.typing.is_some()
    }
}

fn same(a: &TypeLayerSpec, b: &TypeLayerSpec) -> bool {
    a.text == b.text && a.font == b.font && a.size_px == b.size_px && a.color == b.color && (a.x, a.y) == (b.x, b.y) && a.line_height == b.line_height && a.tracking == b.tracking && a.align == b.align
}

/// Replaces the characters `a..b` of a type layer with `insert` and draws
/// the layer again. Positions are in characters and are clamped.
fn splice(st: &mut AppState, id: u32, a: usize, b: usize, insert: &str) {
    let s = st.session_mut();
    if let Some(spec) = s.type_specs.get_mut(&id) {
        let mut text: Vec<char> = spec.text.chars().collect();
        let (a, b) = (a.min(text.len()), b.min(text.len()).max(a.min(text.len())));
        text.splice(a..b, insert.chars());
        spec.text = text.into_iter().collect();
    }
    s.rerasterize_type_layer(id);
    st.touch();
}

/// Ends an open composition by keeping its text, which is already in the
/// layer. Used when something other than the input method takes over: a
/// press, a hardware key, the keyboard closing, typing ending.
fn finalize_preedit(st: &mut AppState) {
    if let Some(t) = &mut st.tools.type_.typing {
        t.preedit = None;
    }
}

/// Ends an open composition by removing its text (the input method
/// cancelled it). The caret goes to where the composition started.
fn cancel_preedit(st: &mut AppState) {
    let Some(t) = &st.tools.type_.typing else { return };
    let (id, preedit) = (t.layer, t.preedit);
    let Some(p) = preedit else { return };
    splice(st, id, p.start, p.start + p.len, "");
    if let Some(t) = &mut st.tools.type_.typing {
        t.preedit = None;
        t.caret = p.start;
        t.anchor = p.start;
    }
}

pub fn input(st: &mut AppState, tool: Tool, e: &StageInput) {
    // A press ends any composition first (the framework usually commits it
    // before the press; this keeps the visible text either way). A mere
    // move must not: the next preedit update would start a second
    // composition after the first and duplicate the text.
    if e.down() {
        finalize_preedit(st);
    }
    // While a person types, a drag on the text selects a part of it.
    let drag_caret = match (&st.tools.type_.typing, st.session().type_specs.get(&st.tools.type_.typing.as_ref().map_or(0, |t| t.layer))) {
        (Some(t), Some(spec)) if !spec.text.is_empty() && text_box_doc(st, t, spec, 0.0).inset(-6.0 / e.xf.zoom).contains(e.start) => {
            Some(caret_at_doc(st, t, spec, e.doc))
        }
        _ => None,
    };
    if let Some(caret) = drag_caret {
        // Shift and a press select the text from the caret to the pointer.
        let extend = st.tools.keys.press.shift;
        if let Some(t) = &mut st.tools.type_.typing {
            t.caret = caret;
            if e.down() && !extend {
                t.anchor = caret;
            }
        }
        return;
    }
    if !e.up() || e.cancelled {
        return;
    }
    // A press on a type layer continues its text.
    let doc = &st.session().doc;
    let hit = doc.layers.iter().enumerate().rev().find(|(_, l)| {
        l.flags.visible && st.session().type_specs.contains_key(&l.id) && layers::bounds(doc, l.id).is_some_and(|r| r.inset(-6.0).contains(e.doc))
    });
    if let Some((i, id)) = hit.map(|(i, l)| (i, l.id)) {
        finish(st);
        st.select_layer(i);
        // The engine's hit test, so a press in Persian text lands between
        // the letters it visually touches.
        let caret = typography::layout_of(st.session(), id)
            .ok()
            .and_then(|(model, layout)| typography::to_text(&model, e.doc[0], e.doc[1]).map(|q| layout.hit(q[0], q[1])))
            .unwrap_or_else(|| caret_at(&st.session().type_specs[&id], e.doc));
        st.session_mut().push_history("Edit Type");
        st.tools.type_.typing = Some(Typing { layer: id, caret, anchor: caret, preedit: None, layout: RefCell::new(None) });
        return;
    }
    if finish(st) {
        return;
    }
    let o = &st.tools.type_;
    let (font, size, align) = (o.font, o.size, o.align);
    let p = e.pixel();
    let id = st.session_mut().add_type_layer(String::new(), p[0], p[1] - (size * 0.8) as i32, size);
    let s = st.session_mut();
    if let Some(spec) = s.type_specs.get_mut(&id) {
        (spec.font, spec.align) = (font, align);
    }
    if let Some(i) = s.doc.find_layer_index(id) {
        s.doc.layers[i].name = b"Type".to_vec();
    }
    if tool == Tool::VerticalType {
        st.info("The text runs from left to right until the typography area is active.");
    }
    st.tools.type_.typing = Some(Typing { layer: id, caret: 0, anchor: 0, preedit: None, layout: RefCell::new(None) });
    st.touch();
}

/// Ends the typing. A new layer without text goes away. An open
/// composition stays: its text is in the layer and on the canvas already,
/// and cancelling a composition is the input method's empty preedit, not
/// the end of typing.
pub fn finish(st: &mut AppState) -> bool {
    let Some(t) = st.tools.type_.typing.take() else { return false };
    let empty = st.session().type_specs.get(&t.layer).is_some_and(|s| s.text.is_empty());
    if empty {
        st.session_mut().cancel_step();
    }
    st.touch();
    true
}

/// Backspace/Delete during a composition: removes the selection inside it,
/// else the character before (or after) the caret, shrinking the
/// composition range to match. At the very start of the composition,
/// Backspace removes the character before it, as deleteSurroundingText
/// means; the composition shifts left with the text.
fn preedit_delete(st: &mut AppState, forward: bool) -> bool {
    let Some(t) = &st.tools.type_.typing else { return false };
    let (id, caret, anchor, Some(p)) = (t.layer, t.caret, t.anchor, t.preedit) else { return false };
    let text_len = st.session().type_specs.get(&id).map_or(0, |s| s.text.chars().count());
    let (a, b) = (caret.min(anchor).min(text_len), caret.max(anchor).min(text_len));
    let (from, to) = if a < b {
        (a, b)
    } else if forward {
        (a, (a + 1).min(text_len))
    } else {
        (a.saturating_sub(1), a)
    };
    if from >= to {
        return true;
    }
    splice(st, id, from, to, "");
    let removed = to - from;
    if let Some(t) = &mut st.tools.type_.typing {
        // The part of the removal inside the composition shrinks it; a
        // removal before it shifts it.
        let inside = to.min(p.start + p.len).saturating_sub(from.max(p.start));
        let before = p.start.saturating_sub(from).min(removed - inside);
        let start = p.start - before;
        let len = p.len - inside;
        t.preedit = (len > 0).then_some(Preedit { start, len });
        t.caret = from;
        t.anchor = from;
    }
    true
}

/// A key while a person types on the picture. The result is false if the key has no meaning for the text.
pub fn key(st: &mut AppState, ev: &KeyEvent) -> bool {
    // Keys during an input-method composition. Backspace/Delete edit the
    // composition itself (Android keyboards also send them as
    // deleteSurroundingText, which the framework turns into these keys);
    // Escape cancels the composition only; any other key first keeps the
    // composition text and then acts on it like ordinary text.
    if st.tools.type_.typing.as_ref().is_some_and(|t| t.preedit.is_some()) {
        match &ev.key {
            Key::Escape => {
                cancel_preedit(st);
                return true;
            }
            Key::Backspace | Key::Delete => return preedit_delete(st, matches!(ev.key, Key::Delete)),
            _ => finalize_preedit(st),
        }
    }
    let Some(t) = &st.tools.type_.typing else { return false };
    let (id, mut caret, mut anchor) = (t.layer, t.caret, t.anchor);
    let Some(spec) = st.session().type_specs.get(&id) else {
        st.tools.type_.typing = None;
        return false;
    };
    let mut text: Vec<char> = spec.text.chars().collect();
    (caret, anchor) = (caret.min(text.len()), anchor.min(text.len()));
    // The selected text is from `a` to `b`. A new letter replaces it.
    let (a, b) = (caret.min(anchor), caret.max(anchor));
    let command = ev.mods.cmd || ev.mods.ctrl;
    let mut extend = false;
    let mut changed = false;
    match &ev.key {
        Key::Escape => return finish(st),
        Key::Enter if command => return finish(st),
        Key::Enter => {
            text.splice(a..b, ['\n']);
            (caret, changed) = (a + 1, true);
        }
        Key::Backspace => {
            let from = if a == b { a.saturating_sub(1) } else { a };
            text.drain(from..b);
            (caret, changed) = (from, from < b);
        }
        Key::Text(s) if command => {
            if !s.eq_ignore_ascii_case("a") {
                return false;
            }
            (anchor, caret, extend) = (0, text.len(), true);
        }
        Key::Text(s) => {
            let new: Vec<char> = s.chars().filter(|c| !c.is_control()).collect();
            if !new.is_empty() {
                (caret, changed) = (a + new.len(), true);
                text.splice(a..b, new);
            }
        }
        other => {
            let name = key_name(other).unwrap_or_default();
            let line_start = text[..caret].iter().rposition(|c| *c == '\n').map_or(0, |i| i + 1);
            let line_end = text[caret..].iter().position(|c| *c == '\n').map_or(text.len(), |i| caret + i);
            extend = ev.mods.shift;
            match name.as_str() {
                "left" if a < b && !extend => caret = a,
                "right" if a < b && !extend => caret = b,
                "left" => caret = caret.saturating_sub(1),
                "right" => caret = (caret + 1).min(text.len()),
                "up" | "down" => {
                    let column = caret - line_start;
                    if name == "up" {
                        if line_start == 0 {
                            caret = 0;
                        } else {
                            let start = text[..line_start - 1].iter().rposition(|c| *c == '\n').map_or(0, |i| i + 1);
                            caret = (start + column).min(line_start - 1);
                        }
                    } else if line_end == text.len() {
                        caret = text.len();
                    } else {
                        let end = text[line_end + 1..].iter().position(|c| *c == '\n').map_or(text.len(), |i| line_end + 1 + i);
                        caret = (line_end + 1 + column).min(end);
                    }
                }
                "home" => caret = line_start,
                "end" => caret = line_end,
                "delete" => {
                    let to = if a == b { (b + 1).min(text.len()) } else { b };
                    text.drain(a..to);
                    (caret, changed, extend) = (a, a < to, false);
                }
                _ => return false,
            }
        }
    }
    if let Some(t) = &mut st.tools.type_.typing {
        t.caret = caret;
        t.anchor = if extend { anchor } else { caret };
    }
    if changed {
        let s = st.session_mut();
        if let Some(spec) = s.type_specs.get_mut(&id) {
            spec.text = text.into_iter().collect();
        }
        s.rerasterize_type_layer(id);
        st.touch();
    }
    true
}

/// The width of a line in the layer's own font (with the Arabic fallback),
/// as the engine draws it. This used to measure with the interface font's
/// table, which has no Persian widths at all.
fn advance(spec: &TypeLayerSpec, line: &str) -> f32 {
    line_width(spec.font, spec.size_px, spec.tracking, line)
}

/// The x of a character position in a line, from the line's left edge.
/// Right-to-left text starts at the right edge.
fn caret_x(spec: &TypeLayerSpec, line: &str, at: usize) -> f32 {
    line_left(spec, line) + caret_offset(spec.font, spec.size_px, spec.tracking, line, at)
}

fn line_step(spec: &TypeLayerSpec) -> f32 {
    (spec.size_px * spec.line_height.clamp(0.8, 3.0)).round()
}

fn line_left(spec: &TypeLayerSpec, line: &str) -> f32 {
    let w = advance(spec, line);
    spec.x as f32
        - match spec.align {
            TextAlign::Left => 0.0,
            TextAlign::Center => w * 0.5,
            TextAlign::Right => w,
        }
}

/// The box around all lines of a text, with a smallest width.
fn text_box(spec: &TypeLayerSpec, smallest: f32) -> Rect {
    let rows = spec.text.split('\n').count() as f32;
    let widest = spec.text.split('\n').map(|l| advance(spec, l)).fold(smallest, f32::max);
    let left = spec.text.split('\n').map(|l| line_left(spec, l)).fold(f32::MAX, f32::min);
    Rect::new(left, spec.y as f32, widest, rows * line_step(spec))
}

/// The parts of the lines between two positions in the text: the center of the left edge, and the width.
fn selected_parts(spec: &TypeLayerSpec, a: usize, b: usize) -> Vec<([f32; 2], f32)> {
    let mut start = 0;
    let mut out = Vec::new();
    for (row, line) in spec.text.split('\n').enumerate() {
        let n = line.chars().count();
        let (from, to) = (a.max(start), b.min(start + n));
        // A selected line end is a narrow bar, so that empty lines are visible too.
        let end = if b > start + n && a <= start + n { spec.size_px * 0.25 } else { 0.0 };
        if from <= to && (from < to || end > 0.0) {
            // In right-to-left text `from` is the right edge, so the bar
            // spans the two caret places whichever way round they are.
            let (x1, x2) = (caret_x(spec, line, from - start), caret_x(spec, line, to - start));
            out.push(([x1.min(x2), spec.y as f32 + row as f32 * line_step(spec) + spec.size_px * 0.59], (x2 - x1).abs() + end));
        }
        start += n + 1;
    }
    out
}

/// The document position of the top of the caret, and its height.
fn caret_place(spec: &TypeLayerSpec, caret: usize) -> ([f32; 2], f32) {
    let head: String = spec.text.chars().take(caret).collect();
    let row = head.matches('\n').count();
    let line = spec.text.split('\n').nth(row).unwrap_or("");
    let at = head.rsplit('\n').next().unwrap_or("").chars().count();
    ([caret_x(spec, line, at), spec.y as f32 + row as f32 * line_step(spec)], spec.size_px * 1.18)
}

/// The caret position that is nearest to a document position.
fn caret_at(spec: &TypeLayerSpec, p: [f32; 2]) -> usize {
    let lines: Vec<&str> = spec.text.split('\n').collect();
    let row = (((p[1] - spec.y as f32) / line_step(spec)).floor().max(0.0) as usize).min(lines.len() - 1);
    let before: usize = lines[..row].iter().map(|l| l.chars().count() + 1).sum();
    let line = lines[row];
    let n = line.chars().count();
    let at = |k: usize| caret_x(spec, line, k);
    let best = (0..=n).min_by(|a, b| (at(*a) - p[0]).abs().total_cmp(&(at(*b) - p[0]).abs())).unwrap_or(n);
    before + best
}

// ---------------------------------------------------------------------------------------------
// Caret, selection and hit testing from the typography engine's own layout,
// which is what draws the layer: full bidi, joining, fallback fonts, box
// wrapping and transforms. The spec-only math above is the fallback for a
// layer the engine cannot lay out (and for an empty text, which has no
// glyphs to bound).

fn with_layout<R>(st: &AppState, t: &Typing, spec: &TypeLayerSpec, f: impl FnOnce(&TextModel, &Layout) -> R) -> Option<R> {
    let key = (spec.text.clone(), spec.font, spec.size_px.to_bits(), spec.tracking.to_bits(), spec.align, spec.x, spec.y, spec.line_height.to_bits());
    let mut cache = t.layout.borrow_mut();
    if cache.as_ref().is_none_or(|c| c.key != key) {
        let (model, layout) = typography::layout_of(st.session(), t.layer).ok()?;
        *cache = Some(CachedLayout { key, model, layout });
    }
    cache.as_ref().map(|c| f(&c.model, &c.layout))
}

fn doc_rect(model: &TextModel, r: [f32; 4]) -> [f32; 4] {
    let corners = [(r[0], r[1]), (r[2], r[1]), (r[2], r[3]), (r[0], r[3])].map(|(x, y)| typography::to_document(model, x, y));
    [
        corners.iter().map(|c| c[0]).fold(f32::MAX, f32::min),
        corners.iter().map(|c| c[1]).fold(f32::MAX, f32::min),
        corners.iter().map(|c| c[0]).fold(f32::MIN, f32::max),
        corners.iter().map(|c| c[1]).fold(f32::MIN, f32::max),
    ]
}

/// The two ends of the caret line in document coordinates.
fn caret_doc(st: &AppState, t: &Typing, spec: &TypeLayerSpec, caret: usize) -> ([f32; 2], [f32; 2]) {
    if let Some(ends) = with_layout(st, t, spec, |model, layout| {
        layout.caret_line(caret).map(|l| (typography::to_document(model, l[0], l[1]), typography::to_document(model, l[2], l[3])))
    })
    .flatten()
    {
        return ends;
    }
    let (top, h) = caret_place(spec, caret);
    (top, [top[0], top[1] + h])
}

/// The selection rectangles in document coordinates, one per visual part
/// (a mixed-direction selection can be several).
fn selection_rects(st: &AppState, t: &Typing, spec: &TypeLayerSpec, a: usize, b: usize) -> Vec<[f32; 4]> {
    if a < b
        && let Some(rects) = with_layout(st, t, spec, |model, layout| {
            layout.selection(a, b).into_iter().map(|r| doc_rect(model, r)).collect::<Vec<_>>()
        })
        && !rects.is_empty()
    {
        return rects;
    }
    let h = spec.size_px * 1.18;
    selected_parts(spec, a, b).into_iter().map(|(p, w)| [p[0], p[1] - h / 2.0, p[0] + w, p[1] + h / 2.0]).collect()
}

/// The box around the text as laid out, at least `smallest` wide.
fn text_box_doc(st: &AppState, t: &Typing, spec: &TypeLayerSpec, smallest: f32) -> Rect {
    if let Some(r) = with_layout(st, t, spec, |model, layout| layout.bounds().map(|b| doc_rect(model, b))).flatten() {
        return Rect::new(r[0], r[1], (r[2] - r[0]).max(smallest), (r[3] - r[1]).max(spec.size_px));
    }
    text_box(spec, smallest)
}

/// The caret position nearest a document point, by the engine's hit test.
fn caret_at_doc(st: &AppState, t: &Typing, spec: &TypeLayerSpec, p: [f32; 2]) -> usize {
    with_layout(st, t, spec, |model, layout| typography::to_text(model, p[0], p[1]).map(|q| layout.hit(q[0], q[1])))
        .flatten()
        .unwrap_or_else(|| caret_at(spec, p))
}

pub fn options(ui: &Ui, _tool: Tool, bar: Bar) -> El {
    let o = &ui.s.tools.type_;
    let session = ui.s.session();
    let (font, size, align, color) = match ui.s.active_type() {
        Some((_, s)) => (s.font, s.size_px, s.align, s.color),
        None => (o.font, o.size, o.align, session.foreground),
    };
    let at = FONTS.iter().position(|f| *f == font).unwrap_or(0);
    let mut bar = bar
        .choice("type-font", "", &FONTS.map(|f| f.label()), at, |st, i| set_once(st, "Font", move |s| s.font = FONTS[i]))
        .num("type-size", "Size", Num::new(size, 6.0, 1296.0, "px").step(1.0, 1).curve(2.0), "1296 px", |st, v, phase| st.edit_type("Font Size", phase, move |s| s.size_px = v))
        .icons(
            "type-align",
            &[(&icons::TEXT_LEFT, "Align left"), (&icons::TEXT_CENTER, "Center"), (&icons::TEXT_RIGHT, "Align right")],
            ALIGN.iter().position(|a| *a == align).unwrap_or(0),
            |st, i| set_once(st, "Align Type", move |s| s.align = ALIGN[i]),
        )
        .color("type-color", "Text color", rgb(color.r, color.g, color.b), |st| color_picker::open(st, Target::Type))
        .icon_button("type-panel", &icons::CHARACTER, "Character panel", Look::Idle, |st| st.show_panel(crate::panels::Panel::Character));
    if o.typing.is_some() {
        bar = bar.sep().button("type-done", "Done", Button::Primary, Look::Idle, |st| {
            finish(st);
        });
    }
    bar.finish()
}

/// One change of the text style with its own undo step.
pub fn set_once(st: &mut AppState, label: &str, change: impl Fn(&mut TypeLayerSpec)) {
    st.edit_type(label, Edit::Begin, &change);
    st.edit_type(label, Edit::Change, &change);
    st.edit_type(label, Edit::End, &change);
}

pub fn overlay(ui: &Ui, _tool: Tool, xf: &ViewXform, mut shape: Shape) -> Shape {
    let Some(t) = &ui.s.tools.type_.typing else { return shape };
    let Some(spec) = ui.s.session().type_specs.get(&t.layer) else { return shape };
    let (top, bottom) = caret_doc(ui.s, t, spec, t.caret);
    // The line below the text shows where the layer is while it is empty.
    let q = xf.quad(text_box_doc(ui.s, t, spec, 24.0 / xf.zoom).inset(-4.0 / xf.zoom));
    for r in selection_rects(ui.s, t, spec, t.caret.min(t.anchor), t.caret.max(t.anchor)) {
        let y = (r[1] + r[3]) / 2.0;
        shape = shape.line(xf.to_stage([r[0], y]), xf.to_stage([r[2], y]), (r[3] - r[1]) * xf.zoom, LineCap::Butt, alpha(ui.t.accent, 0.4));
    }
    // The composition is underlined, as in a text field, so it reads as
    // not-yet-committed while it is already on the canvas.
    if let Some(p) = t.preedit {
        for r in selection_rects(ui.s, t, spec, p.start, p.start + p.len) {
            shape = shape.line(xf.to_stage([r[0], r[3]]), xf.to_stage([r[2], r[3]]), 2.0, LineCap::Butt, ui.t.accent);
        }
    }
    let shape = handles::frame(shape, &q, true);
    let (a, b) = (xf.to_stage(top), xf.to_stage(bottom));
    shape.line(a, b, 3.0, LineCap::Butt, handles::DARK).line(a, b, 1.5, LineCap::Butt, handles::LIGHT)
}

/// Soft-keyboard (IME) input while typing on the picture. Without an
/// `ime_cursor` element Android never opens the keyboard for the text
/// tool, so the stage shows one at the caret (see `ime_caret`).
///
/// Phone keyboards compose the current word: each letter arrives as a
/// preedit update, and only tapping a suggestion, a space or punctuation
/// commits it. The composition is therefore spliced into the layer text
/// itself, so letters appear on the canvas as they are typed; a commit
/// replaces the composition range instead of appending to it. (Throwing
/// preedit away was the bug: nothing showed until a suggestion was
/// tapped.) The framework may also send an empty preedit just before a
/// commit, which removes the composition first; both orders land the
/// committed text exactly once.
pub fn ime(st: &mut AppState, ime: &Ime) -> bool {
    let Some(t) = &st.tools.type_.typing else { return false };
    let id = t.layer;
    match ime {
        Ime::Preedit(text, cursor, _clauses) => {
            // Control characters never belong in the layer; a newline in a
            // composition is kept, like a committed one.
            let clean: String = text.chars().filter(|c| !c.is_control() || *c == '\n').collect();
            if clean.is_empty() {
                // An empty preedit ends the composition without committing
                // it. With no composition open it is a no-op (it can follow
                // a commit), and must not delete the selection.
                cancel_preedit(st);
                return true;
            }
            let Some(t) = &st.tools.type_.typing else { return false };
            let (start, end) = match t.preedit {
                Some(p) => (p.start, p.start + p.len),
                None => (t.caret.min(t.anchor), t.caret.max(t.anchor)),
            };
            let len = clean.chars().count();
            // The cursor range is in bytes of the preedit text; count the
            // characters that survive cleaning before it.
            let at = |byte: usize| text.get(..byte.min(text.len())).map_or(len, |head| head.chars().filter(|c| !c.is_control() || *c == '\n').count()).min(len);
            let (anchor, caret) = match cursor {
                Some((a, b)) => (start + at(*a).min(at(*b)), start + at(*a).max(at(*b))),
                None => (start + len, start + len),
            };
            splice(st, id, start, end, &clean);
            if let Some(t) = &mut st.tools.type_.typing {
                t.preedit = Some(Preedit { start, len });
                t.anchor = anchor;
                t.caret = caret;
            }
            true
        }
        Ime::Commit(text) => {
            // The commit replaces the composition, it does not follow it.
            cancel_preedit(st);
            // Newlines arrive as commits on some keyboards.
            for part in text.split_inclusive('\n') {
                if let Some(word) = part.strip_suffix('\n') {
                    if !word.is_empty() {
                        key(st, &KeyEvent { key: Key::Text(word.to_string()), mods: Mods::default() });
                    }
                    key(st, &KeyEvent { key: Key::Enter, mods: Mods::default() });
                } else if !part.is_empty() {
                    key(st, &KeyEvent { key: Key::Text(part.to_string()), mods: Mods::default() });
                }
            }
            true
        }
        Ime::Select(range) => {
            // Reconversion: the input method takes this byte range of the
            // text back; select it so the composition that follows
            // replaces it.
            finalize_preedit(st);
            let text = st.session().type_specs.get(&id).map_or(String::new(), |s| s.text.clone());
            let at = |byte: usize| text.get(..byte.min(text.len())).map_or_else(|| text.chars().count(), |head| head.chars().count());
            if let Some(t) = &mut st.tools.type_.typing {
                t.anchor = at(range.start);
                t.caret = at(range.end).max(t.anchor);
            }
            st.touch();
            true
        }
        Ime::Enabled => true,
        // The keyboard closed. A cancelled composition arrives as an empty
        // preedit before this, so what is still open is kept.
        Ime::Disabled => {
            finalize_preedit(st);
            true
        }
    }
}

/// The invisible caret element that holds the phone keyboard open
/// while typing, at the caret position in stage coordinates.
pub fn ime_caret(ui: &Ui, xf: &ViewXform) -> Option<El> {
    let t = ui.s.tools.type_.typing.as_ref()?;
    let spec = ui.s.session().type_specs.get(&t.layer)?;
    let (top, bottom) = caret_doc(ui.s, t, spec, t.caret);
    let a = xf.to_stage(top);
    let h = (bottom[1] - top[1]).abs().max(spec.size_px);
    Some(el().key("type-ime-caret").absolute(a[0], a[1]).size(2.0, (h * xf.zoom).max(12.0)).ime_cursor())
}

pub fn cancel(st: &mut AppState, _tool: Tool) -> bool {
    // Escape during a composition cancels the composition first; a second
    // Escape ends typing.
    if st.tools.type_.typing.as_ref().is_some_and(|t| t.preedit.is_some()) {
        cancel_preedit(st);
        return true;
    }
    finish(st)
}

pub fn confirm(st: &mut AppState, _tool: Tool) -> bool {
    finish(st)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::Mods;

    fn press(s: &mut AppState, k: Key) -> bool {
        key(s, &KeyEvent { key: k, mods: Mods::default() })
    }

    fn typing(s: &mut AppState) -> u32 {
        let id = s.session_mut().add_type_layer(String::new(), 40, 40, 32.0);
        s.tools.type_.typing = Some(Typing { layer: id, caret: 0, anchor: 0, preedit: None, layout: RefCell::new(None) });
        id
    }

    #[test]
    fn keys_change_the_text_at_the_caret() {
        let mut s = AppState::new(true);
        let id = typing(&mut s);
        for c in ["R", "a", "x"] {
            assert!(press(&mut s, Key::Text(c.into())));
        }
        press(&mut s, Key::Backspace);
        press(&mut s, Key::Enter);
        press(&mut s, Key::Text("t".into()));
        assert_eq!(s.session().type_specs[&id].text, "Ra\nt");
        assert!(layers::bounds(&s.session().doc, id).is_some(), "the layer has pixels");
        assert!(press(&mut s, Key::Escape));
        assert!(!s.is_typing_text());
        assert!(!press(&mut s, Key::Escape), "nothing to end");
    }

    #[test]
    fn a_new_letter_replaces_the_selected_text() {
        let mut s = AppState::new(true);
        let id = typing(&mut s);
        press(&mut s, Key::Text("one".into()));
        press(&mut s, Key::Enter);
        press(&mut s, Key::Text("two".into()));
        let all = KeyEvent { key: Key::Text("a".into()), mods: Mods { ctrl: true, ..Default::default() } };
        assert!(key(&mut s, &all));
        let parts = selected_parts(&s.session().type_specs[&id], 0, 7);
        assert_eq!(parts.len(), 2, "one bar for each line");
        press(&mut s, Key::Text("x".into()));
        assert_eq!(s.session().type_specs[&id].text, "x");
        key(&mut s, &all);
        press(&mut s, Key::Backspace);
        assert_eq!(s.session().type_specs[&id].text, "");
        assert!(press(&mut s, Key::Backspace), "nothing to remove is no error");
    }

    #[test]
    fn a_drag_on_the_text_selects_letters() {
        let mut s = AppState::new(true);
        s.set_tool(Tool::Type);
        let id = typing(&mut s);
        press(&mut s, Key::Text("Rattle".into()));
        let spec = s.session().type_specs[&id].clone();
        let y = spec.y as f32 + 10.0;
        super::super::simulate(&mut s, &[[spec.x as f32 + 1.0, y], [spec.x as f32 + 900.0, y]]);
        let t = s.tools.type_.typing.as_ref().unwrap();
        assert_eq!((t.anchor, t.caret), (0, 6));
    }

    #[test]
    fn an_empty_text_leaves_no_layer() {
        let mut s = AppState::new(true);
        let n = s.session().doc.layers.len();
        typing(&mut s);
        assert_eq!(s.session().doc.layers.len(), n + 1);
        finish(&mut s);
        assert_eq!(s.session().doc.layers.len(), n);
    }

    fn preedit(s: &mut AppState, text: &str) {
        assert!(ime(s, &Ime::Preedit(text.into(), Some((text.len(), text.len())), Vec::new())));
    }

    fn commit(s: &mut AppState, text: &str) {
        assert!(ime(s, &Ime::Commit(text.into())));
    }

    fn text_of(s: &AppState, id: u32) -> &str {
        &s.session().type_specs[&id].text
    }

    #[test]
    fn composition_shows_live_and_the_commit_replaces_it() {
        let mut s = AppState::new(true);
        let id = typing(&mut s);
        // Each letter of the word arrives as a preedit update and is on
        // the canvas at once, before any suggestion is tapped.
        for word in ["h", "he", "hel", "hell", "hello"] {
            preedit(&mut s, word);
            assert_eq!(text_of(&s, id), word);
            assert!(layers::bounds(&s.session().doc, id).is_some(), "the composition has pixels");
        }
        // Tapping the suggestion commits the same word: no duplication.
        commit(&mut s, "hello");
        assert_eq!(text_of(&s, id), "hello");
        assert_eq!(s.tools.type_.typing.as_ref().map(|t| (t.anchor, t.caret)), Some((5, 5)));
        // The next word composes after it; a corrected commit replaces the
        // composition, and the empty preedit some keyboards send first
        // does not eat the committed text either.
        preedit(&mut s, " wurld");
        assert_eq!(text_of(&s, id), "hello wurld");
        preedit(&mut s, "");
        assert_eq!(text_of(&s, id), "hello");
        commit(&mut s, " world");
        assert_eq!(text_of(&s, id), "hello world");
    }

    #[test]
    fn backspace_and_escape_edit_the_composition() {
        let mut s = AppState::new(true);
        let id = typing(&mut s);
        commit(&mut s, "say ");
        preedit(&mut s, "سلام");
        assert_eq!(text_of(&s, id), "say سلام");
        // Backspace during composition removes its last letter, whether
        // the keyboard sends a shorter preedit or a Backspace key.
        press(&mut s, Key::Backspace);
        assert_eq!(text_of(&s, id), "say سلا");
        preedit(&mut s, "سل");
        assert_eq!(text_of(&s, id), "say سل");
        // Escape cancels the composition only, typing goes on.
        press(&mut s, Key::Escape);
        assert_eq!(text_of(&s, id), "say ");
        assert!(s.is_typing_text());
        preedit(&mut s, "سلام");
        commit(&mut s, "سلام");
        assert_eq!(text_of(&s, id), "say سلام");
        // Ending typing with a composition open keeps its text.
        preedit(&mut s, " دنیا");
        finish(&mut s);
        assert_eq!(text_of(&s, id), "say سلام دنیا");
    }

    #[test]
    fn composition_replaces_the_selection_and_keeps_its_cursor() {
        let mut s = AppState::new(true);
        let id = typing(&mut s);
        press(&mut s, Key::Text("one two".into()));
        // Select "two" and compose over it.
        if let Some(t) = &mut s.tools.type_.typing {
            t.anchor = 4;
            t.caret = 7;
        }
        preedit(&mut s, "سلام");
        assert_eq!(text_of(&s, id), "one سلام");
        // A cursor range inside the composition becomes the selection.
        assert!(ime(&mut s, &Ime::Preedit("سلام".into(), Some((0, 4)), Vec::new())));
        assert_eq!(s.tools.type_.typing.as_ref().map(|t| (t.anchor, t.caret)), Some((4, 6)));
        // An empty preedit with nothing composing must not delete a
        // selection the person made.
        commit(&mut s, "سلام");
        if let Some(t) = &mut s.tools.type_.typing {
            t.anchor = 0;
            t.caret = 3;
        }
        preedit(&mut s, "");
        assert_eq!(text_of(&s, id), "one سلام");
        assert_eq!(s.tools.type_.typing.as_ref().map(|t| (t.anchor, t.caret)), Some((0, 3)));
    }

    #[test]
    fn a_press_puts_the_caret_between_the_nearest_letters() {
        let spec = TypeLayerSpec { text: "wide\nil".into(), x: 0, y: 0, size_px: 100.0, ..Default::default() };
        assert_eq!(caret_at(&spec, [-50.0, 10.0]), 0);
        assert_eq!(caret_at(&spec, [999.0, 10.0]), 4);
        assert_eq!(caret_at(&spec, [999.0, 500.0]), 7);
        let (p, _) = caret_place(&spec, 6);
        assert_eq!(caret_at(&spec, [p[0], p[1] + 20.0]), 6);
        // Persian runs right to left: the caret starts at the right edge
        // and a press there puts it before the first letter.
        let spec = TypeLayerSpec { text: "سلام".into(), x: 0, y: 0, size_px: 100.0, ..Default::default() };
        let (start, _) = caret_place(&spec, 0);
        let (end, _) = caret_place(&spec, 4);
        assert!(start[0] > end[0] + 50.0, "start {start:?} end {end:?}");
        assert_eq!(caret_at(&spec, [start[0], 20.0]), 0);
        assert_eq!(caret_at(&spec, [end[0], 20.0]), 4);
    }
}
