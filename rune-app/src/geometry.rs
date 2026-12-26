//! Rectangles, and the transform between the document and the stage.
//!
//! The stage is the area around the picture. A stage position is in logical pixels from the top left corner of the stage.
//! A document position is in document pixels. The center of the first pixel is at (0.5, 0.5).

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn from_points(a: [f32; 2], b: [f32; 2]) -> Self {
        Self { x: a[0].min(b[0]), y: a[1].min(b[1]), w: (a[0] - b[0]).abs(), h: (a[1] - b[1]).abs() }
    }

    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    pub fn center(&self) -> [f32; 2] {
        [self.x + self.w * 0.5, self.y + self.h * 0.5]
    }

    pub fn contains(&self, p: [f32; 2]) -> bool {
        p[0] >= self.x && p[0] < self.right() && p[1] >= self.y && p[1] < self.bottom()
    }

    pub fn inset(&self, d: f32) -> Self {
        Self { x: self.x + d, y: self.y + d, w: (self.w - 2.0 * d).max(0.0), h: (self.h - 2.0 * d).max(0.0) }
    }

    pub fn intersect(&self, o: &Rect) -> Option<Rect> {
        let (x0, y0) = (self.x.max(o.x), self.y.max(o.y));
        let (x1, y1) = (self.right().min(o.right()), self.bottom().min(o.bottom()));
        (x1 > x0 && y1 > y0).then(|| Rect::new(x0, y0, x1 - x0, y1 - y0))
    }

    pub fn corners(&self) -> [[f32; 2]; 4] {
        [[self.x, self.y], [self.right(), self.y], [self.right(), self.bottom()], [self.x, self.bottom()]]
    }

    /// The smallest rectangle around the points.
    pub fn around(points: &[[f32; 2]]) -> Option<Rect> {
        let first = points.first()?;
        let mut b = [first[0], first[1], first[0], first[1]];
        for p in points {
            b = [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])];
        }
        Some(Rect::new(b[0], b[1], b[2] - b[0], b[3] - b[1]))
    }
}

pub const MIN_ZOOM: f32 = 0.01;
pub const MAX_ZOOM: f32 = 64.0;

/// The zoom factors of the Zoom In and Zoom Out commands.
#[rustfmt::skip]
const ZOOM_STEPS: &[f32] = &[
    0.01, 0.02, 0.03, 0.04, 0.05, 0.0625, 0.0833, 0.125, 0.1667, 0.25, 0.3333, 0.5, 0.6667,
    1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 8.0, 12.0, 16.0, 32.0, 64.0,
];

/// How the zoom factor follows the size of the stage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    /// The person selected a zoom factor or moved the view.
    Free,
    /// The complete picture is visible, but not larger than 100 %.
    Open,
    /// The complete picture uses the available space.
    Screen,
}

/// What part of the document the stage shows. Each document has its own view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DocView {
    pub zoom: f32,
    /// The document position in the center of the stage.
    pub center: [f32; 2],
    /// Rotation of the view in degrees, clockwise. It does not change the document.
    pub angle: f32,
    /// Mirrors the view from left to right. It does not change the document.
    pub flip: bool,
    pub fit: Fit,
}

impl Default for DocView {
    fn default() -> Self {
        Self { zoom: 1.0, center: [0.0, 0.0], angle: 0.0, flip: false, fit: Fit::Open }
    }
}

/// Free space around the picture in the fit modes: left and right, top, bottom. The task bar needs the bottom space.
/// On the phone variants the stage is narrow, so the margins shrink and the
/// picture opens as large as the stage allows instead of a tiny thumbnail.
fn fit_margin() -> [f32; 3] {
    if crate::variant::ANDROID_VARIANT { [14.0, 14.0, 56.0] } else { [40.0, 36.0, 84.0] }
}

