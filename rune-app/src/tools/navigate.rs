//! Moves and zooms the view. These tools never change the document, so they also work while a dialog is open.

use std::cell::Cell;

use rattlecraft_engine::doc::Guide;
use rune::{Drag, El, GesturePhase, MagnifyEvent, Mods, Phase, RotateEvent, Shape, WheelEvent};

use super::{StageInput, Tool, command, handles};
use crate::app::AppState;
use crate::dialogs::transform;
use crate::geometry::{DocView, Fit, Rect, ViewXform};
use crate::layers;
use crate::ui::tokens::size;
use crate::ui::{Bar, Button, Look, Num, Ui, icons};

#[derive(Default)]
pub struct State {
    zoom_out: bool,
    /// Stage position of the previous event.
    last: Option<[f32; 2]>,
    /// The guide that a person drags from a ruler now: true for a vertical line, and its position in the document.
    guide: Option<(bool, f32)>,
    /// The two-finger gesture in progress, once its first channel began.
    two: Option<TwoFinger>,
    /// The stage rectangle of the last frame and its document, for resize compensation.
    stage_seen: Cell<Option<(u64, Rect)>>,
    /// How far the stage moved since the view last compensated, in stage points.
    resize_pending: Cell<[f32; 2]>,
}

/// A two-finger gesture: the canvas, or the chosen layer through Free Transform. The decision
/// is made when the first channel begins and holds until every channel ends, so a twist that
/// starts on the layer never turns into a canvas turn halfway.
#[derive(Clone, Copy)]
struct TwoFinger {
    layer: bool,
    /// The gesture opened Free Transform itself, so it confirms (or cancels) it at the end.
    implicit: bool,
    /// Channels still down: 1 pan, 2 pinch, 4 twist.
    channels: u8,
    cancelled: bool,
}

/// The drag handler of the rulers. The left ruler makes vertical guides and the top ruler makes horizontal guides. A
/// release on the ruler or outside of the document makes no guide.
pub fn ruler_drag(st: &mut AppState, vertical: bool, d: &Drag) {
    // The position is relative to the ruler. The stage starts at its other edge.
    let at = if vertical { [d.x - size::RULER, d.y] } else { [d.x, d.y - size::RULER] };
    guide_to(st, vertical, at, d.phase, d.cancelled());
}

fn guide_to(st: &mut AppState, vertical: bool, at: [f32; 2], phase: Phase, cancelled: bool) {
    let i = !vertical as usize;
    let pos = st.xform().to_doc(at)[i].round();
    let limit = st.doc_size()[i] as f32;
    let valid = !cancelled && at[i] >= 0.0 && (0.0..=limit).contains(&pos);
    st.tools.navigate.guide = valid.then_some((vertical, pos));
    if phase == Phase::Up
        && let Some((_, pos)) = st.tools.navigate.guide.take()
    {
        st.view.guides = true;
        st.edit_once("New Guide", move |s| s.doc.guides.push(Guide { horizontal: !vertical, pos_px: pos as i32 }));
    }
    st.touch();
}

/// The line of the guide that a person drags from a ruler now.
pub fn guide_overlay(ui: &Ui, xf: &ViewXform, shape: Shape) -> Shape {
    let Some((vertical, p)) = ui.s.tools.navigate.guide else { return shape };
    let far = 1e5;
    let (a, b) = if vertical { ([p, -far], [p, far]) } else { ([-far, p], [far, p]) };
    handles::line(shape, xf.to_stage(a), xf.to_stage(b), handles::GUIDE)
}

