//! Embedded TrueType Type Layer rasterizer powered by `fontdue` and SIL OFL fonts
//! (Inter Regular / Medium / SemiBold + JetBrains Mono Regular + Vazirmatn
//! Regular / Medium / SemiBold for Arabic/Persian script).
//!
//! The canvas itself is drawn by the typography engine
//! (`studio5::typography`), which does full OpenType shaping and bidi. This
//! simpler rasterizer serves previews, watermarks and other one-shot text,
//! so it still has to do three things itself or Persian text breaks there:
//! fall back to Vazirmatn for characters the chosen font does not have
//! (Inter and JetBrains Mono have no Arabic glyphs, which used to draw
//! `.notdef` tofu boxes), pick the joined initial/medial/final forms of
//! Arabic letters (including the lam-alef ligature), and draw right-to-left
//! runs in visual order.

use std::sync::OnceLock;

use fontdue::{Font, FontSettings};

use crate::rt_core::color::Rgba8;
use crate::rt_core::raster::Surface;

const INTER_REGULAR: &[u8] = include_bytes!("../../assets/fonts/Inter-Regular.ttf");
const INTER_MEDIUM: &[u8] = include_bytes!("../../assets/fonts/Inter-Medium.ttf");
const INTER_SEMIBOLD: &[u8] = include_bytes!("../../assets/fonts/Inter-SemiBold.ttf");
const JETBRAINS_MONO: &[u8] = include_bytes!("../../assets/fonts/JetBrainsMono-Regular.ttf");
// Vazirmatn (https://github.com/rastikerdar/vazirmatn), SIL OFL 1.1, see
// assets/fonts/OFL-Vazirmatn.txt. It covers Arabic/Persian/Urdu letters,
// Persian digits and the presentation forms used below.
const VAZIRMATN_REGULAR: &[u8] = include_bytes!("../../assets/fonts/Vazirmatn-Regular.ttf");
const VAZIRMATN_MEDIUM: &[u8] = include_bytes!("../../assets/fonts/Vazirmatn-Medium.ttf");
const VAZIRMATN_SEMIBOLD: &[u8] = include_bytes!("../../assets/fonts/Vazirmatn-SemiBold.ttf");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TypeFont {
    InterRegular,
    InterMedium,
    InterSemiBold,
    JetBrainsMono,
    VazirmatnRegular,
    VazirmatnMedium,
    VazirmatnSemiBold,
}

impl TypeFont {
    /// Every bundled font, in the order the font lists show them.
    pub const ALL: [TypeFont; 7] = [
        TypeFont::InterRegular,
        TypeFont::InterMedium,
        TypeFont::InterSemiBold,
        TypeFont::JetBrainsMono,
        TypeFont::VazirmatnRegular,
        TypeFont::VazirmatnMedium,
        TypeFont::VazirmatnSemiBold,
    ];

