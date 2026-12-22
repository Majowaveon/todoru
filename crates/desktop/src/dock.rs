use crate::platform::{WorkArea, is_outer_left_edge, is_outer_right_edge, monitor_at_point};

pub const TUCKED_W: f32 = 26.0;
pub const TUCKED_H: f32 = 96.0;
pub const DEFAULT_W: f32 = 288.0;
pub const MIN_W: f32 = 220.0;
pub const MAX_W: f32 = 640.0;
pub const MIN_H: f32 = 120.0;
/// Outer monitor edge snap range (logical px).
pub const OUTER_SNAP_LOGICAL: f32 = 42.0;
/// Shared dual-monitor middle seam snap range (before seam) & break-through distance (past seam).
pub const INNER_SNAP_LOGICAL: f32 = 26.0;
pub const INNER_BREAKTHROUGH_LOGICAL: f32 = 36.0;
pub const OUTER_HOVER_OPEN_MS: u64 = 120;
pub const INNER_HOVER_OPEN_MS: u64 = 220;
pub const LEAVE_CLOSE_MS: u64 = 350;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DockEdge {
    None,
    Left,
    Right,
}

impl DockEdge {
    pub fn as_str(self) -> &'static str {
        match self {
            DockEdge::None => "none",
            DockEdge::Left => "left",
            DockEdge::Right => "right",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s {
            "left" => DockEdge::Left,
            "right" => DockEdge::Right,
            _ => DockEdge::None,
        }
    }
}

/// Resolves the monitor that owns the docked/floating card using the expanded window's center,
/// never the tucked tab's OS-reported bounds (which Windows can clamp to `SM_CXMINTRACK`).
pub fn docked_monitor(
    win_x_phys: i32,
    win_y_phys: i32,
    expanded_w_phys: i32,
    monitors: &[WorkArea],
) -> WorkArea {
    let center_x = win_x_phys + (expanded_w_phys.max(1) / 2);
    let anchor_y = win_y_phys + 40;
    monitor_at_point(center_x, anchor_y, monitors)
}

/// True when `edge` sits on a shared seam between two adjacent monitors.
pub fn is_inner_dock_edge(mon: WorkArea, edge: DockEdge, monitors: &[WorkArea]) -> bool {
    match edge {
        DockEdge::Right => !is_outer_right_edge(mon, monitors),
        DockEdge::Left => !is_outer_left_edge(mon, monitors),
        DockEdge::None => false,
    }
}

/// Computes `(x_phys, y_phys, target_w_phys, target_h_phys)` for the tucked edge tab.
/// If the OS enforces a wider minimum window width (`actual_w_phys > target_w_phys`),
/// `x_phys` is shifted inward so ZERO pixels of the window ever spill across the monitor seam.
pub fn compute_tucked_window_rect(
    mon: WorkArea,
    edge: DockEdge,
    win_y_phys: i32,
    scale: f32,
    actual_w_phys: Option<u32>,
) -> (i32, i32, u32, u32) {
    let scale = scale.max(1.0);
    let target_w = (TUCKED_W * scale).round().max(1.0) as u32;
    let target_h = (TUCKED_H * scale).round().max(1.0) as u32;
    let eff_w = actual_w_phys.unwrap_or(target_w).max(target_w) as i32;

    let x_phys = match edge {
        DockEdge::Right => (mon.right() - eff_w).max(mon.left),
        DockEdge::Left => mon.left,
        DockEdge::None => mon.left,
    };
    let y_phys = win_y_phys.clamp(
        mon.top + 12,
        (mon.bottom() - target_h as i32 - 12).max(mon.top + 12),
    );
    (x_phys, y_phys, target_w, target_h)
}