impl DocView {
    /// Recalculates zoom and center in the fit modes. The caller does this before it draws and before it uses a position.
    pub fn update_fit(&mut self, stage: [f32; 2], doc: [u32; 2]) {
        if self.fit == Fit::Free || stage[0] < 1.0 || stage[1] < 1.0 {
            return;
        }
        let (dw, dh) = (doc[0].max(1) as f32, doc[1].max(1) as f32);
        let (sin, cos) = self.angle.to_radians().sin_cos();
        let (bw, bh) = (dw * cos.abs() + dh * sin.abs(), dw * sin.abs() + dh * cos.abs());
        let margin = fit_margin();
        let room = [(stage[0] - 2.0 * margin[0]).max(16.0), (stage[1] - margin[1] - margin[2]).max(16.0)];
        let limit = if self.fit == Fit::Open { 1.0 } else { MAX_ZOOM };
        self.zoom = (room[0] / bw).min(room[1] / bh).clamp(MIN_ZOOM, limit);
        // The picture is a little above the center, because the task bar is at the bottom.
        let up = ((margin[2] - margin[1]) * 0.5).min((stage[1] - bh * self.zoom).max(0.0) * 0.5);
        let shift = self.unrotate([0.0, up / self.zoom]);
        self.center = [dw * 0.5 + shift[0], dh * 0.5 + shift[1]];
    }

    fn unrotate(&self, v: [f32; 2]) -> [f32; 2] {
        let (sin, cos) = self.angle.to_radians().sin_cos();
        let r = [v[0] * cos + v[1] * sin, -v[0] * sin + v[1] * cos];
        [if self.flip { -r[0] } else { r[0] }, r[1]]
    }

    pub fn xform(&self, stage: [f32; 2]) -> ViewXform {
        let (sin, cos) = if self.angle == 0.0 { (0.0, 1.0) } else { self.angle.to_radians().sin_cos() };
        let f = if self.flip { -1.0 } else { 1.0 };
        let z = self.zoom;
        let m = [cos * f * z, -sin * z, sin * f * z, cos * z];
        let mut t =
            [stage[0] * 0.5 - (m[0] * self.center[0] + m[1] * self.center[1]), stage[1] * 0.5 - (m[2] * self.center[0] + m[3] * self.center[1])];
        if self.angle == 0.0 {
            // Whole pixels keep the picture sharp at 100 %.
            t = [t[0].round(), t[1].round()];
        }
        ViewXform { zoom: z, m, t, straight: self.angle == 0.0 && !self.flip }
    }

    /// Changes the zoom factor and keeps the document position under `anchor` (a stage position) in place.
    pub fn zoom_at(&mut self, zoom: f32, anchor: [f32; 2], stage: [f32; 2]) {
        // This does not use `xform`, because it rounds to whole pixels. The errors of many small steps would add up.
        let from_center = |v: &Self| v.unrotate([(anchor[0] - stage[0] * 0.5) / v.zoom, (anchor[1] - stage[1] * 0.5) / v.zoom]);
        let before = from_center(self);
        self.zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        self.fit = Fit::Free;
        let after = from_center(self);
        self.center = [self.center[0] + before[0] - after[0], self.center[1] + before[1] - after[1]];
    }

    /// The next zoom factor of the list, larger or smaller.
    pub fn next_step(zoom: f32, larger: bool) -> f32 {
        if larger {
            ZOOM_STEPS.iter().copied().find(|s| *s > zoom * 1.001).unwrap_or(MAX_ZOOM)
        } else {
            ZOOM_STEPS.iter().rev().copied().find(|s| *s < zoom * 0.999).unwrap_or(MIN_ZOOM)
        }
    }

    /// Moves the picture by a distance on the stage. A part of the picture always stays visible.
    pub fn pan_by(&mut self, d: [f32; 2], stage: [f32; 2], doc: [u32; 2]) {
        self.fit = Fit::Free;
        let v = self.unrotate([d[0] / self.zoom, d[1] / self.zoom]);
        self.center = [self.center[0] - v[0], self.center[1] - v[1]];
        self.keep_visible(stage, doc);
    }