    pub fn label(self) -> &'static str {
        match self {
            TypeFont::InterRegular => "Inter Regular",
            TypeFont::InterMedium => "Inter Medium",
            TypeFont::InterSemiBold => "Inter SemiBold",
            TypeFont::JetBrainsMono => "JetBrains Mono",
            TypeFont::VazirmatnRegular => "Vazirmatn Regular",
            TypeFont::VazirmatnMedium => "Vazirmatn Medium",
            TypeFont::VazirmatnSemiBold => "Vazirmatn SemiBold",
        }
    }

    pub fn from_key(k: &str) -> Self {
        match k {
            "medium" | "Inter Medium" => TypeFont::InterMedium,
            "semibold" | "bold" | "Inter SemiBold" => TypeFont::InterSemiBold,
            "mono" | "JetBrains Mono" => TypeFont::JetBrainsMono,
            "vazirmatn-medium" | "Vazirmatn Medium" => TypeFont::VazirmatnMedium,
            "vazirmatn-semibold" | "Vazirmatn SemiBold" | "Vazirmatn Semi Bold" => TypeFont::VazirmatnSemiBold,
            "vazirmatn" | "Vazirmatn" | "Vazirmatn Regular" => TypeFont::VazirmatnRegular,
            _ => TypeFont::InterRegular,
        }
    }

    pub fn font_bytes(self) -> &'static [u8] {
        match self {
            TypeFont::InterRegular => INTER_REGULAR,
            TypeFont::InterMedium => INTER_MEDIUM,
            TypeFont::InterSemiBold => INTER_SEMIBOLD,
            TypeFont::JetBrainsMono => JETBRAINS_MONO,
            TypeFont::VazirmatnRegular => VAZIRMATN_REGULAR,
            TypeFont::VazirmatnMedium => VAZIRMATN_MEDIUM,
            TypeFont::VazirmatnSemiBold => VAZIRMATN_SEMIBOLD,
        }
    }

    /// The weight of the face, for matching a fallback face to it.
    pub fn weight(self) -> u16 {
        match self {
            TypeFont::InterRegular | TypeFont::JetBrainsMono | TypeFont::VazirmatnRegular => 400,
            TypeFont::InterMedium | TypeFont::VazirmatnMedium => 500,
            TypeFont::InterSemiBold | TypeFont::VazirmatnSemiBold => 600,
        }
    }

    /// The Vazirmatn face of the same weight: the fallback for characters
    /// (above all Arabic/Persian) that this font does not have.
    pub fn arabic_fallback(self) -> TypeFont {
        match self.weight() {
            500 => TypeFont::VazirmatnMedium,
            600 => TypeFont::VazirmatnSemiBold,
            _ => TypeFont::VazirmatnRegular,
        }
    }

    pub fn is_vazirmatn(self) -> bool {
        matches!(self, TypeFont::VazirmatnRegular | TypeFont::VazirmatnMedium | TypeFont::VazirmatnSemiBold)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug)]
pub struct TypeLayerSpec {
    pub text: String,
    pub font: TypeFont,
    pub size_px: f32,
    pub color: Rgba8,
    pub x: i32,
    pub y: i32,
    pub line_height: f32,
    pub tracking: f32,
    pub align: TextAlign,
}

impl Default for TypeLayerSpec {
    fn default() -> Self {
        Self {
            text: "Type here".into(),
            font: TypeFont::InterSemiBold,
            size_px: 48.0,
            color: Rgba8::white(),
            x: 80,
            y: 80,
            line_height: 1.2,
            tracking: 0.0,
            align: TextAlign::Left,
        }
    }
}

fn load_font(id: TypeFont) -> &'static Font {
    static F_REG: OnceLock<Font> = OnceLock::new();
    static F_MED: OnceLock<Font> = OnceLock::new();
    static F_SEMI: OnceLock<Font> = OnceLock::new();
    static F_MONO: OnceLock<Font> = OnceLock::new();
    static F_VAZ_REG: OnceLock<Font> = OnceLock::new();
    static F_VAZ_MED: OnceLock<Font> = OnceLock::new();
    static F_VAZ_SEMI: OnceLock<Font> = OnceLock::new();
    let settings = FontSettings::default();
    match id {
        TypeFont::InterRegular => F_REG.get_or_init(|| Font::from_bytes(INTER_REGULAR, settings).expect("Inter Regular")),
        TypeFont::InterMedium => F_MED.get_or_init(|| Font::from_bytes(INTER_MEDIUM, settings).expect("Inter Medium")),
        TypeFont::InterSemiBold => F_SEMI.get_or_init(|| Font::from_bytes(INTER_SEMIBOLD, settings).expect("Inter SemiBold")),
        TypeFont::JetBrainsMono => F_MONO.get_or_init(|| Font::from_bytes(JETBRAINS_MONO, settings).expect("JetBrains Mono")),
        TypeFont::VazirmatnRegular => F_VAZ_REG.get_or_init(|| Font::from_bytes(VAZIRMATN_REGULAR, settings).expect("Vazirmatn Regular")),
        TypeFont::VazirmatnMedium => F_VAZ_MED.get_or_init(|| Font::from_bytes(VAZIRMATN_MEDIUM, settings).expect("Vazirmatn Medium")),
        TypeFont::VazirmatnSemiBold => F_VAZ_SEMI.get_or_init(|| Font::from_bytes(VAZIRMATN_SEMIBOLD, settings).expect("Vazirmatn SemiBold")),
    }
}

