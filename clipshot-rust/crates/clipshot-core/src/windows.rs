//! Picking the window under the pointer from the window list that the
//! Clipshot Shell extension reports (CF-18, L03).

use crate::geometry::{Point, Rect};

/// One window as the extension reports it. Rectangles are frame rectangles
/// in global logical coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct WindowInfo {
    pub id: u64,
    pub app_id: String,
    pub rect: Rect,
    pub on_current_workspace: bool,
    pub minimized: bool,
    pub monitor: i32,
}

/// The topmost window under `p` that can be captured, with its rectangle
/// clamped to `monitor`. `windows` is in stacking order, bottom to top.
/// Windows on other workspaces, minimised windows and windows of
/// `exclude_app_id` (the overlay itself) are skipped.
pub fn window_at<'a>(
    windows: &'a [WindowInfo],
    p: Point,
    monitor: Rect,
    exclude_app_id: &str,
) -> Option<(&'a WindowInfo, Rect)> {
    if !monitor.contains(p) {
        return None;
    }
    windows
        .iter()
        .rev()
        .filter(|w| w.on_current_workspace && !w.minimized && w.app_id != exclude_app_id)
        .find(|w| !w.rect.is_empty() && w.rect.contains(p))
        .and_then(|w| w.rect.intersect(&monitor).map(|r| (w, r)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWN: &str = "io.github.bhagyajitjagdev.Clipshot";
    const MONITOR: Rect = Rect::new(0.0, 0.0, 2560.0, 1080.0);

    fn window(id: u64, app: &str, x: f64, y: f64, w: f64, h: f64) -> WindowInfo {
        WindowInfo {
            id,
            app_id: app.into(),
            rect: Rect::new(x, y, w, h),
            on_current_workspace: true,
            minimized: false,
            monitor: 0,
        }
    }

    fn pick(windows: &[WindowInfo], x: f64, y: f64) -> Option<(u64, Rect)> {
        window_at(windows, Point::new(x, y), MONITOR, OWN).map(|(w, r)| (w.id, r))
    }

    #[test]
    fn overlapping_windows_give_the_one_on_top() {
        let list = [
            window(1, "org.gnome.Nautilus", 0.0, 0.0, 800.0, 600.0),
            window(2, "org.gnome.TextEditor", 400.0, 300.0, 800.0, 600.0),
        ];
        assert_eq!(
            pick(&list, 500.0, 400.0),
            Some((2, Rect::new(400.0, 300.0, 800.0, 600.0)))
        );
        assert_eq!(
            pick(&list, 100.0, 100.0),
            Some((1, Rect::new(0.0, 0.0, 800.0, 600.0)))
        );
        assert_eq!(pick(&list, 2000.0, 1000.0), None);
    }

    #[test]
    fn windows_on_other_workspaces_are_skipped() {
        let mut top = window(2, "org.gnome.TextEditor", 400.0, 300.0, 800.0, 600.0);
        top.on_current_workspace = false;
        let list = [window(1, "org.gnome.Nautilus", 0.0, 0.0, 800.0, 600.0), top];
        assert_eq!(pick(&list, 500.0, 400.0).map(|p| p.0), Some(1));
    }

    #[test]
    fn minimised_windows_are_skipped() {
        let mut top = window(2, "org.gnome.TextEditor", 400.0, 300.0, 800.0, 600.0);
        top.minimized = true;
        let list = [window(1, "org.gnome.Nautilus", 0.0, 0.0, 800.0, 600.0), top];
        assert_eq!(pick(&list, 500.0, 400.0).map(|p| p.0), Some(1));
        assert_eq!(pick(&list, 900.0, 800.0), None);
    }

    #[test]
    fn the_overlay_itself_is_skipped() {
        let list = [
            window(1, "org.gnome.Nautilus", 0.0, 0.0, 800.0, 600.0),
            window(9, OWN, 0.0, 0.0, 2560.0, 1080.0),
        ];
        assert_eq!(pick(&list, 100.0, 100.0).map(|p| p.0), Some(1));
    }

    #[test]
    fn maximised_window_reported_one_pixel_too_large_is_clamped() {
        // Found in testing: a maximised window reported as 2561x1049.
        let list = [window(1, "org.gnome.Ptyxis", 0.0, 31.0, 2561.0, 1049.0)];
        assert_eq!(
            pick(&list, 2559.0, 500.0),
            Some((1, Rect::new(0.0, 31.0, 2560.0, 1049.0)))
        );
    }

    #[test]
    fn a_window_across_two_monitors_is_clamped_to_this_one() {
        let list = [window(1, "org.gnome.Nautilus", 2200.0, 100.0, 800.0, 600.0)];
        assert_eq!(
            pick(&list, 2300.0, 200.0),
            Some((1, Rect::new(2200.0, 100.0, 360.0, 600.0)))
        );
        // A pointer that is not on this monitor picks nothing.
        assert_eq!(pick(&list, 2700.0, 200.0), None);
    }
}
