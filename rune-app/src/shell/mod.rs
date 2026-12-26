//! The window: bars, panels, stage and dialogs.
//!
//! All areas are rectangles that [`areas`] calculates from the window size. Handlers use the same function, so that they
//! know where the stage is.

use rune::{Cx, El, el};
use rune_kit::Kit;

use crate::app::AppState;
use crate::dialogs::Place;
use crate::geometry::Rect;
use crate::ui::Ui;
use crate::ui::tokens::size;

pub mod dock;
pub mod frame;
pub mod home;
pub mod menus;
pub mod stage;
pub mod statusbar;
pub mod tabs;
pub mod taskbar;
pub mod titlebar;
pub mod toolbar;

pub use menus::MenuState;

/// Height of the timeline below the stage.
pub const TIMELINE_H: f32 = 232.0;

/// The areas of the window in window coordinates. An area that is not visible has the size zero.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Areas {
    pub title: Rect,
    pub options: Rect,
    pub tabs: Rect,
    pub tools: Rect,
    /// The place of the picture, without the rulers.
    pub stage: Rect,
    /// The complete dock, or the workspace that replaces it.
    pub dock: Rect,
    /// The content of the lower panel, below its header.
    pub lower: Rect,
    pub rail: Rect,
    pub timeline: Rect,
    pub status: Rect,
}

pub fn areas(s: &AppState) -> Areas {
    let [win_w, win_h] = s.win.get();
    // On a phone the bars must stay clear of the status bar, the display
    // cutout and the navigation buttons; the insets are zero on the desktop.
    let [in_t, in_r, in_b, in_l] = s.insets.get();
    // The soft keyboard covers the bottom like the navigation bar does.
    let in_b = in_b.max(s.keyboard.get());
    let (x0, y0) = (in_l.max(0.0), in_t.max(0.0));
    let w = (win_w - in_l.max(0.0) - in_r.max(0.0)).max(1.0);
    let h = (win_h - in_t.max(0.0) - in_b.max(0.0)).max(1.0);
    let mut a = Areas::default();
    if s.view.clean && !s.home {
        a.stage = Rect::new(x0, y0, w, h);
        return a;
    }
    a.title = Rect::new(x0, y0, w, size::TITLE_H);
    if s.home {
        a.stage = Rect::new(x0, y0 + size::TITLE_H, w, (h - size::TITLE_H).max(1.0));
        return a;
    }
    a.options = Rect::new(x0, y0 + size::TITLE_H, w, size::OPTIONS_H);
    let top = y0 + size::TITLE_H + size::OPTIONS_H;
    a.status = Rect::new(x0, y0 + h - size::STATUS_H, w, size::STATUS_H);
    let main_h = (h - size::TITLE_H - size::OPTIONS_H - size::STATUS_H).max(1.0);
    // The phone variants keep the side areas narrower so the canvas stays
    // the large, central area instead of a thumbnail between panels.
    let tools_w = if crate::variant::MOBILE { 40.0 } else { size::TOOLS_W };
    let rail_w = if crate::variant::MOBILE { 36.0 } else { size::RAIL_W };
    // Panel content has a fixed width, so the dock never shrinks below it.
    let dock_w = size::DOCK_W.min((w * 0.42).max(200.0));
    a.tools = Rect::new(x0, top, tools_w, main_h);
    let side = match s.workspace.get() {
        Some(side) => {
            // A workspace dialog never takes the whole screen: the canvas
            // keeps a usable strip beside it.
            let side = side.min((w - tools_w - 160.0).max(240.0));
            a.dock = Rect::new(x0 + w - side, top, side, main_h);
            side
        }
        None => {
            a.rail = Rect::new(x0 + w - rail_w, top, rail_w, main_h);
            // Mobile: the dock is a drawer over the canvas, closed by
            // default. The canvas keeps the full width between the tools
            // and the icon rail instead of shrinking beside open panels.
            let drawer = crate::variant::MOBILE;
            a.dock = if drawer && !s.dock_open {
                Rect::new(a.rail.x, top, 0.0, main_h)
            } else {
                Rect::new(a.rail.x - dock_w, top, dock_w, main_h)
            };
            let upper = if s.panel.is_some() { dock::upper_height(main_h) + 1.0 } else { 0.0 };
            a.lower = Rect::new(a.dock.x + 1.0, top + upper + size::HEADER_H, (dock_w - 1.0).max(0.0), (main_h - upper - size::HEADER_H).max(1.0));
            if drawer { rail_w } else { rail_w + dock_w }
        }
    };
    let center = (w - tools_w - side).max(1.0);
    a.tabs = Rect::new(x0 + tools_w, top, center, size::TABS_H);
    let below = if s.timeline_open { TIMELINE_H.min(main_h * 0.45) } else { 0.0 };
    a.timeline = Rect::new(x0 + tools_w, a.status.y - below, center, below);
    let ruler = if s.view.rulers { size::RULER } else { 0.0 };
    let stage_y = a.tabs.bottom() + ruler;
    a.stage = Rect::new(x0 + tools_w + ruler, stage_y, (center - ruler).max(1.0), (a.timeline.y - stage_y).max(1.0));
    a
}

pub fn stage_rect(s: &AppState) -> Rect {
    areas(s).stage
}

/// Puts an element at an area.
pub fn at(r: Rect, e: El) -> El {
    el().absolute(r.x, r.y).size(r.w, r.h).child(e)
}