/// Whether the font has a real glyph for the character (not `.notdef`).
fn covers(font: TypeFont, c: char) -> bool {
    load_font(font).lookup_glyph_index(c) != 0
}

/// The font a character is drawn with: the chosen font when it has the
/// glyph, otherwise the Vazirmatn face of the same weight when that has it.
/// Only a character no bundled font has keeps the chosen font's `.notdef`.
fn font_for(primary: TypeFont, c: char) -> TypeFont {
    if covers(primary, c) {
        return primary;
    }
    let fallback = primary.arabic_fallback();
    if fallback != primary && covers(fallback, c) { fallback } else { primary }
}

// ---------------------------------------------------------------------------------------------
// Arabic joining forms
//
// (letter, final, initial, medial) presentation-form characters; '\0' means
// the letter has no such form. The isolated form is the letter itself, as in
// Vazirmatn, which has no `isol` feature. The table is the `fina`/`init`/
// `medi` substitution data of Vazirmatn itself, read out of its GSUB table,
// so every form named here is a glyph the bundled font really has. A letter
// with initial/medial forms joins on both sides (dual-joining); a letter
// with only a final form joins to the previous letter only (right-joining).

#[rustfmt::skip]
const ARABIC_FORMS: &[(char, char, char, char)] = &[
    ('\u{622}', '\u{FE82}', '\0', '\0'),
    ('\u{623}', '\u{FE84}', '\0', '\0'),
    ('\u{624}', '\u{FE86}', '\0', '\0'),
    ('\u{625}', '\u{FE88}', '\0', '\0'),
    ('\u{626}', '\u{FE8A}', '\u{FE8B}', '\u{FE8C}'),
    ('\u{627}', '\u{FE8E}', '\0', '\0'),
    ('\u{628}', '\u{FE90}', '\u{FE91}', '\u{FE92}'),
    ('\u{629}', '\u{FE94}', '\0', '\0'),
    ('\u{62A}', '\u{FE96}', '\u{FE97}', '\u{FE98}'),
    ('\u{62B}', '\u{FE9A}', '\u{FE9B}', '\u{FE9C}'),
    ('\u{62C}', '\u{FE9E}', '\u{FE9F}', '\u{FEA0}'),
    ('\u{62D}', '\u{FEA2}', '\u{FEA3}', '\u{FEA4}'),
    ('\u{62E}', '\u{FEA6}', '\u{FEA7}', '\u{FEA8}'),
    ('\u{62F}', '\u{FEAA}', '\0', '\0'),
    ('\u{630}', '\u{FEAC}', '\0', '\0'),
    ('\u{631}', '\u{FEAE}', '\0', '\0'),
    ('\u{632}', '\u{FEB0}', '\0', '\0'),
    ('\u{633}', '\u{FEB2}', '\u{FEB3}', '\u{FEB4}'),
    ('\u{634}', '\u{FEB6}', '\u{FEB7}', '\u{FEB8}'),
    ('\u{635}', '\u{FEBA}', '\u{FEBB}', '\u{FEBC}'),
    ('\u{636}', '\u{FEBE}', '\u{FEBF}', '\u{FEC0}'),
    ('\u{637}', '\u{FEC2}', '\u{FEC3}', '\u{FEC4}'),
    ('\u{638}', '\u{FEC6}', '\u{FEC7}', '\u{FEC8}'),
    ('\u{639}', '\u{FECA}', '\u{FECB}', '\u{FECC}'),
    ('\u{63A}', '\u{FECE}', '\u{FECF}', '\u{FED0}'),
    ('\u{641}', '\u{FED2}', '\u{FED3}', '\u{FED4}'),
    ('\u{642}', '\u{FED6}', '\u{FED7}', '\u{FED8}'),
    ('\u{643}', '\u{FEDA}', '\u{FEDB}', '\u{FEDC}'),
    ('\u{644}', '\u{FEDE}', '\u{FEDF}', '\u{FEE0}'),
    ('\u{645}', '\u{FEE2}', '\u{FEE3}', '\u{FEE4}'),
    ('\u{646}', '\u{FEE6}', '\u{FEE7}', '\u{FEE8}'),
    ('\u{647}', '\u{FEEA}', '\u{FEEB}', '\u{FEEC}'),
    ('\u{648}', '\u{FEEE}', '\0', '\0'),
    ('\u{649}', '\u{FEF0}', '\u{FBE8}', '\u{FBE9}'),
    ('\u{64A}', '\u{FEF2}', '\u{FEF3}', '\u{FEF4}'),
    ('\u{671}', '\u{FB51}', '\0', '\0'),
    ('\u{679}', '\u{FB67}', '\u{FB68}', '\u{FB69}'),
    ('\u{67E}', '\u{FB57}', '\u{FB58}', '\u{FB59}'),
    ('\u{686}', '\u{FB7B}', '\u{FB7C}', '\u{FB7D}'),
    ('\u{688}', '\u{FB89}', '\0', '\0'),
    ('\u{691}', '\u{FB8D}', '\0', '\0'),
    ('\u{698}', '\u{FB8B}', '\0', '\0'),
    ('\u{6A4}', '\u{FB6B}', '\u{FB6C}', '\u{FB6D}'),
    ('\u{6A9}', '\u{FB8F}', '\u{FB90}', '\u{FB91}'),
    ('\u{6AD}', '\u{FBD4}', '\u{FBD5}', '\u{FBD6}'),
    ('\u{6AF}', '\u{FB93}', '\u{FB94}', '\u{FB95}'),
    ('\u{6BA}', '\u{FB9F}', '\0', '\0'),
    ('\u{6BD}', '\0', '\0', '\0'),
    ('\u{6BE}', '\u{FBAB}', '\u{FBAC}', '\u{FBAD}'),
    ('\u{6C0}', '\u{FBA5}', '\0', '\0'),
    ('\u{6C1}', '\u{FBA7}', '\u{FBA8}', '\u{FBA9}'),
    ('\u{6C6}', '\u{FBDA}', '\0', '\0'),
    ('\u{6C7}', '\u{FBD8}', '\0', '\0'),
    ('\u{6C8}', '\u{FBDC}', '\0', '\0'),
    ('\u{6C9}', '\u{FBE3}', '\0', '\0'),
    ('\u{6CB}', '\u{FBDF}', '\0', '\0'),
    ('\u{6CC}', '\u{FBFD}', '\u{FBFE}', '\u{FBFF}'),
    ('\u{6D2}', '\u{FBAF}', '\0', '\0'),
    ('\u{6D3}', '\u{FBB1}', '\0', '\0'),
];