/// A turn of the wheel, or two fingers on a touchpad. `d` is the movement of the content: a turn away from the person is
/// positive. The wheel zooms at the pointer, and two fingers move the view. If the settings say so, the wheel also moves the
/// view, with Shift to the side. With Cmd, Ctrl or Alt, both zoom.
pub fn wheel(st: &mut AppState, d: [f32; 2], touchpad: bool, m: Mods) {
    let zooms = command(m) || m.alt;
    if !zooms && (touchpad || st.settings.wheel_moves || d[1] == 0.0) {
        // Some systems change the direction themselves while Shift is down.
        let d = if m.shift && d[0] == 0.0 { [d[1], 0.0] } else { d };
        return st.change_view(|v, stage, doc| v.pan_by(d, stage, doc));
    }
    // Some systems send a turn with Alt or Shift as a movement to the side.
    let dy = if d[1] == 0.0 { d[0] } else { d[1] };
    if dy == 0.0 {
        return;
    }
    // A touchpad sends many small movements, and a wheel sends few large steps.
    let f = if touchpad {
        (dy.abs() * 0.01).exp()
    } else if dy.abs() < 4.0 {
        1.04
    } else {
        1.1
    };
    let stage = st.stage_size();
    let at = st.hover.unwrap_or([stage[0] * 0.5, stage[1] * 0.5]);
    pinch(st, if dy > 0.0 { f } else { 1.0 / f }, at);
}

/// Makes the picture `k` times as large at a position of the stage. Two fingers that move apart on a touchpad do this.
/// One event changes the size by at most a quarter: in a browser, one step of the wheel with Ctrl is a pinch by half.
pub fn pinch(st: &mut AppState, k: f32, at: [f32; 2]) {
    st.change_view(|v, stage, _| v.zoom_at(v.zoom * k.clamp(0.8, 1.25), at, stage));
}

// ---- Stage resize and home ----

/// Records the stage rectangle of this frame and returns how far the picture must be shifted
/// in the drawing to keep its place in the window. The view itself is compensated by
/// [`apply_stage_resize`] at the next stage handler, where the state can change. Without this,
/// a UI pinch or a keyboard that relayouts the stage throws a free view to the new center.
pub fn note_stage_rect(s: &AppState, r: Rect) -> [f32; 2] {
    let nav = &s.tools.navigate;
    let mut pending = nav.resize_pending.get();
    match nav.stage_seen.get() {
        Some((id, old)) if id == s.tab().id => {
            pending = [pending[0] + r.x - old.x + (r.w - old.w) * 0.5, pending[1] + r.y - old.y + (r.h - old.h) * 0.5];
        }
        _ => pending = [0.0, 0.0],
    }
    nav.stage_seen.set(Some((s.tab().id, r)));
    if s.tab().view.fit != Fit::Free {
        pending = [0.0, 0.0];
    }
    nav.resize_pending.set(pending);
    pending
}

/// Applies the recorded stage movement to the view, so positions from the handlers agree with
/// the compensated drawing.
pub fn apply_stage_resize(st: &mut AppState) {
    let pending = st.tools.navigate.resize_pending.replace([0.0, 0.0]);
    if pending != [0.0, 0.0] {
        st.change_view(|v, _, _| v.stage_shifted(pending));
    }
}

/// True when the picture is not home and no two-finger gesture is running: the stage shows
/// its Fit button then, so a lost canvas is one tap from recoverable.
pub fn off_home(s: &AppState) -> bool {
    s.tools.navigate.two.is_none() && !s.doc_view().is_home(s.stage_size(), s.doc_size())
}

/// Back home: upright, unmirrored, Fit Screen.
pub fn go_home(st: &mut AppState) {
    apply_stage_resize(st);
    st.change_view(|v, _, _| {
        v.angle = 0.0;
        v.flip = false;
        v.fit = Fit::Screen;
    });
    st.touch();
}

// ---- Two-finger gestures ----

enum Delta {
    Pan([f32; 2]),
    Scale(f32),
    Rotate(f32),
}