pub fn view(s: &AppState, cx: &mut Cx<AppState>) -> El {
    // The Android variants scale the whole desktop layout to the phone
    // (like a browser in desktop mode), so panels and dialogs designed for
    // a wide window fit the screen instead of overflowing it. The window
    // size is reported in the zoomed layout points, so the physical size
    // is the reported size times the zoom of the previous frame.
    #[cfg(target_os = "android")]
    {
        let (rw, rh) = cx.window_size();
        let prev = s.ui_zoom.get();
        let (pw, ph) = (rw * prev, rh * prev);
        let k = (crate::variant::ui_zoom(pw, ph) * s.ui_zoom_user.get()).clamp(0.15, 2.0);
        cx.zoom(k);
        s.ui_zoom.set(k);
    }
    let (w, h) = cx.window_size();
    s.win.set([w, h]);
    // Rune reports insets in unzoomed logical points, but the layout
    // above runs in zoomed points: divide, or the bars stay under the
    // status bar and navigation buttons by the zoom factor.
    let k = s.ui_zoom.get().max(0.05);
    s.insets.set(cx.safe_area().map(|v| v / k));
    s.keyboard.set(cx.keyboard_inset() / k);
    let place = s.dialog.as_ref().map(|d| d.place(s));
    s.workspace.set(match place {
        Some(Place::Workspace { w }) => Some(w),
        _ => None,
    });
    let kit = Kit::neutral(s.palette.theme().dark);
    // The setting of the system stays valid while ours is off.
    if s.settings.reduce_motion {
        cx.reduced_motion(true);
    }
    let mut ui = Ui::new(s, &kit, [w, h]);
    ui.moves = !s.settings.reduce_motion && !cx.is_reduced_motion() && cx.window_focused();
    let a = areas(s);
    let mut root = el().key("root").w_full().h_full().fill(ui.t.stage).on_magnify(|st: &mut AppState, ev: rune::MagnifyEvent, _| {
        // Pinch anywhere outside the canvas zooms the whole interface,
        // like a browser in desktop mode. The stage keeps its own pinch.
        #[cfg(target_os = "android")]
        {
            // Damped: a raw pinch relayouts the whole desktop interface
            // on every event, which feels jumpy and slow on a phone.
            let factor = (1.0 + ev.delta).clamp(0.8, 1.25).powf(0.45);
            let u = (st.ui_zoom_user.get() * factor).clamp(0.75, 1.6);
            st.ui_zoom_user.set(u);
            return true;
        }
        #[cfg(not(target_os = "android"))]
        {
            let _ = ev;
            false
        }
    }).on_drop_files(|st: &mut AppState, files: &[std::path::PathBuf], _| {
        crate::transfer::drop_files(st, files, crate::transfer::Target::Tabs);
    });

    if s.home {
        root = root.child(home::view(&ui, a.stage));
    } else {
        // The stage is first, so that the bars cover lines that go over its edge.
        root = root.child(stage::view(&ui, &a));
        if !s.view.clean {
            root = root.child(at(a.tabs, tabs::view(&ui, a.tabs))).child(at(a.tools, toolbar::view(&ui, a.tools)));
            if a.timeline.h > 0.0 {
                root = root.child(at(a.timeline, dock::timeline(&ui)));
            }
            root = root.child(match place {
                Some(Place::Workspace { .. }) => frame::workspace(&ui, a.dock),
                _ if a.dock.w > 0.0 => at(a.dock, dock::view(&ui, a.dock)),
                _ => el(),
            });
            if a.rail.w > 0.0 {
                root = root.child(at(a.rail, dock::rail(&ui, a.rail)));
            }
            root = root.child(at(a.options, toolbar::options(&ui, a.options))).child(at(a.status, statusbar::view(&ui, a.status)));
        }
    }
    if a.title.h > 0.0 {
        root = root.child(at(a.title, titlebar::view(&ui, a.title)));
    }
    if let Some(e) = frame::view(&ui, &a) {
        root = root.child(e);
    }
    // The messages are above the dialogs and below the menus, because a person uses an open menu now.
    if let Some(e) = statusbar::toasts(&ui, &a) {
        root = root.child(e);
    }
    if let Some(e) = menus::view(&ui) {
        root = root.child(e);
    }
    for e in ui.take_overlays() {
        root = root.child(e);
    }
    root
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panels::Panel;

    #[test]
    fn the_areas_fill_the_window_without_overlap() {
        let s = AppState::new(true);
        for (win, rulers, timeline, panel) in [
            ([1440.0, 900.0], false, false, Some(Panel::Properties)),
            ([1080.0, 680.0], true, true, None),
            ([2560.0, 1440.0], true, false, Some(Panel::Color)),
        ] {
            let mut s2 = AppState::new(true);
            s2.view.rulers = rulers;
            s2.timeline_open = timeline;
            s2.panel = panel;
            s2.win.set(win);
            let a = areas(&s2);
            let list = [a.title, a.options, a.tabs, a.tools, a.stage, a.dock, a.rail, a.timeline, a.status];
            for (i, r) in list.iter().enumerate() {
                assert!(r.x >= 0.0 && r.y >= 0.0 && r.right() <= win[0] + 0.01 && r.bottom() <= win[1] + 0.01, "{r:?}");
                for o in &list[i + 1..] {
                    assert!(r.w * r.h * o.w * o.h == 0.0 || r.intersect(o).is_none(), "{r:?} {o:?}");
                }
            }
            let ruler = if rulers { size::RULER } else { 0.0 };
            let used: f32 = list.iter().map(|r| r.w * r.h).sum::<f32>() + ruler * (a.stage.w + a.stage.h + ruler);
            assert!((used - win[0] * win[1]).abs() < 1.0, "{used}");
        }
        assert!(areas(&s).stage.w > 600.0);
    }
}