fn arabic_forms(c: char) -> Option<(char, char, char)> {
    ARABIC_FORMS.iter().find(|e| e.0 == c).map(|e| (e.1, e.2, e.3))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Joining {
    /// Joins to the letter before and the letter after.
    Dual,
    /// Joins to the letter before only (alef, dal, reh, waw, ...).
    Right,
    /// Forces a join on both sides (tatweel, ZWJ).
    Causing,
    /// A mark: joining looks through it.
    Transparent,
    None,
}

fn joining(c: char) -> Joining {
    match c {
        '\u{640}' | '\u{200D}' => return Joining::Causing,
        '\u{200C}' => return Joining::None,
        // Arabic vowel signs and other marks.
        '\u{610}'..='\u{61A}' | '\u{64B}'..='\u{65F}' | '\u{670}' | '\u{6D6}'..='\u{6DC}' | '\u{6DF}'..='\u{6E4}'
        | '\u{6E7}'..='\u{6E8}' | '\u{6EA}'..='\u{6ED}' => return Joining::Transparent,
        _ => {}
    }
    match arabic_forms(c) {
        Some((_, init, _)) if init != '\0' => Joining::Dual,
        Some((fina, _, _)) if fina != '\0' => Joining::Right,
        _ => Joining::None,
    }
}

/// The lam-alef ligature character for a lam joined to an alef variant.
/// `joined_before` is whether the lam itself joins to the previous letter,
/// which picks the final form of the ligature over the isolated one.
fn lam_alef(alef: char, joined_before: bool) -> Option<char> {
    Some(match (alef, joined_before) {
        ('\u{622}', false) => '\u{FEF5}',
        ('\u{622}', true) => '\u{FEF6}',
        ('\u{623}', false) => '\u{FEF7}',
        ('\u{623}', true) => '\u{FEF8}',
        ('\u{625}', false) => '\u{FEF9}',
        ('\u{625}', true) => '\u{FEFA}',
        ('\u{627}', false) => '\u{FEFB}',
        ('\u{627}', true) => '\u{FEFC}',
        _ => return None,
    })
}

// ---------------------------------------------------------------------------------------------
// One shaped line: glyphs in visual (drawing) order.

/// One glyph to draw. `start..end` is its range in the line, in characters,
/// so a caret position can be mapped to a place on the line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShapedGlyph {
    /// The character to draw; '\0' draws nothing and takes no room (ZWNJ,
    /// ZWJ and control characters).
    pub ch: char,
    pub font: TypeFont,
    pub start: usize,
    pub end: usize,
    /// The glyph belongs to a right-to-left run: its logical start is its
    /// right edge.
    pub rtl: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Dir {
    Ltr,
    Rtl,
    Neutral,
}

fn direction(c: char) -> Dir {
    match c {
        // Arabic, Arabic Supplement/Extended, presentation forms, Hebrew.
        '\u{590}'..='\u{5FF}' | '\u{600}'..='\u{6FF}' | '\u{750}'..='\u{77F}' | '\u{8A0}'..='\u{8FF}'
        | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFF}' => {
            // Arabic-Indic and Persian digits read left to right inside
            // their own run, like European digits.
            if ('\u{660}'..='\u{669}').contains(&c) || ('\u{6F0}'..='\u{6F9}').contains(&c) {
                Dir::Ltr
            } else if c.is_alphabetic() || joining(c) == Joining::Transparent {
                Dir::Rtl
            } else {
                Dir::Neutral
            }
        }
        c if c.is_alphanumeric() => Dir::Ltr,
        _ => Dir::Neutral,
    }
}

