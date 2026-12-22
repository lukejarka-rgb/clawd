//! Finds the edge of the front app window for Clawd to walk and sit on.

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// A horizontal ledge, in points from the top-left of the primary display.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Perch {
    pub id: i64,
    pub left: f64,
    pub right: f64,
    pub y: f64,
}

/// Where Clawd can stand on a window. Normally its top edge; if there is no
/// room above (maximized), the bottom edge, inside the window. None if the
/// window is too small or mostly off this display.
pub fn perch_on(id: i64, win: Rect, area: Rect, clawd_height: f64) -> Option<Perch> {
    let left = win.x.max(area.x);
    let right = (win.x + win.w).min(area.x + area.w);
    let top = win.y.max(area.y);
    let bottom = (win.y + win.h).min(area.y + area.h);
    if right - left < 200.0 || bottom - top < 120.0 {
        return None;
    }
    let y = if win.y - area.y >= clawd_height { win.y } else { bottom };
    Some(Perch { id, left, right, y })
}

/// On-screen app windows, front to back. Only positions are read, which needs
/// no permission; titles and contents are not.
#[cfg(target_os = "macos")]
pub fn app_windows() -> Vec<(i64, Rect)> {
    use objc2::rc::{autoreleasepool, Retained};
    use objc2::runtime::AnyObject;
    use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString};

    type Info = NSDictionary<NSString, AnyObject>;

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGWindowListCopyWindowInfo(option: u32, relative_to: u32) -> *mut NSArray<Info>;
    }
    const ON_SCREEN_ONLY: u32 = 1;
    const EXCLUDE_DESKTOP: u32 = 1 << 4;

    fn number(info: &Info, key: &str) -> Option<f64> {
        let value = info.objectForKey(&NSString::from_str(key))?;
        Some(value.downcast_ref::<NSNumber>()?.doubleValue())
    }

    autoreleasepool(|_| {
        let list = unsafe {
            Retained::from_raw(CGWindowListCopyWindowInfo(ON_SCREEN_ONLY | EXCLUDE_DESKTOP, 0))
        };
        let Some(list) = list else { return Vec::new() };
        let me = std::process::id() as f64;

        list.iter()
            .filter_map(|info| {
                let normal = number(&info, "kCGWindowLayer")? == 0.0
                    && number(&info, "kCGWindowAlpha")? > 0.1
                    && number(&info, "kCGWindowOwnerPID")? != me;
                if !normal {
                    return None;
                }
                let bounds = info.objectForKey(&NSString::from_str("kCGWindowBounds"))?;
                // Only its string keys are used, and values are type-checked.
                let bounds = bounds.downcast_ref::<NSDictionary>()?;
                let bounds: &Info = unsafe { bounds.cast_unchecked() };
                let rect = Rect {
                    x: number(bounds, "X")?,
                    y: number(bounds, "Y")?,
                    w: number(bounds, "Width")?,
                    h: number(bounds, "Height")?,
                };
                Some((number(&info, "kCGWindowNumber")? as i64, rect))
            })
            .collect()
    })
}

/// The ledge on the frontmost window that is big enough to stand on.
#[cfg(any(target_os = "macos", test))]
pub fn find_perch(windows: &[(i64, Rect)], areas: &[Rect], clawd_height: f64) -> Option<Perch> {
    windows.iter().find_map(|&(id, win)| {
        let (cx, cy) = (win.x + win.w / 2.0, win.y + win.h / 2.0);
        let area = areas
            .iter()
            .find(|a| cx >= a.x && cx < a.x + a.w && cy >= a.y && cy < a.y + a.h)?;
        perch_on(id, win, *area, clawd_height)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect { x: 0.0, y: 25.0, w: 1440.0, h: 800.0 };

    fn r(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect { x, y, w, h }
    }

    #[test]
    fn stands_on_top_edge() {
        let p = find_perch(&[(1, r(200.0, 300.0, 600.0, 400.0))], &[AREA], 36.0).unwrap();
        assert_eq!((p.left, p.right, p.y), (200.0, 800.0, 300.0));
    }

    #[test]
    fn maximized_uses_bottom() {
        let p = find_perch(&[(1, r(0.0, 25.0, 1440.0, 800.0))], &[AREA], 36.0).unwrap();
        assert_eq!(p.y, 825.0);
    }

    #[test]
    fn skips_small_and_offscreen_and_takes_frontmost() {
        let wins = [
            (1, r(10.0, 100.0, 100.0, 50.0)),
            (2, r(-1200.0, 100.0, 1210.0, 500.0)),
            (3, r(1300.0, 100.0, 600.0, 500.0)),
            (4, r(300.0, 200.0, 500.0, 500.0)),
            (5, r(100.0, 300.0, 500.0, 500.0)),
        ];
        assert_eq!(find_perch(&wins, &[AREA], 36.0).unwrap().id, 4);
        assert_eq!(find_perch(&wins[..3], &[AREA], 36.0), None);
    }

    #[test]
    fn second_display() {
        let other = r(1440.0, 0.0, 1920.0, 1080.0);
        let p = find_perch(&[(1, r(1600.0, 200.0, 800.0, 600.0))], &[AREA, other], 36.0).unwrap();
        assert_eq!((p.left, p.y), (1600.0, 200.0));
    }
}