    /// Turns the view around a stage position. `degrees` is counterclockwise, as a two-finger twist
    /// reports it; the view angle itself is clockwise, so it goes down. The document position under
    /// the anchor stays under the anchor.
    pub fn rotate_at(&mut self, degrees: f32, anchor: [f32; 2], stage: [f32; 2], doc: [u32; 2]) {
        if !degrees.is_finite() || degrees == 0.0 {
            return;
        }
        let offset = [(anchor[0] - stage[0] * 0.5) / self.zoom, (anchor[1] - stage[1] * 0.5) / self.zoom];
        let under = self.unrotate(offset);
        let under = [self.center[0] + under[0], self.center[1] + under[1]];
        self.angle = normalize_angle(self.angle - degrees);
        self.fit = Fit::Free;
        let back = self.unrotate(offset);
        self.center = [under[0] - back[0], under[1] - back[1]];
        self.keep_visible(stage, doc);
    }

    /// The view that Fit Screen gives for this stage, with the current angle and mirror.
    fn home(&self, stage: [f32; 2], doc: [u32; 2]) -> DocView {
        let mut v = DocView { fit: Fit::Screen, ..*self };
        v.update_fit(stage, doc);
        v
    }

    /// True when the picture is home: a cardinal angle, and either a fit mode or exactly the fit
    /// zoom and center. The stage shows its Fit button when this is false.
    pub fn is_home(&self, stage: [f32; 2], doc: [u32; 2]) -> bool {
        if (self.angle / 90.0 - (self.angle / 90.0).round()).abs() * 90.0 > 0.01 {
            return false;
        }
        if self.fit != Fit::Free {
            return true;
        }
        let home = self.home(stage, doc);
        (self.zoom / home.zoom - 1.0).abs() < 0.005 && distance(self.center, home.center) * self.zoom < 1.0
    }

    /// Magnetic home snap, run when a two-finger gesture ends. The angle sticks to a multiple of
    /// 90 degrees within 4 degrees, the zoom to the fit zoom or 100 % within 4 %, and the center
    /// to the home center within 28 stage points on each axis. When all three are home the view
    /// becomes Fit Screen again, so it follows the stage from there.
    pub fn settle_home(&mut self, stage: [f32; 2], doc: [u32; 2]) {
        if stage[0] < 1.0 || stage[1] < 1.0 {
            return;
        }
        let cardinal = (self.angle / 90.0).round() * 90.0;
        if (self.angle - cardinal).abs() <= 4.0 {
            self.angle = normalize_angle(cardinal);
        }
        let home = self.home(stage, doc);
        let near = |target: f32| (self.zoom / target).ln().abs() <= 1.04f32.ln();
        let target = [home.zoom, 1.0].into_iter().filter(|t| near(*t)).min_by(|a, b| (self.zoom / a).ln().abs().total_cmp(&(self.zoom / b).ln().abs()));
        if let Some(target) = target {
            self.zoom = target;
        }
        // The center sticks axis by axis in stage points, so a mostly-centered picture settles
        // horizontally even while it is still off vertically, and the other way round.
        let d = [self.center[0] - home.center[0], self.center[1] - home.center[1]];
        let (sin, cos) = self.angle.to_radians().sin_cos();
        let f = if self.flip { -1.0 } else { 1.0 };
        let mut on_stage = [(cos * f * d[0] - sin * d[1]) * self.zoom, (sin * f * d[0] + cos * d[1]) * self.zoom];
        let mut snapped = [false; 2];
        for (v, s) in on_stage.iter_mut().zip(&mut snapped) {
            if v.abs() <= 28.0 {
                *v = 0.0;
                *s = true;
            }
        }
        if snapped == [true, true] {
            self.center = home.center;
        } else if snapped != [false, false] {
            let back = self.unrotate([on_stage[0] / self.zoom, on_stage[1] / self.zoom]);
            self.center = [home.center[0] + back[0], home.center[1] + back[1]];
        }
        if self.is_home(stage, doc) {
            self.fit = Fit::Screen;
            self.update_fit(stage, doc);
        } else if self.fit != Fit::Free && (self.zoom - home.zoom).abs() > 1e-6 {
            // A zoom snapped to 100 % in a fit mode is a chosen zoom now.
            self.fit = Fit::Free;
        }
    }