/// True iff cursor `(cx, cy)` is hovering the visible tucked D-tab on `mon`.
/// Strictly enforces half-open horizontal bounds `[mon.left, mon.right())` so a cursor
/// on an adjacent monitor NEVER triggers an inner-seam tab, regardless of OS window width.
pub fn is_cursor_in_tucked_trigger(
    cx: i32,
    cy: i32,
    mon: WorkArea,
    edge: DockEdge,
    tab_y_phys: i32,
    scale: f32,
    is_inner: bool,
) -> bool {
    if edge == DockEdge::None {
        return false;
    }
    // Cursor MUST physically reside horizontally inside the docked monitor's half-open span.
    if cx < mon.left || cx >= mon.right() {
        return false;
    }

    let scale = scale.max(1.0);
    let tab_w = (TUCKED_W * scale).round().max(1.0) as i32;
    let tab_h = (TUCKED_H * scale).round().max(1.0) as i32;
    // On an inner seam, require hovering the actual visible D-tab; on outer edges allow a small 6px margin.
    let extra_inward = if is_inner {
        0
    } else {
        (6.0 * scale).round() as i32
    };
    let y_pad = if is_inner { 2 } else { 4 };

    let (x_min, x_max) = match edge {
        DockEdge::Right => ((mon.right() - tab_w - extra_inward).max(mon.left), mon.right()),
        DockEdge::Left => (mon.left, (mon.left + tab_w + extra_inward).min(mon.right())),
        DockEdge::None => return false,
    };

    cx >= x_min && cx < x_max && cy >= tab_y_phys - y_pad && cy < tab_y_phys + tab_h + y_pad
}

/// True iff cursor `(cx, cy)` should keep an expanded docked window open.
/// On an inner dual-monitor seam, clamps the keep-zone strictly to `[mon.left, mon.right())`
/// so crossing onto the adjacent monitor immediately starts the auto-tuck countdown.
#[allow(clippy::too_many_arguments)]
pub fn is_cursor_in_expanded_keep_zone(
    cx: i32,
    cy: i32,
    win_x: i32,
    win_y: i32,
    win_w: i32,
    win_h: i32,
    mon: WorkArea,
    edge: DockEdge,
    is_inner: bool,
    scale: f32,
) -> bool {
    let pad = (10.0 * scale.max(1.0)).round() as i32;
    let mut x_min = win_x - pad;
    let mut x_max = win_x + win_w + pad;
    if is_inner {
        match edge {
            DockEdge::Right => x_max = x_max.min(mon.right()),
            DockEdge::Left => x_min = x_min.max(mon.left),
            DockEdge::None => {}
        }
    }
    cx >= x_min && cx < x_max && cy >= win_y - pad && cy < win_y + win_h + pad
}

/// Computes drag destination `(final_x, final_y, next_edge)` across single or multi-monitor layouts.
#[allow(clippy::too_many_arguments)]
pub fn compute_drag_snap(
    raw_x: i32,
    raw_y: i32,
    win_w: i32,
    win_h: i32,
    cursor_x: i32,
    cursor_y: i32,
    scale: f32,
    monitors: &[WorkArea],
) -> (i32, i32, DockEdge) {
    let mon = monitor_at_point(cursor_x, cursor_y, monitors);
    let scale = scale.max(1.0);
    let outer_snap_px = (OUTER_SNAP_LOGICAL * scale).round() as i32;
    let inner_snap_px = (INNER_SNAP_LOGICAL * scale).round() as i32;
    let inner_break_px = (INNER_BREAKTHROUGH_LOGICAL * scale).round() as i32;
    let margin_px = (6.0 * scale).round() as i32;
    let raw_right = raw_x + win_w;

    let clamped_y = raw_y.clamp(mon.top + 4, (mon.bottom() - win_h - 4).max(mon.top + 4));

    let outer_left = is_outer_left_edge(mon, monitors);
    let outer_right = is_outer_right_edge(mon, monitors);

    let dist_from_left = raw_x - mon.left;
    let dist_from_right = mon.right() - raw_right;

    let snap_left = if outer_left {
        dist_from_left <= outer_snap_px
    } else {
        dist_from_left <= inner_snap_px && dist_from_left >= -inner_break_px
    };

    let snap_right = if outer_right {
        dist_from_right <= outer_snap_px
    } else {
        dist_from_right <= inner_snap_px && dist_from_right >= -inner_break_px
    };

    let (final_x, next_edge) = if snap_left {
        (mon.left + margin_px, DockEdge::Left)
    } else if snap_right {
        (
            (mon.right() - win_w - margin_px).max(mon.left + margin_px),
            DockEdge::Right,
        )
    } else {
        let mut x = raw_x;
        if outer_left && x < mon.left + margin_px {
            x = mon.left + margin_px;
        }
        if outer_right && x + win_w > mon.right() - margin_px {
            x = mon.right() - win_w - margin_px;
        }
        (x, DockEdge::None)
    };

    (final_x, clamped_y, next_edge)
}