/// Shapes one line: Arabic joining forms and lam-alef ligatures, font
/// fallback per character, and right-to-left runs in visual order. This is
/// the simplified bidi the one-shot rasterizer needs (strong runs, neutrals
/// as their own runs, run order reversed in a right-to-left line); the
/// canvas typography engine does the full UAX #9 algorithm.
pub fn shape_line(primary: TypeFont, line: &str) -> Vec<ShapedGlyph> {
    let chars: Vec<char> = line.chars().collect();
    let n = chars.len();
    // Whether each letter joins to the previous / next letter. Marks are
    // transparent: the join is decided by the letters around them.
    let mut joins_prev = vec![false; n];
    let mut joins_next = vec![false; n];
    let mut last: Option<usize> = None;
    for i in 0..n {
        let kind = joining(chars[i]);
        if kind == Joining::Transparent {
            continue;
        }
        if let Some(p) = last {
            let joined = matches!(joining(chars[p]), Joining::Dual | Joining::Causing)
                && matches!(kind, Joining::Dual | Joining::Right | Joining::Causing);
            joins_next[p] = joined;
            joins_prev[i] = joined;
        }
        last = Some(i);
    }
    // Logical-order glyphs with their direction.
    let mut logical: Vec<(ShapedGlyph, Dir)> = Vec::with_capacity(n);
    let mut i = 0;
    while i < n {
        let c = chars[i];
        // Lam-alef: one ligature glyph for the two letters.
        if c == '\u{644}' && joins_next[i] && i + 1 < n && let Some(lig) = lam_alef(chars[i + 1], joins_prev[i]) {
            logical.push((ShapedGlyph { ch: lig, font: font_for(primary, lig), start: i, end: i + 2, rtl: true }, Dir::Rtl));
            i += 2;
            continue;
        }
        let draw = if c.is_control() || c == '\u{200C}' || c == '\u{200D}' {
            '\0'
        } else if let Some((fina, init, medi)) = arabic_forms(c) {
            match (joins_prev[i], joins_next[i]) {
                (true, true) if medi != '\0' => medi,
                (true, _) if fina != '\0' => fina,
                (_, true) if init != '\0' => init,
                _ => c,
            }
        } else {
            c
        };
        let dir = direction(c);
        logical.push((ShapedGlyph { ch: draw, font: font_for(primary, draw), start: i, end: i + 1, rtl: dir == Dir::Rtl }, dir));
        i += 1;
    }
    // Visual order: runs of one direction; a right-to-left line (first
    // strong character is right-to-left) reverses the run order, and each
    // right-to-left run reverses its own glyphs.
    let base_rtl = logical.iter().map(|g| g.1).find(|d| *d != Dir::Neutral) == Some(Dir::Rtl);
    let mut runs: Vec<Vec<ShapedGlyph>> = Vec::new();
    let mut run_dir: Option<Dir> = None;
    for (glyph, dir) in logical {
        if run_dir != Some(dir) {
            runs.push(Vec::new());
            run_dir = Some(dir);
        }
        runs.last_mut().expect("a run").push(glyph);
    }
    if base_rtl {
        runs.reverse();
    }
    let mut out = Vec::with_capacity(n);
    for mut run in runs {
        if run.first().is_some_and(|g| g.rtl) {
            run.reverse();
        }
        out.extend(run);
    }
    out
}