    /// Compensates a change of the stage rectangle: `shift` is how far the stage origin moved
    /// plus half the size change, in stage points. The picture keeps its place in the window
    /// instead of jumping to the new stage center. Fit modes recenter by themselves.
    pub fn stage_shifted(&mut self, shift: [f32; 2]) {
        if self.fit != Fit::Free || shift == [0.0, 0.0] {
            return;
        }
        let v = self.unrotate([shift[0] / self.zoom, shift[1] / self.zoom]);
        self.center = [self.center[0] + v[0], self.center[1] + v[1]];
    }

    /// Keeps a recoverable part of the picture on the stage: at least 96 stage points of its
    /// bounding box on each axis (or the whole picture, or the whole stage, when those are
    /// smaller). The box turns with the view, so the limit moves continuously through 0 degrees
    /// and a tall portrait stage cannot push the picture off the top or bottom.
    pub fn keep_visible(&mut self, stage: [f32; 2], doc: [u32; 2]) {
        if stage[0] < 1.0 || stage[1] < 1.0 || self.zoom <= 0.0 {
            return;
        }
        // The unrounded transform: the whole-pixel rounding at angle 0 would make the limit jump.
        let (sin, cos) = self.angle.to_radians().sin_cos();
        let f = if self.flip { -1.0 } else { 1.0 };
        let m = [cos * f * self.zoom, -sin * self.zoom, sin * f * self.zoom, cos * self.zoom];
        let t = [stage[0] * 0.5 - (m[0] * self.center[0] + m[1] * self.center[1]), stage[1] * 0.5 - (m[2] * self.center[0] + m[3] * self.center[1])];
        let corners = Rect::new(0.0, 0.0, doc[0] as f32, doc[1] as f32)
            .corners()
            .map(|p| [m[0] * p[0] + m[1] * p[1] + t[0], m[2] * p[0] + m[3] * p[1] + t[1]]);
        let Some(b) = Rect::around(&corners) else { return };
        let mut shift = [0.0, 0.0];
        for k in 0..2 {
            let need = 96.0f32.min(stage[k]).min(if k == 0 { b.w } else { b.h });
            let (lo, hi) = if k == 0 { (b.x, b.right()) } else { (b.y, b.bottom()) };
            if hi < need {
                shift[k] = need - hi;
            } else if lo > stage[k] - need {
                shift[k] = stage[k] - need - lo;
            }
        }
        if shift != [0.0, 0.0] {
            // Moving the picture by `shift` on the stage moves the center the other way.
            let v = self.unrotate([shift[0] / self.zoom, shift[1] / self.zoom]);
            self.center = [self.center[0] - v[0], self.center[1] - v[1]];
        }
    }

    pub fn zoom_label(&self) -> String {
        let p = self.zoom * 100.0;
        if p >= 9.95 || (p - p.round()).abs() < 0.005 { format!("{:.0}%", p) } else { format!("{p:.1}%") }
    }
}

/// An angle in degrees brought into (-180, 180].
pub fn normalize_angle(angle: f32) -> f32 {
    let a = angle.rem_euclid(360.0);
    if a > 180.0 { a - 360.0 } else { a }
}

/// The transform from document positions to stage positions: a 2 × 2 matrix and an offset.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewXform {
    pub zoom: f32,
    pub m: [f32; 4],
    pub t: [f32; 2],
    /// No rotation and no mirror. The picture is a rectangle on the stage.
    pub straight: bool,
}