/// Whether a two-finger gesture at this stage midpoint turns the layer, and whether it must
/// open Free Transform itself. The Move tool or an open Free Transform, with the midpoint
/// inside the chosen layer (grown by a finger radius), transforms the layer. The Hand and
/// Zoom tools, painting tools, another dialog, or a midpoint outside the layer move the canvas.
fn layer_gesture(st: &mut AppState, mid: [f32; 2]) -> Option<bool> {
    let xf = st.xform();
    let doc_mid = xf.to_doc(mid);
    let radius = 26.0 / xf.zoom.max(0.01);
    let inside = |r: Rect| r.inset(-radius).contains(doc_mid);
    if st.dialog.is_some() {
        return transform::gesture_bounds(st).filter(|r| inside(*r)).map(|_| false);
    }
    if st.tools.tool != Tool::Move {
        return None;
    }
    let id = st.active_layer_id()?;
    if !layers::bounds(&st.session().doc, id).is_some_and(inside) {
        return None;
    }
    transform::open(st);
    // A locked or empty layer refuses: the gesture moves the canvas instead of erroring again
    // on every channel.
    st.dialog.is_some().then_some(true)
}

fn apply_canvas(st: &mut AppState, mid: [f32; 2], delta: Delta) {
    match delta {
        Delta::Pan(d) => st.change_view(|v, stage, doc| v.pan_by(d, stage, doc)),
        Delta::Scale(k) => pinch(st, k, mid),
        Delta::Rotate(degrees) => st.change_view(|v, stage, doc| v.rotate_at(degrees, mid, stage, doc)),
    }
}

fn apply_layer(st: &mut AppState, delta: Delta) {
    match delta {
        Delta::Pan(d) => {
            let xf = st.xform();
            let (a, b) = (xf.to_doc([0.0, 0.0]), xf.to_doc(d));
            transform::gesture_delta(st, [b[0] - a[0], b[1] - a[1]], 1.0, 0.0);
        }
        Delta::Scale(k) => transform::gesture_delta(st, [0.0, 0.0], k, 0.0),
        Delta::Rotate(degrees) => transform::gesture_delta(st, [0.0, 0.0], 1.0, degrees),
    }
}

/// One channel event of a two-finger gesture. Only a gesture whose first channel reports
/// `Began` can take the layer; unphased events (a trackpad, Ctrl+wheel) always move the
/// canvas, so they cannot open a transform they would never confirm.
fn two_finger(st: &mut AppState, channel: u8, phase: GesturePhase, cancelled: bool, mid: [f32; 2], delta: Delta) {
    apply_stage_resize(st);
    if phase == GesturePhase::Began && st.tools.navigate.two.is_none() {
        let layer = layer_gesture(st, mid);
        st.tools.navigate.two = Some(TwoFinger { layer: layer.is_some(), implicit: layer == Some(true), channels: 0, cancelled: false });
        if layer.is_some() {
            transform::gesture_begin(st, st.xform().to_doc(mid));
        }
    }
    let Some(mut two) = st.tools.navigate.two else {
        apply_canvas(st, mid, delta);
        if phase == GesturePhase::Ended {
            st.change_view(|v, stage, doc| v.settle_home(stage, doc));
        }
        return;
    };
    two.channels |= channel;
    two.cancelled |= cancelled;
    if two.layer {
        apply_layer(st, delta);
    } else {
        apply_canvas(st, mid, delta);
    }
    if phase == GesturePhase::Ended {
        two.channels &= !channel;
        if two.channels == 0 {
            st.tools.navigate.two = None;
            if two.layer {
                transform::gesture_end(st, two.cancelled, two.implicit);
            } else {
                st.change_view(|v, stage, doc| v.settle_home(stage, doc));
            }
            st.touch();
            return;
        }
    }
    st.tools.navigate.two = Some(two);
}

/// A wheel event on the stage. A two-finger touch pan goes through the gesture arbitration;
/// a mouse wheel and a touchpad scroll keep the old behavior.
pub fn wheel_event(st: &mut AppState, ev: WheelEvent, m: Mods) {
    if ev.touch {
        two_finger(st, 1, ev.phase, ev.cancelled, [ev.x, ev.y], Delta::Pan([ev.dx, ev.dy]));
    } else {
        apply_stage_resize(st);
        wheel(st, [ev.dx, ev.dy], ev.precise, m);
    }
}

