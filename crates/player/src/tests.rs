//! The page's player box as the screens take it (`Rect`), and the page it was
//! measured in (`View`).

use super::*;

/// The screens are placed only at a box they could have: finite, not
/// negative in size, and within `MAX_CSS` (lib.rs `Rect::sane`: "Whether
/// it's a box the screens can be placed at: finite, not negative in size,
/// and within `MAX_CSS`").
#[test]
fn only_boxes_a_screen_could_have_are_sane() {
    let rect = |x, y, width, height| Rect { x, y, width, height };
    assert!(rect(10.0, -20.0, 1280.0, 720.0).sane());
    assert!(!rect(0.0, 0.0, f64::NAN, 720.0).sane());
    assert!(!rect(0.0, 0.0, -1.0, 720.0).sane());
    assert!(!rect(0.0, 0.0, 1e12, 720.0).sane());
    assert!(!rect(f64::INFINITY, 0.0, 10.0, 10.0).sane());
}

/// A box's edges go to the nearest pixels, so the picture ends where the
/// page's box does (lib.rs `Rect::pixels`): from 0.5 to 101, it's 100 wide,
/// though its width alone is nearer to 101.
#[test]
fn a_box_ends_on_the_pixel_its_edge_is_nearest_to() {
    let rect = |x, y, width, height| Rect { x, y, width, height };
    assert_eq!(rect(0.5, 10.0, 100.5, 20.0).pixels(1.0), (1, 10, 100, 20));
    assert_eq!(rect(100.0, 50.0, 200.0, 100.0).pixels(1.25), (125, 63, 250, 125));
    assert_eq!(rect(3.0, 3.0, 0.1, 0.0).pixels(1.0), (3, 3, 1, 1), "a pixel at least");
}

/// The desktop's text set to 1.25, WebKitGTK zooms the page: in a view of
/// 1201 by 801 it says it's 960 by 640, and its box at 100 is at 125 there
/// (WebKitGTK 2.54, on screens of scale 1 and 2; at 1.1 and 1.5 too).
#[test]
fn a_page_zoomed_by_the_text_size_is_still_its_views_size() {
    let zoom = |width, height, ratio, scale| View { width, height, ratio }.zoom((1201.0, 801.0), scale);
    assert_eq!(zoom(1201.0, 801.0, 1.0, 1.0), Some(1.0));
    assert_eq!(zoom(1201.0, 801.0, 2.0, 2.0), Some(1.0));
    assert_eq!(zoom(960.0, 640.0, 1.25, 1.0), Some(1.25));
    assert_eq!(zoom(960.0, 640.0, 2.5, 2.0), Some(1.25));
    assert_eq!(zoom(800.0, 534.0, 3.0, 2.0), Some(1.5));
    let odd = 1.0999959707260132;
    assert_eq!(zoom(1091.0, 728.0, odd, 1.0), Some(odd));
}

/// A box measured at a size the view no longer has is left out
/// (present_linux.rs `Inner::place`), however the page is zoomed.
#[test]
fn a_page_measured_at_another_size_isnt_its_views() {
    let zoom = |width, height, ratio| View { width, height, ratio }.zoom((1200.0, 800.0), 1.0);
    assert_eq!(zoom(1920.0, 1080.0, 1.0), None);
    assert_eq!(zoom(1200.0, 802.0, 1.0), None);
    assert_eq!(zoom(1536.0, 864.0, 1.25), None);
    // Measured on a screen of twice the scale, before the window left it.
    assert_eq!(zoom(1200.0, 800.0, 2.0), None);
}

/// Only a page there could be is gone by (lib.rs `View::sane`).
#[test]
fn only_a_page_with_a_size_and_pixels_is_sane() {
    let view = |width, height, ratio| View { width, height, ratio };
    assert!(view(1200.0, 800.0, 1.25).sane());
    for wrong in [view(1200.0, 800.0, 0.0), view(1200.0, 800.0, f64::NAN), view(1200.0, 800.0, 1e6)] {
        assert!(!wrong.sane(), "{wrong:?}");
    }
    assert!(!view(-1.0, 800.0, 1.0).sane());
}