fn glyph_advance(glyph: &ShapedGlyph, px: f32, tracking: f32) -> f32 {
    if glyph.ch == '\0' {
        return 0.0;
    }
    load_font(glyph.font).metrics(glyph.ch, px).advance_width + tracking
}

/// The width of one line as the rasterizer draws it, fallback fonts,
/// joining forms and all.
pub fn line_width(font: TypeFont, size_px: f32, tracking: f32, line: &str) -> f32 {
    // Not clamped like the rasterizer: the caret math that uses this must
    // stay proportional at the large sizes the type tool allows.
    let px = size_px.max(1.0);
    shape_line(font, line).iter().map(|g| glyph_advance(g, px, tracking)).sum()
}

/// The distance from the left edge of the line to the caret at character
/// position `caret` (0..=line length in characters). In a right-to-left
/// run the caret starts at the right edge and moves left as text is typed.
pub fn caret_offset(font: TypeFont, size_px: f32, tracking: f32, line: &str, caret: usize) -> f32 {
    let px = size_px.max(1.0);
    let glyphs = shape_line(font, line);
    let mut x = 0.0f32;
    let mut after: Option<f32> = None;
    for glyph in &glyphs {
        let w = glyph_advance(glyph, px, tracking);
        if caret == glyph.start {
            return if glyph.rtl { x + w } else { x };
        }
        if caret > glyph.start && caret < glyph.end {
            // Inside a ligature cluster: between its two edges.
            let part = (caret - glyph.start) as f32 / (glyph.end - glyph.start) as f32;
            return if glyph.rtl { x + w * (1.0 - part) } else { x + w * part };
        }
        if caret == glyph.end {
            after = Some(if glyph.rtl { x } else { x + w });
        }
        x += w;
    }
    after.unwrap_or(x)
}