/// Computes the target `(slot_idx, insert_line_y)` for dragging an item across
/// `other_spans` (`(top, bottom)` of every other item/block in the same priority bucket).
///
/// Uses each target block's vertical midpoint as the crossing threshold so dragging tall
/// multi-line todos up or down switches slots immediately upon crossing a neighbor's center,
/// without sticking to the dragged item's original height or jumping prematurely.
pub fn compute_drag_slot(other_spans: &[(f32, f32)], content_y: f32) -> Option<(usize, f32)> {
    if other_spans.is_empty() {
        return None;
    }
    let mut slot_idx = 0usize;
    for &(top, bottom) in other_spans {
        let mid = (top + bottom) * 0.5;
        if content_y >= mid {
            slot_idx += 1;
        } else {
            break;
        }
    }
    let insert_y = if slot_idx == 0 {
        other_spans[0].0
    } else if slot_idx >= other_spans.len() {
        other_spans[other_spans.len() - 1].1
    } else {
        let prev_bottom = other_spans[slot_idx - 1].1;
        let next_top = other_spans[slot_idx].0;
        if next_top - prev_bottom > 4.0 {
            // Gap corresponds to the dragged item's own original position; anchor line to nearest edge
            if (content_y - prev_bottom).abs() <= (next_top - content_y).abs() {
                prev_bottom
            } else {
                next_top
            }
        } else {
            (prev_bottom + next_top) * 0.5
        }
    };
    Some((slot_idx, insert_y))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dual_monitors() -> Vec<WorkArea> {
        vec![
            WorkArea {
                left: 0,
                top: 0,
                width: 1920,
                height: 1040,
            },
            WorkArea {
                left: 1920,
                top: 0,
                width: 1920,
                height: 1040,
            },
        ]
    }

    #[test]
    fn inner_right_seam_never_triggers_from_right_monitor() {
        let mons = dual_monitors();
        let left_mon = mons[0];
        let scale = 1.25;
        let tab_y = 300;
        assert!(is_inner_dock_edge(left_mon, DockEdge::Right, &mons));

        // Anywhere on the right monitor (including exact seam x=1920, mid-screen, far right) at same Y MUST NOT trigger!
        for cx in [1920, 1921, 2000, 2600, 3839] {
            assert!(
                !is_cursor_in_tucked_trigger(cx, 340, left_mon, DockEdge::Right, tab_y, scale, true),
                "cursor at x={cx} on right monitor must not trigger left-monitor inner tab"
            );
        }

        // Far inside left monitor (outside 26*1.25=33px D-tab) must not trigger
        assert!(!is_cursor_in_tucked_trigger(
            1880,
            340,
            left_mon,
            DockEdge::Right,
            tab_y,
            scale,
            true
        ));

        // Inside the visible D-tab [1920 - 33, 1920) on left monitor MUST trigger
        assert!(is_cursor_in_tucked_trigger(
            1887,
            340,
            left_mon,
            DockEdge::Right,
            tab_y,
            scale,
            true
        ));
        assert!(is_cursor_in_tucked_trigger(
            1919,
            340,
            left_mon,
            DockEdge::Right,
            tab_y,
            scale,
            true
        ));
    }

    #[test]
    fn inner_left_seam_never_triggers_from_left_monitor() {
        let mons = dual_monitors();
        let right_mon = mons[1];
        let scale = 1.25;
        let tab_y = 300;
        assert!(is_inner_dock_edge(right_mon, DockEdge::Left, &mons));

        for cx in [0, 1500, 1918, 1919] {
            assert!(
                !is_cursor_in_tucked_trigger(cx, 340, right_mon, DockEdge::Left, tab_y, scale, true),
                "cursor at x={cx} on left monitor must not trigger right-monitor inner tab"
            );
        }

        // Inside the visible D-tab [1920, 1920 + 33) on right monitor MUST trigger
        assert!(is_cursor_in_tucked_trigger(
            1920,
            340,
            right_mon,
            DockEdge::Left,
            tab_y,
            scale,
            true
        ));
        assert!(is_cursor_in_tucked_trigger(
            1952,
            340,
            right_mon,
            DockEdge::Left,
            tab_y,
            scale,
            true
        ));
        assert!(!is_cursor_in_tucked_trigger(
            1953,
            340,
            right_mon,
            DockEdge::Left,
            tab_y,
            scale,
            true
        ));
    }

    #[test]
    fn os_clamped_tucked_window_stays_strictly_inside_docked_monitor() {
        let mons = dual_monitors();
        let left_mon = mons[0];
        // Even if Windows SM_CXMINTRACK forces width=170px, right-docked tucked window stays inside [1750, 1920)
        let (x, _y, w, _h) =
            compute_tucked_window_rect(left_mon, DockEdge::Right, 300, 1.25, Some(170));
        assert_eq!(w, 33);
        assert_eq!(x, 1750);
        assert_eq!(x + 170, left_mon.right());
    }

    #[test]
    fn docked_monitor_uses_expanded_center_not_tucked_bounds() {
        let mons = dual_monitors();
        // Expanded window docked to left monitor's right edge (x = 1920 - 360 - 8 = 1552, w = 360)
        let mon = docked_monitor(1552, 300, 360, &mons);
        assert_eq!(mon, mons[0]);
    }

    #[test]
    fn expanded_keep_zone_does_not_cross_inner_seam() {
        let mons = dual_monitors();
        let left_mon = mons[0];
        // Window sits at [1552, 1912) on left monitor (8px margin from seam at 1920)
        assert!(is_cursor_in_expanded_keep_zone(
            1919, 350, 1552, 300, 360, 400, left_mon, DockEdge::Right, true, 1.0
        ));
        // Crossing onto right monitor (x=1920) immediately exits keep-zone
        assert!(!is_cursor_in_expanded_keep_zone(
            1920, 350, 1552, 300, 360, 400, left_mon, DockEdge::Right, true, 1.0
        ));
    }

    #[test]
    fn negative_left_monitor_inner_seam_behaves_identically() {
        let mons = vec![
            WorkArea {
                left: -1920,
                top: 0,
                width: 1920,
                height: 1040,
            },
            WorkArea {
                left: 0,
                top: 0,
                width: 1920,
                height: 1040,
            },
        ];
        let left_mon = mons[0];
        assert!(is_inner_dock_edge(left_mon, DockEdge::Right, &mons));
        assert!(!is_cursor_in_tucked_trigger(
            0,
            340,
            left_mon,
            DockEdge::Right,
            300,
            1.0,
            true
        ));
        assert!(!is_cursor_in_tucked_trigger(
            500,
            340,
            left_mon,
            DockEdge::Right,
            300,
            1.0,
            true
        ));
        assert!(is_cursor_in_tucked_trigger(
            -1,
            340,
            left_mon,
            DockEdge::Right,
            300,
            1.0,
            true
        ));
    }

    #[test]
    fn tall_multiline_drag_switches_slots_at_neighbor_midpoints() {
        // Layout: B [0..32], dragged tall A [33..153], C [154..254]
        // other_spans = [B, C]
        let others = vec![(0.0, 32.0), (154.0, 254.0)];
        // Mid(B) = 16, Mid(C) = 204
        // Nudging cursor up inside A (y=50) stays in slot 1 (original slot), does NOT jump above B
        assert_eq!(compute_drag_slot(&others, 50.0).unwrap().0, 1);
        // Crossing above B's center (y=15) switches to slot 0 (above B, line at 0.0)
        assert_eq!(compute_drag_slot(&others, 15.0), Some((0, 0.0)));
        // Cursor at top half of C (y=190 < 204) still stays in slot 1
        assert_eq!(compute_drag_slot(&others, 190.0).unwrap().0, 1);
        // Crossing below C's center (y=205 >= 204) switches to slot 2 (below C, line at 254.0)
        assert_eq!(compute_drag_slot(&others, 205.0), Some((2, 254.0)));
    }
}