impl ViewXform {
    pub fn to_stage(&self, p: [f32; 2]) -> [f32; 2] {
        [self.m[0] * p[0] + self.m[1] * p[1] + self.t[0], self.m[2] * p[0] + self.m[3] * p[1] + self.t[1]]
    }

    pub fn to_doc(&self, p: [f32; 2]) -> [f32; 2] {
        let det = self.m[0] * self.m[3] - self.m[1] * self.m[2];
        let (x, y) = (p[0] - self.t[0], p[1] - self.t[1]);
        [(self.m[3] * x - self.m[1] * y) / det, (self.m[0] * y - self.m[2] * x) / det]
    }

    /// The four corners of a document rectangle on the stage.
    pub fn quad(&self, r: Rect) -> [[f32; 2]; 4] {
        r.corners().map(|p| self.to_stage(p))
    }

    /// The part of the document that a stage of this size shows, as whole pixels `[x0, y0, x1, y1]`.
    pub fn visible(&self, stage: [f32; 2], doc: [u32; 2]) -> Option<[i32; 4]> {
        let corners = Rect::new(0.0, 0.0, stage[0], stage[1]).corners().map(|p| self.to_doc(p));
        let b = Rect::around(&corners)?;
        let b = b.intersect(&Rect::new(0.0, 0.0, doc[0] as f32, doc[1] as f32))?;
        let r = [b.x.floor() as i32, b.y.floor() as i32, b.right().ceil() as i32, b.bottom().ceil() as i32];
        (r[2] > r[0] && r[3] > r[1]).then_some([r[0], r[1], r[2].min(doc[0] as i32), r[3].min(doc[1] as i32)])
    }
}

/// The distance from `p` to the line from `a` to `b`.
pub fn distance_to_segment(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len2 = dx * dx + dy * dy;
    let t = if len2 <= f32::EPSILON { 0.0 } else { (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0) };
    distance(p, [a[0] + dx * t, a[1] + dy * t])
}

