//! Which Android build this is.
//!
//! Two separate applications are built from this same source, so that they
//! install side by side and never update over each other:
//!
//! - **Photoshop Mobile** (`variant-mobile`): the desktop workspace with a
//!   phone-adjusted density and defaults.
//! - **Photoshop Mobile DD** (`variant-dd`): DD = Desktop Design. The full
//!   desktop layout, scaled down to fit the phone screen like a browser in
//!   desktop mode.
//!
//! Without either feature this is the desktop / web program and nothing here
//! changes its behaviour.

/// True in the Photoshop Mobile build.
pub const MOBILE: bool = cfg!(feature = "variant-mobile");
/// True in the Photoshop Mobile DD (Desktop Design) build.
pub const DESKTOP_DESIGN: bool = cfg!(feature = "variant-dd");
/// True in either Android variant build.
pub const ANDROID_VARIANT: bool = MOBILE || DESKTOP_DESIGN;

/// The application name the system shows.
pub const APP_NAME: &str = if MOBILE {
    "Photoshop Mobile"
} else if DESKTOP_DESIGN {
    "Photoshop Mobile DD"
} else {
    "RattleCraft"
};

/// The application id. The two variants differ, so Android treats them as
/// two applications and an update of one never replaces the other.
pub const APP_ID: &str = if MOBILE {
    "dev.rattlecraft.photoshop.mobile"
} else if DESKTOP_DESIGN {
    "dev.rattlecraft.photoshop.mobile.dd"
} else {
    "dev.rattlecraft.studio"
};

/// The layout width, in logical points, that the interface is designed for
/// on this phone. The UI zoom is chosen so the real screen maps to about
/// this many points across: smaller elements and more room than the raw
/// phone width, without making the desktop layout unreadable.
///
/// Mobile keeps controls larger; DD shows the whole desktop workspace.
pub fn target_layout_width(physical_w: f32, physical_h: f32) -> f32 {
    let portrait = physical_h >= physical_w;
    match (MOBILE, DESKTOP_DESIGN, portrait) {
        (true, _, true) => 780.0,
        (true, _, false) => 1180.0,
        (_, true, true) => 900.0,
        (_, true, false) => 1440.0,
        _ => physical_w,
    }
}

/// The UI zoom for a screen of this many physical points across.
/// `1.0` outside the Android variants.
pub fn ui_zoom(physical_w: f32, physical_h: f32) -> f32 {
    if !ANDROID_VARIANT || physical_w <= 0.0 {
        return 1.0;
    }
    (physical_w / target_layout_width(physical_w, physical_h)).clamp(0.30, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_maps_the_phone_to_the_target_width() {
        // A Galaxy A14 is about 360 x 780 points in portrait.
        if ANDROID_VARIANT {
            let k = ui_zoom(360.0, 780.0);
            let layout = 360.0 / k;
            assert!((layout - target_layout_width(360.0, 780.0)).abs() < 1.0, "{layout}");
            assert!(k < 1.0);
        } else {
            assert_eq!(ui_zoom(360.0, 780.0), 1.0);
        }
    }
}