/// A pinch on the stage: the layer under the fingers with the Move tool, else the canvas.
pub fn magnify_event(st: &mut AppState, ev: MagnifyEvent) {
    if ev.wheel {
        apply_stage_resize(st);
        pinch(st, 1.0 + ev.delta, [ev.x, ev.y]);
    } else {
        two_finger(st, 2, ev.phase, ev.cancelled, [ev.x, ev.y], Delta::Scale(1.0 + ev.delta));
    }
}

/// A two-finger twist on the stage. Without this handler a twist fell through to pan and zoom
/// and the canvas lurched; now it turns the layer or the view around the midpoint.
pub fn rotate_event(st: &mut AppState, ev: RotateEvent) {
    two_finger(st, 4, ev.phase, ev.cancelled, [ev.x, ev.y], Delta::Rotate(ev.degrees));
}

pub fn input(st: &mut AppState, tool: Tool, e: &StageInput) {
    let last = st.tools.navigate.last.replace(e.at).filter(|_| !e.down()).unwrap_or(e.at);
    if e.up() {
        st.tools.navigate.last = None;
    }
    if tool == Tool::Hand {
        if e.down() && st.tools.keys.double() {
            st.cmd("view.fitOnScreen");
            return;
        }
        let d = [e.at[0] - last[0], e.at[1] - last[1]];
        if d != [0.0, 0.0] {
            st.change_view(|v, stage, doc| v.pan_by(d, stage, doc));
        }
        return;
    }
    if e.moved {
        // A drag to the right makes the picture larger, around the place where the drag started.
        let k = ((e.at[0] - last[0]) * 0.01).exp();
        st.change_view(|v, stage, _| v.zoom_at(v.zoom * k, e.start_at, stage));
    } else if e.up() && !e.cancelled {
        // Alt changes the direction.
        let larger = st.tools.navigate.zoom_out == st.tools.keys.now.alt;
        st.change_view(|v, stage, _| v.zoom_at(DocView::next_step(v.zoom, larger), e.at, stage));
    }
}

pub fn options(ui: &Ui, tool: Tool, mut bar: Bar) -> El {
    let v = ui.s.doc_view();
    if tool == Tool::Zoom {
        let out = ui.s.tools.navigate.zoom_out;
        bar = bar.icons("zoom-mode", &[(&icons::PLUS, "Zoom in"), (&icons::MINUS, "Zoom out")], out as usize, |st, i| st.tools.navigate.zoom_out = i == 1);
    }
    let zoom = Num { decimals: 1, ..Num::new(v.zoom * 100.0, 1.0, 6400.0, "%").curve(3.0) };
    bar.num("view-zoom", "Zoom", zoom, "6400.0%", |st, p, _| st.change_view(|v, stage, _| v.zoom_at(p / 100.0, [stage[0] * 0.5, stage[1] * 0.5], stage)))
        .button("view-fit", "Fit screen", Button::Secondary, Look::on(v.fit == Fit::Screen), |st| {
            st.cmd("view.fitOnScreen");
        })
        .button("view-100", "100%", Button::Secondary, Look::on(v.zoom == 1.0), |st| {
            st.cmd("view.actualPixels");
        })
        .sep()
        .num("view-angle", "Rotate", Num::new(v.angle, -180.0, 180.0, "°"), "+180°", |st, a, _| st.change_view(|v, _, _| v.angle = a))
        .toggle("view-mirror", &icons::SYMMETRY, "Mirror the view", v.flip, |st, on| st.change_view(|v, _, _| v.flip = on))
        .finish()
}

pub fn overlay(_ui: &Ui, _tool: Tool, _xf: &ViewXform, shape: Shape) -> Shape {
    shape
}

pub fn cancel(_st: &mut AppState, _tool: Tool) -> bool {
    false
}