pub fn distance(a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

#[cfg(test)]
mod tests {
    use super::*;

    const STAGE: [f32; 2] = [1068.0, 764.0];

    fn near(a: [f32; 2], b: [f32; 2]) {
        assert!(distance(a, b) < 0.02, "{a:?} {b:?}");
    }

    #[test]
    fn the_transform_and_its_inverse_agree() {
        for (angle, flip) in [(0.0, false), (0.0, true), (30.0, false), (-75.0, true)] {
            let v = DocView { zoom: 1.7, center: [300.0, 200.0], angle, flip, fit: Fit::Free };
            let x = v.xform(STAGE);
            for p in [[0.0, 0.0], [512.5, 20.25], [960.0, 600.0]] {
                near(x.to_doc(x.to_stage(p)), p);
            }
            near(x.to_stage(v.center), if angle == 0.0 { x.to_stage(v.center) } else { [534.0, 382.0] });
        }
    }

    #[test]
    fn a_rotation_is_clockwise_and_a_mirror_changes_left_and_right() {
        let v = DocView { zoom: 1.0, center: [0.0, 0.0], angle: 90.0, flip: false, fit: Fit::Free };
        near(v.xform([0.0, 0.0]).to_stage([10.0, 0.0]), [0.0, 10.0]);
        let v = DocView { flip: true, angle: 0.0, ..v };
        near(v.xform([0.0, 0.0]).to_stage([10.0, 3.0]), [-10.0, 3.0]);
    }

    #[test]
    fn zoom_keeps_the_position_under_the_pointer() {
        for (angle, flip) in [(0.0, false), (40.0, true)] {
            let mut v = DocView { zoom: 1.0, center: [480.0, 300.0], angle, flip, fit: Fit::Free };
            let anchor = [200.0, 150.0];
            let before = v.xform(STAGE).to_doc(anchor);
            for z in [2.0, 0.37, 8.0] {
                v.zoom_at(z, anchor, STAGE);
                let after = v.xform(STAGE).to_doc(anchor);
                assert!(distance(before, after) < 1.5, "{before:?} {after:?}");
            }
        }
    }

    #[test]
    fn fit_shows_the_complete_picture_inside_the_margins() {
        for doc in [[960, 600], [6000, 4000], [40, 40], [300, 9000]] {
            for angle in [0.0, 25.0] {
                let mut v = DocView { fit: Fit::Screen, angle, ..DocView::default() };
                v.update_fit(STAGE, doc);
                let q = v.xform(STAGE).quad(Rect::new(0.0, 0.0, doc[0] as f32, doc[1] as f32));
                let b = Rect::around(&q).unwrap();
                assert!(b.x >= 30.0 && b.right() <= STAGE[0] - 30.0, "{doc:?} {b:?}");
                assert!(b.y >= 20.0 && b.bottom() <= STAGE[1] - 60.0, "{doc:?} {b:?}");
            }
        }
        let mut small = DocView::default();
        small.update_fit(STAGE, [40, 40]);
        assert_eq!(small.zoom, 1.0, "a small picture opens at 100 %");
    }

    #[test]
    fn zoom_steps_go_up_and_down_and_stop_at_the_limits() {
        assert_eq!(DocView::next_step(1.0, true), 2.0);
        assert_eq!(DocView::next_step(1.0, false), 0.6667);
        assert_eq!(DocView::next_step(0.8, true), 1.0);
        assert_eq!(DocView::next_step(MAX_ZOOM, true), MAX_ZOOM);
        assert_eq!(DocView::next_step(MIN_ZOOM, false), MIN_ZOOM);
    }

    #[test]
    fn a_part_of_the_picture_stays_visible() {
        let mut v = DocView { zoom: 1.0, center: [480.0, 300.0], fit: Fit::Free, ..DocView::default() };
        v.pan_by([1e6, -1e6], STAGE, [960, 600]);
        assert!(v.xform(STAGE).visible(STAGE, [960, 600]).is_some());
    }

    #[test]
    fn the_visible_part_is_limited_to_the_document() {
        let v = DocView { zoom: 4.0, center: [0.0, 0.0], fit: Fit::Free, ..DocView::default() };
        assert_eq!(v.xform([400.0, 200.0]).visible([400.0, 200.0], [960, 600]), Some([0, 0, 50, 25]));
        let far = DocView { center: [-5000.0, 0.0], ..v };
        assert_eq!(far.xform([400.0, 200.0]).visible([400.0, 200.0], [960, 600]), None);
    }

    #[test]
    fn a_turned_and_mirrored_view_moves_with_the_pointer() {
        let mut v = DocView { zoom: 1.5, center: [480.0, 300.0], angle: 30.0, flip: true, fit: Fit::Screen };
        let p = [500.0, 280.0];
        let before = v.xform(STAGE).to_stage(p);
        v.pan_by([40.0, -25.0], STAGE, [960, 600]);
        near(v.xform(STAGE).to_stage(p), [before[0] + 40.0, before[1] - 25.0]);
        assert_eq!(v.fit, Fit::Free);
    }

    #[test]
    fn a_quarter_turn_with_a_mirror_keeps_lengths_and_exchanges_the_sides() {
        let x = DocView { zoom: 2.0, center: [480.0, 300.0], angle: 90.0, flip: true, fit: Fit::Free }.xform(STAGE);
        assert!(!x.straight);
        let (a, b) = (x.to_stage([100.0, 50.0]), x.to_stage([103.0, 54.0]));
        assert!((distance(a, b) - 10.0).abs() < 0.01);
        // The stage shows 534 x 382 document pixels, and the turn exchanges the two sides.
        let part = x.visible(STAGE, [960, 600]).expect("the picture is visible");
        for (is, wanted) in part.into_iter().zip([289, 33, 671, 567]) {
            assert!((is - wanted).abs() <= 1, "{part:?}");
        }
    }

    #[test]
    fn only_the_fit_modes_follow_the_size_of_the_stage() {
        let doc = [4000, 3000];
        for (fit, follows) in [(Fit::Free, false), (Fit::Open, true), (Fit::Screen, true)] {
            let mut v = DocView { zoom: 0.25, center: [2000.0, 1500.0], fit, ..DocView::default() };
            v.update_fit(STAGE, doc);
            let large = v.zoom;
            v.update_fit([534.0, 382.0], doc);
            assert_eq!(v.zoom < large, follows, "{fit:?}");
        }
        let zoom = |fit: Fit| {
            let mut v = DocView { fit, ..DocView::default() };
            v.update_fit(STAGE, [100, 100]);
            v.zoom
        };
        assert!(zoom(Fit::Open) == 1.0 && zoom(Fit::Screen) > 1.0);
        // A stage without a size, for example during the start, changes nothing.
        let mut v = DocView::default();
        v.update_fit([0.0, 0.0], doc);
        assert_eq!(v, DocView::default());
    }

    #[test]
    fn a_twist_turns_the_view_counterclockwise_around_the_fingers() {
        // Rune reports a twist counterclockwise; the view angle is clockwise.
        let doc = [960, 600];
        for flip in [false, true] {
            let mut v = DocView { zoom: 1.0, center: [480.0, 300.0], angle: 10.0, flip, fit: Fit::Free };
            let anchor = [300.0, 200.0];
            let under = v.xform(STAGE).to_doc(anchor);
            v.rotate_at(25.0, anchor, STAGE, doc);
            assert_eq!(v.angle, -15.0, "flip {flip}");
            near(v.xform(STAGE).to_doc(anchor), under);
            v.rotate_at(-25.0, anchor, STAGE, doc);
            assert_eq!(v.angle, 10.0);
            near(v.xform(STAGE).to_doc(anchor), under);
        }
        // The angle wraps instead of growing without end.
        let mut v = DocView { zoom: 1.0, center: [480.0, 300.0], angle: 175.0, fit: Fit::Free, ..DocView::default() };
        v.rotate_at(-20.0, [534.0, 382.0], STAGE, doc);
        assert_eq!(v.angle, -165.0);
    }

    #[test]
    fn at_least_96_points_stay_visible_on_a_tall_stage_and_turned() {
        // A portrait phone stage: much taller than wide.
        let stage = [700.0, 1500.0];
        let doc = [960, 600];
        for angle in [0.0, 1.0, -1.0, 30.0, 90.0, 179.0] {
            for d in [[1e6, 0.0], [-1e6, 0.0], [0.0, 1e6], [0.0, -1e6], [1e6, 1e6]] {
                let mut v = DocView { zoom: 0.7, center: [480.0, 300.0], angle, fit: Fit::Free, ..DocView::default() };
                v.pan_by(d, stage, doc);
                let q = v.xform(stage).quad(Rect::new(0.0, 0.0, 960.0, 600.0));
                let b = Rect::around(&q).unwrap();
                let seen = b.intersect(&Rect::new(0.0, 0.0, stage[0], stage[1])).expect("a part is visible");
                assert!(seen.w >= 95.0 && seen.h >= 95.0, "angle {angle} d {d:?}: {seen:?}");
            }
        }
        // The limit is continuous through 0 degrees: a small turn moves the resting place a little.
        let resting = |angle: f32| {
            let mut v = DocView { zoom: 0.7, center: [480.0, 300.0], angle, fit: Fit::Free, ..DocView::default() };
            v.pan_by([1e6, 1e6], stage, doc);
            v.center
        };
        assert!(distance(resting(0.0), resting(0.5)) < 20.0, "{:?} {:?}", resting(0.0), resting(0.5));
        // A picture smaller than 96 points stays whole instead of being pushed around.
        let mut v = DocView { zoom: 0.05, center: [480.0, 300.0], fit: Fit::Free, ..DocView::default() };
        v.pan_by([1e6, 0.0], stage, doc);
        let b = Rect::around(&v.xform(stage).quad(Rect::new(0.0, 0.0, 960.0, 600.0))).unwrap();
        assert!(b.right() >= 47.0 && b.x < stage[0], "{b:?}");
    }

    #[test]
    fn the_home_snap_settles_angle_zoom_and_center() {
        let doc = [960, 600];
        let mut home = DocView { fit: Fit::Screen, ..DocView::default() };
        home.update_fit(STAGE, doc);
        // Near home on every axis: all three stick and the view is Fit Screen again.
        let mut v = DocView {
            zoom: home.zoom * 1.03,
            center: [home.center[0] + 20.0 / home.zoom, home.center[1] - 25.0 / home.zoom],
            angle: 3.0,
            fit: Fit::Free,
            ..DocView::default()
        };
        assert!(!v.is_home(STAGE, doc));
        v.settle_home(STAGE, doc);
        assert_eq!((v.angle, v.fit), (0.0, Fit::Screen));
        assert!((v.zoom - home.zoom).abs() < 1e-6 && distance(v.center, home.center) < 0.01, "{v:?} {home:?}");
        assert!(v.is_home(STAGE, doc));
        // A quarter turn is home too, at the turned fit.
        let mut turned = DocView { fit: Fit::Screen, angle: 90.0, ..DocView::default() };
        turned.update_fit(STAGE, doc);
        let mut v = DocView { angle: 87.0, zoom: turned.zoom * 1.02, fit: Fit::Free, ..turned };
        v.settle_home(STAGE, doc);
        assert_eq!((v.angle, v.fit), (90.0, Fit::Screen));
        // The center sticks on one axis only when the other is far.
        let mut v = DocView { center: [home.center[0] + 10.0 / home.zoom, home.center[1] + 300.0], fit: Fit::Free, ..home };
        v.settle_home(STAGE, doc);
        assert!((v.center[0] - home.center[0]).abs() < 0.01 && (v.center[1] - home.center[1] - 300.0).abs() < 0.01, "{v:?}");
        assert_eq!(v.fit, Fit::Free);
        // The zoom sticks to 100 % near it, and stays free.
        let mut v = DocView { zoom: 0.97, center: [100.0, 100.0], fit: Fit::Free, ..DocView::default() };
        v.settle_home(STAGE, doc);
        assert_eq!((v.zoom, v.fit), (1.0, Fit::Free));
        // Far from everything, nothing sticks.
        let mut v = DocView { zoom: 2.0, center: [100.0, 100.0], angle: 20.0, fit: Fit::Free, ..DocView::default() };
        v.settle_home(STAGE, doc);
        assert_eq!((v.zoom, v.center, v.angle), (2.0, [100.0, 100.0], 20.0));
    }

    #[test]
    fn a_stage_resize_keeps_the_picture_in_its_place() {
        let doc = [960, 600];
        for angle in [0.0, 30.0] {
            let mut v = DocView { zoom: 1.3, center: [400.0, 250.0], angle, fit: Fit::Free, ..DocView::default() };
            let p = [480.0, 300.0];
            let before = v.xform(STAGE).to_stage(p);
            // The stage grows by [120, -80] and its origin moves by [40, 10].
            let (origin, growth) = ([40.0, 10.0], [120.0, -80.0]);
            v.stage_shifted([origin[0] + growth[0] * 0.5, origin[1] + growth[1] * 0.5]);
            let after = v.xform([STAGE[0] + growth[0], STAGE[1] + growth[1]]).to_stage(p);
            // In window points (stage position plus origin) the picture did not move.
            near([after[0] + origin[0], after[1] + origin[1]], before);
            let _ = doc;
        }
        // A fit mode recenters by itself and ignores the shift.
        let mut v = DocView { fit: Fit::Screen, ..DocView::default() };
        v.stage_shifted([100.0, 50.0]);
        assert_eq!(v.center, [0.0, 0.0]);
    }
}
