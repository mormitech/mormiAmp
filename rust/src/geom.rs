//! Window geometry in physical pixels: docking and edge snapping.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct R {
    pub l: i32,
    pub t: i32,
    pub r: i32,
    pub b: i32,
}

impl R {
    pub fn shift(self, dx: i32, dy: i32) -> R {
        R { l: self.l + dx, t: self.t + dy, r: self.r + dx, b: self.b + dy }
    }
}

/// True when two windows share an edge (touching within `tol`, spans overlapping).
pub fn adjacent(a: R, b: R, tol: i32) -> bool {
    let overlap_y = a.t < b.b && b.t < a.b;
    let overlap_x = a.l < b.r && b.l < a.r;
    ((a.r - b.l).abs() <= tol || (b.r - a.l).abs() <= tol) && overlap_y
        || ((a.b - b.t).abs() <= tol || (b.b - a.t).abs() <= tol) && overlap_x
}

fn consider(best: &mut Option<i32>, d: i32, thr: i32) {
    if d.abs() <= thr && best.is_none_or(|b| d.abs() < b.abs()) {
        *best = Some(d);
    }
}

/// How far the moving `group` must shift to snap to the `others` (and optionally the screen).
pub fn snap(group: &[R], others: &[R], screen: Option<R>, thr: i32) -> (i32, i32) {
    let (mut bx, mut by) = (None, None);
    for m in group {
        for o in others {
            // side by side / stacked: opposite edges meet
            if m.t < o.b + thr && m.b > o.t - thr {
                consider(&mut bx, o.l - m.r, thr);
                consider(&mut bx, o.r - m.l, thr);
            }
            if m.l < o.r + thr && m.r > o.l - thr {
                consider(&mut by, o.t - m.b, thr);
                consider(&mut by, o.b - m.t, thr);
            }
        }
        if let Some(s) = screen {
            consider(&mut bx, s.l - m.l, thr);
            consider(&mut bx, s.r - m.r, thr);
            consider(&mut by, s.t - m.t, thr);
            consider(&mut by, s.b - m.b, thr);
        }
    }
    let (dx, dy) = (bx.unwrap_or(0), by.unwrap_or(0));

    // once docked, line up the flush edges too
    let (mut ax, mut ay) = (None, None);
    for m in group {
        let m = m.shift(dx, dy);
        for o in others {
            let stacked = ((m.b - o.t).abs() <= 1 || (m.t - o.b).abs() <= 1) && m.l < o.r && m.r > o.l;
            let beside = ((m.r - o.l).abs() <= 1 || (m.l - o.r).abs() <= 1) && m.t < o.b && m.b > o.t;
            if stacked && bx.is_none() {
                consider(&mut ax, o.l - m.l, thr);
                consider(&mut ax, o.r - m.r, thr);
            }
            if beside && by.is_none() {
                consider(&mut ay, o.t - m.t, thr);
                consider(&mut ay, o.b - m.b, thr);
            }
        }
    }
    (dx + ax.unwrap_or(0), dy + ay.unwrap_or(0))
}