pub fn confirm(_st: &mut AppState, _tool: Tool) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drag_from_a_ruler_makes_a_guide_with_one_undo_step() {
        for vertical in [true, false] {
            let mut s = AppState::new(true);
            let (guides, steps) = (s.session().doc.guides.len(), s.session().past.len());
            let at = s.xform().to_stage([120.0, 90.0]);
            guide_to(&mut s, vertical, [at[0] - 40.0, at[1] - 40.0], Phase::Down, false);
            guide_to(&mut s, vertical, at, Phase::Move, false);
            assert!(s.tools.navigate.guide.is_some());
            guide_to(&mut s, vertical, at, Phase::Up, false);
            let g = *s.session().doc.guides.last().unwrap();
            assert_eq!((g.horizontal, g.pos_px), (!vertical, if vertical { 120 } else { 90 }));
            assert_eq!(s.session().past.len(), steps + 1);
            s.cmd("edit.undo");
            assert_eq!(s.session().doc.guides.len(), guides);
        }
    }

    #[test]
    fn the_wheel_zooms_or_moves_the_view() {
        let (none, shift) = (Mods::default(), Mods { shift: true, ..Default::default() });
        let mut s = AppState::new(true);
        let view = |s: &AppState| (s.doc_view().zoom, s.doc_view().center);
        let (zoom, _) = view(&s);
        wheel(&mut s, [0.0, 20.0], false, none);
        assert!(view(&s).0 > zoom, "a turn away from the person makes the picture larger");
        s.settings.wheel_moves = true;
        let (zoom, center) = view(&s);
        wheel(&mut s, [0.0, -30.0], false, none);
        let (z, down) = view(&s);
        assert!(z == zoom && down[1] > center[1] && down[0] == center[0]);
        // With Shift, some systems send the movement to the side, and others send the usual movement.
        for d in [[0.0, -30.0], [-30.0, 0.0]] {
            let before = view(&s).1;
            wheel(&mut s, d, false, shift);
            let (z, right) = view(&s);
            assert!(z == zoom && right[0] > before[0] && right[1] == before[1]);
        }
        for m in [Mods { ctrl: true, ..none }, Mods { alt: true, ..none }, Mods { cmd: true, ..none }] {
            let before = view(&s).0;
            wheel(&mut s, [0.0, 20.0], false, m);
            assert!(view(&s).0 > before, "{m:?}");
        }
    }

    #[test]
    fn two_fingers_move_the_view_and_a_pinch_zooms() {
        let none = Mods::default();
        let mut s = AppState::new(true);
        let view = |s: &AppState| (s.doc_view().zoom, s.doc_view().center);
        let (zoom, center) = view(&s);
        wheel(&mut s, [-12.0, -8.0], true, none);
        let (z, moved) = view(&s);
        assert!(z == zoom && moved[0] > center[0] && moved[1] > center[1], "two fingers never zoom");
        // Many small movements give the same zoom as one large movement.
        let alt = Mods { alt: true, ..none };
        (0..10).for_each(|_| wheel(&mut s, [0.0, 4.0], true, alt));
        assert!((view(&s).0 / zoom - 0.4f32.exp()).abs() < 1e-3, "{}", view(&s).0 / zoom);
        // The point below the fingers stays in its place. The view uses whole pixels of the screen.
        let stage = s.stage_size();
        let at = [stage[0] * 0.4, stage[1] * 0.6];
        let ((zoom, center), point) = (view(&s), s.xform().to_doc(at));
        pinch(&mut s, 1.25, at);
        let after = s.xform().to_doc(at);
        assert!((view(&s).0 / zoom - 1.25).abs() < 1e-3);
        assert!((0..2).all(|k| (after[k] - point[k]).abs() * view(&s).0 <= 1.0), "{point:?} {after:?}");
        // In a browser, one step of the wheel with Ctrl is a large pinch.
        let large = view(&s).0;
        pinch(&mut s, 0.5, at);
        assert!((view(&s).0 / large - 0.8).abs() < 1e-3);
        // Many small steps in both directions end at the start.
        (0..200).for_each(|_| pinch(&mut s, 1.005, at));
        (0..200).for_each(|_| pinch(&mut s, 1.0 / 1.005, at));
        let end = view(&s);
        assert!((end.0 / zoom - 1.0).abs() < 1e-3, "{} {zoom}", end.0);
        assert!((0..2).all(|k| (end.1[k] - center[k]).abs() < 0.05), "{center:?} {:?}", end.1);
    }

    #[test]
    fn a_release_on_the_ruler_makes_no_guide() {
        let mut s = AppState::new(true);
        let guides = s.session().doc.guides.len();
        guide_to(&mut s, true, [-5.0, 50.0], Phase::Up, false);
        guide_to(&mut s, false, [50.0, 60.0], Phase::Up, true);
        assert_eq!(s.session().doc.guides.len(), guides);
    }

    /// A document with one unlocked layer: a red rectangle of 40 x 20 at (30, 40).
    fn red_state() -> AppState {
        use rattlecraft_engine::color::Rgba8;
        use rattlecraft_engine::session::StudioSession;
        let mut s = AppState::new(true);
        s.add_doc(StudioSession::new_blank("T", 200, 160, Rgba8::transparent()));
        let l = &mut s.session_mut().doc.layers[0];
        (l.flags.locked_all, l.flags.locked_position, l.flags.locked_pixels) = (false, false, false);
        for y in 40..60 {
            for x in 30..70 {
                l.pixels.set_pixel(x, y, Rgba8::new(255, 0, 0, 255));
            }
        }
        s.touch();
        s
    }

    fn red_bounds(s: &AppState) -> Rect {
        layers::bounds(&s.session().doc, s.session().doc.layers[0].id).unwrap()
    }

    fn pinch_gesture(s: &mut AppState, mid: [f32; 2], delta: f32) {
        for (phase, d) in [(GesturePhase::Began, 0.0), (GesturePhase::Moved, delta), (GesturePhase::Ended, 0.0)] {
            magnify_event(s, MagnifyEvent::new(d).at(mid[0], mid[1]).phase(phase));
        }
    }

    #[test]
    fn a_pinch_on_the_layer_transforms_it_with_one_undo_step() {
        let mut s = red_state();
        assert_eq!(s.tools.tool, Tool::Move);
        let (steps, mid) = (s.session().past.len(), s.xform().to_stage([50.0, 50.0]));
        pinch_gesture(&mut s, mid, 1.0);
        assert!(s.dialog.is_none(), "the implicit transform confirmed itself");
        assert_eq!(s.session().past.len(), steps + 1, "one undo step");
        let b = red_bounds(&s);
        assert!((b.w - 80.0).abs() <= 4.0 && (b.h - 40.0).abs() <= 4.0, "scaled about the midpoint: {b:?}");
        assert!((b.center()[0] - 50.0).abs() <= 2.0 && (b.center()[1] - 50.0).abs() <= 2.0, "{b:?}");
        s.cmd("edit.undo");
        let b = red_bounds(&s);
        assert!((b.w - 40.0).abs() <= 2.0 && (b.h - 20.0).abs() <= 2.0, "{b:?}");
    }

    #[test]
    fn a_twist_on_the_layer_turns_it_and_a_cancel_restores_it() {
        let mut s = red_state();
        let (steps, mid) = (s.session().past.len(), s.xform().to_stage([50.0, 50.0]));
        // Counterclockwise -90 reported means the fingers turned clockwise: width and height swap.
        for (phase, d) in [(GesturePhase::Began, 0.0), (GesturePhase::Moved, -90.0), (GesturePhase::Ended, 0.0)] {
            rotate_event(&mut s, RotateEvent::new(d).at(mid[0], mid[1]).phase(phase));
        }
        let b = red_bounds(&s);
        assert!((b.w - 20.0).abs() <= 4.0 && (b.h - 40.0).abs() <= 4.0, "{b:?}");
        assert_eq!(s.session().past.len(), steps + 1);
        // A cancelled gesture leaves the layer and the history alone.
        let (pixels, steps) = (s.session().doc.layers[0].pixels.data.clone(), s.session().past.len());
        for (phase, d, cancelled) in [(GesturePhase::Began, 0.0, false), (GesturePhase::Moved, -30.0, false), (GesturePhase::Ended, 0.0, true)] {
            rotate_event(&mut s, RotateEvent::new(d).at(mid[0], mid[1]).phase(phase).cancelled(cancelled));
        }
        assert_eq!(s.session().doc.layers[0].pixels.data, pixels);
        assert_eq!(s.session().past.len(), steps);
        assert!(s.dialog.is_none());
    }

    #[test]
    fn the_hand_tool_a_painting_tool_and_outside_the_layer_move_the_canvas() {
        for tool in [Tool::Hand, Tool::Zoom, Tool::Brush] {
            let mut s = red_state();
            s.set_tool(tool);
            let (steps, zoom, mid) = (s.session().past.len(), s.doc_view().zoom, s.xform().to_stage([50.0, 50.0]));
            pinch_gesture(&mut s, mid, 0.2);
            assert!(s.doc_view().zoom > zoom, "{tool:?} zooms the canvas");
            assert_eq!(s.session().past.len(), steps, "{tool:?} makes no undo step");
            assert!(s.dialog.is_none());
        }
        // The Move tool with the midpoint outside the layer: the canvas, not the layer.
        let mut s = red_state();
        let (steps, zoom) = (s.session().past.len(), s.doc_view().zoom);
        let outside = s.xform().to_stage([180.0, 140.0]);
        pinch_gesture(&mut s, outside, 0.2);
        assert!(s.doc_view().zoom > zoom && s.session().past.len() == steps && s.dialog.is_none());
        // A twist with the Hand tool turns the view, counterclockwise as reported.
        let mut s = red_state();
        s.set_tool(Tool::Hand);
        let mid = s.xform().to_stage([100.0, 80.0]);
        for (phase, d) in [(GesturePhase::Began, 0.0), (GesturePhase::Moved, 20.0), (GesturePhase::Ended, 0.0)] {
            rotate_event(&mut s, RotateEvent::new(d).at(mid[0], mid[1]).phase(phase));
        }
        assert_eq!(s.doc_view().angle, -20.0);
        assert!(off_home(&s));
        go_home(&mut s);
        assert_eq!((s.doc_view().angle, s.doc_view().fit), (0.0, Fit::Screen));
        assert!(!off_home(&s));
        // A small twist settles back home on release.
        for (phase, d) in [(GesturePhase::Began, 0.0), (GesturePhase::Moved, 3.0), (GesturePhase::Ended, 0.0)] {
            rotate_event(&mut s, RotateEvent::new(d).at(mid[0], mid[1]).phase(phase));
        }
        assert_eq!((s.doc_view().angle, s.doc_view().fit), (0.0, Fit::Screen));
    }

    #[test]
    fn a_stage_resize_does_not_throw_the_picture() {
        let mut s = red_state();
        s.tab_mut().view = DocView { zoom: 1.0, center: [100.0, 80.0], fit: Fit::Free, ..DocView::default() };
        let first = Rect::new(100.0, 50.0, 800.0, 600.0);
        assert_eq!(note_stage_rect(&s, first), [0.0, 0.0]);
        // The dock opens and the keyboard rises: origin and size both change.
        let second = Rect::new(300.0, 50.0, 600.0, 400.0);
        let shift = note_stage_rect(&s, second);
        assert_eq!(shift, [100.0, -100.0]);
        apply_stage_resize(&mut s);
        assert_eq!(note_stage_rect(&s, second), [0.0, 0.0], "compensated once");
        // The document center kept its window place: stage center plus origin, before and after.
        let v = s.tab().view;
        assert_eq!(v.center, [200.0, -20.0]);
    }
}