/// Rasterizes a live `TypeLayerSpec` directly onto an RGBA8 `Surface` with anti-aliased glyphs.
pub fn rasterize_type_layer(surf: &mut Surface, spec: &TypeLayerSpec) {
    let px = spec.size_px.clamp(6.0, 400.0);
    let line_step = (px * spec.line_height.clamp(0.8, 3.0)).round();
    let shaped: Vec<Vec<ShapedGlyph>> = spec.text.split('\n').map(|line| shape_line(spec.font, line)).collect();
    let widths: Vec<f32> = shaped.iter().map(|glyphs| glyphs.iter().map(|g| glyph_advance(g, px, spec.tracking)).sum()).collect();
    // The baseline sits below the tallest font the text really uses, so a
    // Persian line in a Latin font is not clipped at the top.
    let mut ascent = load_font(spec.font).horizontal_line_metrics(px).map_or(px * 0.8, |lm| lm.ascent);
    for glyph in shaped.iter().flatten() {
        if let Some(lm) = load_font(glyph.font).horizontal_line_metrics(px) {
            ascent = ascent.max(lm.ascent);
        }
    }

    for (li, glyphs) in shaped.iter().enumerate() {
        let lw = widths[li];
        let mut cursor_x = match spec.align {
            TextAlign::Left => spec.x as f32,
            TextAlign::Center => spec.x as f32 - lw * 0.5,
            TextAlign::Right => spec.x as f32 - lw,
        };
        let baseline_y = spec.y as f32 + ascent + (li as f32) * line_step;
        for glyph in glyphs {
            if glyph.ch != '\0' {
                let (metrics, bitmap) = load_font(glyph.font).rasterize(glyph.ch, px);
                let gx = cursor_x.round() as i32 + metrics.xmin;
                let gy = baseline_y.round() as i32 - metrics.height as i32 - metrics.ymin;
                for by in 0..metrics.height {
                    let dy = gy + by as i32;
                    if dy < 0 || dy >= surf.h as i32 {
                        continue;
                    }
                    for bx in 0..metrics.width {
                        let dx = gx + bx as i32;
                        if dx < 0 || dx >= surf.w as i32 {
                            continue;
                        }
                        let cov = bitmap[by * metrics.width + bx];
                        if cov > 0 {
                            surf.blend_pixel_over(dx as u32, dy as u32, spec.color, cov);
                        }
                    }
                }
            }
            cursor_x += glyph_advance(glyph, px, spec.tracking);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drawn(font: TypeFont, line: &str) -> Vec<char> {
        shape_line(font, line).iter().map(|g| g.ch).collect()
    }

    #[test]
    fn persian_falls_back_to_vazirmatn_at_the_same_weight() {
        // Inter and JetBrains Mono have no Arabic glyphs at all.
        for font in [TypeFont::InterRegular, TypeFont::InterMedium, TypeFont::InterSemiBold, TypeFont::JetBrainsMono] {
            assert!(!covers(font, 'س'), "{font:?} unexpectedly covers Arabic");
        }
        let glyphs = shape_line(TypeFont::InterSemiBold, "سلام");
        assert!(glyphs.iter().all(|g| g.font == TypeFont::VazirmatnSemiBold), "{glyphs:?}");
        let glyphs = shape_line(TypeFont::InterRegular, "پچگژیک");
        assert!(glyphs.iter().all(|g| g.font == TypeFont::VazirmatnRegular), "{glyphs:?}");
        // Latin text keeps the chosen font, also inside a Persian line.
        let glyphs = shape_line(TypeFont::InterSemiBold, "سلام hello");
        assert!(glyphs.iter().filter(|g| g.ch.is_ascii_alphabetic()).all(|g| g.font == TypeFont::InterSemiBold));
    }

    #[test]
    fn salam_is_joined_and_drawn_right_to_left() {
        // س initial, ل+ا the final lam-alef ligature, م isolated (alef does
        // not join forward); drawn left to right that is م, لا, س.
        assert_eq!(drawn(TypeFont::InterSemiBold, "سلام"), vec!['م', '\u{FEFC}', '\u{FEB3}']);
        // The ligature alone, and a word whose letters all join.
        assert_eq!(drawn(TypeFont::VazirmatnRegular, "لا"), vec!['\u{FEFB}']);
        // کتاب: ک initial, ت medial, ا final, ب isolated, drawn reversed.
        assert_eq!(drawn(TypeFont::VazirmatnRegular, "کتاب"), vec!['ب', '\u{FE8E}', '\u{FE98}', '\u{FB90}']);
    }

    #[test]
    fn zwnj_breaks_the_join_and_takes_no_room() {
        // می‌خواهم: ی ends joined to م, then ZWNJ, then خ starts a new join.
        let glyphs = shape_line(TypeFont::InterRegular, "می\u{200C}خواهم");
        let chars: Vec<char> = glyphs.iter().map(|g| g.ch).collect();
        assert!(chars.contains(&'\u{FBFD}'), "final ی before ZWNJ: {chars:?}");
        assert!(chars.contains(&'\u{FEA7}'), "initial خ after ZWNJ: {chars:?}");
        assert!(glyphs.iter().any(|g| g.ch == '\0'), "ZWNJ draws nothing");
        assert!(line_width(TypeFont::InterRegular, 32.0, 0.0, "می\u{200C}خواهم") > 0.0);
    }

    #[test]
    fn the_caret_moves_left_through_persian_and_right_through_latin() {
        let w = line_width(TypeFont::InterSemiBold, 64.0, 0.0, "سلام");
        assert!(w > 40.0, "width {w}");
        assert_eq!(caret_offset(TypeFont::InterSemiBold, 64.0, 0.0, "سلام", 0), w);
        assert_eq!(caret_offset(TypeFont::InterSemiBold, 64.0, 0.0, "سلام", 4), 0.0);
        let mid = caret_offset(TypeFont::InterSemiBold, 64.0, 0.0, "سلام", 1);
        assert!(mid < w && mid > 0.0, "mid {mid} of {w}");
        let lw = line_width(TypeFont::InterSemiBold, 64.0, 0.0, "hello");
        assert_eq!(caret_offset(TypeFont::InterSemiBold, 64.0, 0.0, "hello", 0), 0.0);
        assert_eq!(caret_offset(TypeFont::InterSemiBold, 64.0, 0.0, "hello", 5), lw);
    }

    #[test]
    fn persian_renders_ink_not_tofu_boxes() {
        let spec = TypeLayerSpec { text: "سلام دنیا".into(), font: TypeFont::InterSemiBold, size_px: 64.0, x: 10, y: 10, ..Default::default() };
        let mut surf = Surface::new(500, 140, Rgba8::transparent());
        rasterize_type_layer(&mut surf, &spec);
        let ink = |x0: u32, x1: u32| -> usize {
            (0..surf.h).map(|y| (x0..x1).filter(|&x| surf.data[((y * surf.w + x) * 4 + 3) as usize] > 0).count()).sum()
        };
        let total = ink(0, 500);
        assert!(total > 1500, "ink pixels {total}");
        // Joined script has ink across the whole word, not four separated
        // hollow boxes: every horizontal third of the text box has ink.
        let w = line_width(spec.font, spec.size_px, 0.0, "سلام دنیا") as u32;
        for third in 0..3 {
            assert!(ink(10 + w * third / 3, 10 + w * (third + 1) / 3) > 100, "third {third} of width {w}");
        }
    }

    #[test]
    fn vazirmatn_keys_and_labels_round_trip() {
        for font in TypeFont::ALL {
            assert_eq!(TypeFont::from_key(font.label()), font, "{}", font.label());
        }
    }
}
