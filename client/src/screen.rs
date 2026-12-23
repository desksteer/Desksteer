//! Where things go on the screen, without a screen: the arithmetic the window needs, kept apart from the window so
//! that it can be tested.
//!
//! Two ways of counting meet here. The Driver reports places in points from the top-left corner of the main display,
//! y growing downwards (the main display is the one with the menu bar). The window system counts from the bottom-left
//! corner of the same display, y growing upwards. The x axis is shared, and so is the display the counting starts at,
//! whatever other displays there are and wherever they are arranged: only the main display's height is needed.

use crate::panel::{Corner, Frame};

/// A rectangle in the window system's own counting: `x`, `y` is its bottom-left corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }

    fn centre(&self) -> (f64, f64) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
}

/// A place the Driver reported, in the window system's counting. `main_h`: the height of the main display.
pub fn from_driver(frame: Frame, main_h: f64) -> Rect {
    Rect { x: frame.x, y: main_h - frame.y - frame.h, w: frame.w, h: frame.h }
}

/// A point of an input event (counted like the Driver's places) in the window system's counting.
pub fn point_from_top(x: f64, y: f64, main_h: f64) -> (f64, f64) {
    (x, main_h - y)
}

/// The display a rectangle is on: the one that holds its centre, else the nearest one (`None`: there is no display).
pub fn display_of(rect: Rect, displays: &[Rect]) -> Option<Rect> {
    let (cx, cy) = rect.centre();
    let away = |d: &Rect| {
        let dx = (d.x - cx).max(cx - (d.x + d.w)).max(0.0);
        let dy = (d.y - cy).max(cy - (d.y + d.h)).max(0.0);
        dx * dx + dy * dy
    };
    displays.iter().copied().min_by(|a, b| away(a).total_cmp(&away(b)))
}

/// Which side of its target the pointer's note is on. The arrow is at the end that touches the target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Right,
    Left,
    Below,
    Above,
}

/// The gap between a target and the pointer next to it.
pub const POINTER_GAP: f64 = 6.0;

/// Where the pointer's window goes: next to `target`, on the first side where a window of `size` fits on the target's
/// display (right, left, below, above); if it fits nowhere, over the target's display at the nearest place to the
/// right-hand side. -> (the window's bottom-left corner, the side).
pub fn pointer_place(target: Rect, size: (f64, f64), displays: &[Rect]) -> ((f64, f64), Side) {
    let (w, h) = size;
    let (cx, cy) = target.centre();
    let sides = [
        (Side::Right, (target.x + target.w + POINTER_GAP, cy - h / 2.0)),
        (Side::Left, (target.x - POINTER_GAP - w, cy - h / 2.0)),
        (Side::Below, (cx - w / 2.0, target.y - POINTER_GAP - h)),
        (Side::Above, (cx - w / 2.0, target.y + target.h + POINTER_GAP)),
    ];
    let Some(d) = display_of(target, displays) else { return (sides[0].1, Side::Right) };
    let fits = |(x, y): (f64, f64)| x >= d.x && y >= d.y && x + w <= d.x + d.w && y + h <= d.y + d.h;
    if let Some((side, at)) = sides.iter().find(|(_, at)| fits(*at)) {
        return (*at, *side);
    }
    let (x, y) = sides[0].1;
    ((x.min(d.x + d.w - w).max(d.x), y.min(d.y + d.h - h).max(d.y)), Side::Right)
}

/// The margin between the window and the edges of the display.
pub const MARGIN: f64 = 12.0;

/// Where the window goes: at the top of `visible` (a display without its menu bar and Dock), in one of three places.
/// -> its bottom-left corner.
pub fn panel_place(corner: Corner, size: (f64, f64), visible: Rect) -> (f64, f64) {
    let (w, h) = size;
    let x = match corner {
        Corner::TopLeft => visible.x + MARGIN,
        Corner::TopCentre => visible.x + (visible.w - w) / 2.0,
        Corner::TopRight => visible.x + visible.w - w - MARGIN,
    };
    (x, visible.y + visible.h - h - MARGIN)
}

/// What a drop of the window is to the panel: the window's centre, counted from the left edge of its display, and
/// the display's width.
pub fn drop_place(window: Rect, display: Rect) -> (f64, f64) {
    (window.x + window.w / 2.0 - display.x, display.w)
}

/// The set-up page: its width, the space above and below what is in it, and the height of its parts.
pub const SETUP_W: f64 = 760.0;
pub const SETUP_PAD: f64 = 12.0;
pub const SETUP_GAP: f64 = 8.0;
pub const SETUP_INTRO_H: f64 = 34.0;
pub const SETUP_FORM_H: f64 = 198.0;
pub const SETUP_ROW_H: f64 = 54.0;
pub const SETUP_FOOT_H: f64 = 40.0;
/// The height of the title bar of an ordinary window: what a window is taller than its content.
pub const TITLE_BAR: f64 = 28.0;

/// The set-up page from top to bottom: the introduction, the "Model" form (with the switch for relaxed limits as
/// its last line), one line per permission, and the foot
/// (the shortcut, "Check again"). Each `_y` is the lower edge of that part, counted from the lower edge of the page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SetupPage {
    pub h: f64,
    pub intro_y: f64,
    pub form_y: f64,
    /// the lower edge of the lowest line; the lines stand on each other from here
    pub rows_y: f64,
    pub foot_y: f64,
}

impl SetupPage {
    /// The lower edge of line `i` of `rows`, the first line being the top one.
    pub fn row_y(&self, i: usize, rows: usize) -> f64 {
        self.rows_y + rows.saturating_sub(i + 1) as f64 * SETUP_ROW_H
    }
}

/// The set-up page with `rows` lines about permissions.
pub fn setup_page(rows: usize) -> SetupPage {
    let foot_y = SETUP_PAD;
    let rows_y = foot_y + SETUP_FOOT_H + SETUP_GAP;
    let form_y = rows_y + rows as f64 * SETUP_ROW_H + SETUP_GAP;
    let intro_y = form_y + SETUP_FORM_H + SETUP_GAP;
    SetupPage { h: intro_y + SETUP_INTRO_H + SETUP_PAD, intro_y, form_y, rows_y, foot_y }
}

/// Where the set-up window goes, so that the small window does not lie over it. `size`: the set-up window with its
/// title bar; `visible`: the display without its menu bar and Dock; `over`: the small window (or the pill it was
/// put away as), which floats above every other window. The set-up window is centred below `over`; a display that
/// is too low for that has it beside `over`; one that is too narrow for that as well has it at the lower edge,
/// where the least of it is covered. -> its bottom-left corner.
pub fn setup_place(size: (f64, f64), visible: Rect, over: Option<Rect>) -> (f64, f64) {
    let (w, h) = size;
    let centred = visible.x + (visible.w - w) / 2.0;
    let top = visible.y + visible.h - MARGIN;
    let Some(over) = over.filter(|o| o.x < centred + w && centred < o.x + o.w) else {
        return (centred, (top - h).max(visible.y)); // nothing is in the way
    };
    let below = over.y - MARGIN - h;
    if below >= visible.y {
        return (centred, below);
    }
    let high = (top - h).max(visible.y);
    let (left, right) = (over.x - MARGIN - w, over.x + over.w + MARGIN);
    if left >= visible.x {
        (left, high)
    } else if right + w <= visible.x + visible.w {
        (right, high)
    } else {
        (centred, visible.y)
    }
}

/// An input event, for the question whether the person made it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Happened {
    /// the mouse moved, a button went down or the wheel turned, at this place (the window system's counting)
    Mouse { x: f64, y: f64 },
    Key,
}

/// The person did this, and not on the app's own windows. `source_pid`: the process that made the event (0: the
/// hardware; anything else is synthetic input, the Driver's above all). `own`: the app's windows that are shown;
/// `own_has_keys`: one of them takes the keys at the moment.
pub fn is_the_persons(what: Happened, source_pid: i64, own: &[Rect], own_has_keys: bool) -> bool {
    source_pid == 0
        && match what {
            Happened::Mouse { x, y } => !own.iter().any(|r| r.contains(x, y)),
            Happened::Key => !own_has_keys,
        }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAIN: Rect = Rect { x: 0.0, y: 0.0, w: 1440.0, h: 900.0 };

    #[test]
    fn the_drivers_places_in_the_window_systems_counting() {
        let frame = |x, y, w, h| Frame { x, y, w, h };
        // on the main display: the top-left corner is the top-left corner
        assert_eq!(from_driver(frame(0.0, 0.0, 100.0, 20.0), 900.0), Rect { x: 0.0, y: 880.0, w: 100.0, h: 20.0 });
        assert_eq!(from_driver(frame(200.0, 120.0, 240.0, 400.0), 900.0), Rect { x: 200.0, y: 380.0, w: 240.0, h: 400.0 });
        // a display above the main one: the Driver counts it with negative y, the window system above the main height
        assert_eq!(from_driver(frame(100.0, -500.0, 50.0, 30.0), 900.0), Rect { x: 100.0, y: 1370.0, w: 50.0, h: 30.0 });
        // a display to the left (negative x) and one below (y beyond the main height): x is shared, y goes negative
        assert_eq!(from_driver(frame(-1200.0, 300.0, 80.0, 40.0), 900.0), Rect { x: -1200.0, y: 560.0, w: 80.0, h: 40.0 });
        assert_eq!(from_driver(frame(10.0, 1000.0, 80.0, 40.0), 900.0), Rect { x: 10.0, y: -140.0, w: 80.0, h: 40.0 });
        // a main display of another height changes y only
        assert_eq!(from_driver(frame(200.0, 120.0, 240.0, 400.0), 1080.0).y, 560.0);
        assert_eq!(point_from_top(300.0, 100.0, 900.0), (300.0, 800.0));
        // a point and a frame agree: the frame's top-left point is the rectangle's top-left corner
        let r = from_driver(frame(40.0, 60.0, 10.0, 10.0), 900.0);
        assert_eq!(point_from_top(40.0, 60.0, 900.0), (r.x, r.y + r.h));
    }

    #[test]
    fn the_display_of_a_place() {
        let left = Rect { x: -1920.0, y: -100.0, w: 1920.0, h: 1080.0 };
        let above = Rect { x: 0.0, y: 900.0, w: 1440.0, h: 900.0 };
        let all = [MAIN, left, above];
        assert_eq!(display_of(Rect { x: 10.0, y: 10.0, w: 50.0, h: 50.0 }, &all), Some(MAIN));
        assert_eq!(display_of(Rect { x: -500.0, y: 200.0, w: 50.0, h: 50.0 }, &all), Some(left));
        assert_eq!(display_of(Rect { x: 700.0, y: 1000.0, w: 50.0, h: 50.0 }, &all), Some(above));
        // half off a display: where the centre is
        assert_eq!(display_of(Rect { x: -30.0, y: 200.0, w: 100.0, h: 50.0 }, &all), Some(MAIN));
        // on no display at all: the nearest
        assert_eq!(display_of(Rect { x: 3000.0, y: 100.0, w: 10.0, h: 10.0 }, &all), Some(MAIN));
        assert_eq!(display_of(Rect { x: 0.0, y: 0.0, w: 1.0, h: 1.0 }, &[]), None);
    }

    #[test]
    fn the_pointer_goes_next_to_its_target() {
        let size = (240.0, 40.0);
        let target = Rect { x: 500.0, y: 400.0, w: 100.0, h: 30.0 };
        assert_eq!(pointer_place(target, size, &[MAIN]), ((606.0, 395.0), Side::Right));
        // no room on the right: on the left
        let target = Rect { x: 1300.0, y: 400.0, w: 100.0, h: 30.0 };
        assert_eq!(pointer_place(target, size, &[MAIN]), ((1054.0, 395.0), Side::Left));
        // a target as wide as the display: below it, or above when it sits at the bottom
        let wide = Rect { x: 0.0, y: 400.0, w: 1440.0, h: 30.0 };
        assert_eq!(pointer_place(wide, size, &[MAIN]), ((600.0, 354.0), Side::Below));
        let low = Rect { x: 0.0, y: 0.0, w: 1440.0, h: 30.0 };
        assert_eq!(pointer_place(low, size, &[MAIN]), ((600.0, 36.0), Side::Above));
        // a target that fills its display: over it, inside the display
        let (at, _) = pointer_place(MAIN, size, &[MAIN]);
        assert!(MAIN.contains(at.0, at.1) && at.0 + size.0 <= 1440.0);
        // on a second display the pointer stays on that display, also when the main one would have room
        let left = Rect { x: -1920.0, y: 0.0, w: 1920.0, h: 1080.0 };
        let target = Rect { x: -120.0, y: 500.0, w: 100.0, h: 30.0 };
        assert_eq!(pointer_place(target, size, &[MAIN, left]), ((-366.0, 495.0), Side::Left));
        // without any display: next to the target all the same
        assert_eq!(pointer_place(target, size, &[]).1, Side::Right);
    }

    #[test]
    fn the_window_sits_at_the_top() {
        let visible = Rect { x: 0.0, y: 70.0, w: 1440.0, h: 805.0 }; // a Dock below, the menu bar above
        let size = (420.0, 120.0);
        assert_eq!(panel_place(Corner::TopCentre, size, visible), (510.0, 743.0));
        assert_eq!(panel_place(Corner::TopLeft, size, visible), (12.0, 743.0));
        assert_eq!(panel_place(Corner::TopRight, size, visible), (1008.0, 743.0));
        // on a display to the left of the main one
        let left = Rect { x: -1920.0, y: 0.0, w: 1920.0, h: 1055.0 };
        assert_eq!(panel_place(Corner::TopLeft, size, left), (-1908.0, 923.0));
        // a drop is told to the panel in the display's own terms
        assert_eq!(drop_place(Rect { x: -1908.0, y: 923.0, w: 420.0, h: 120.0 }, left), (222.0, 1920.0));
        assert_eq!(drop_place(Rect { x: 510.0, y: 743.0, w: 420.0, h: 120.0 }, visible), (720.0, 1440.0));
    }

    #[test]
    fn the_set_up_page_from_top_to_bottom() {
        let page = setup_page(5);
        // the parts stand on each other without sharing any height, from the foot to the introduction
        assert_eq!((page.foot_y, page.rows_y, page.form_y, page.intro_y, page.h), (12.0, 60.0, 338.0, 544.0, 590.0));
        assert_eq!((page.row_y(4, 5), page.row_y(0, 5)), (60.0, 276.0));
        assert_eq!(page.row_y(0, 5) + SETUP_ROW_H + SETUP_GAP, page.form_y);
        assert_eq!(page.form_y + SETUP_FORM_H + SETUP_GAP, page.intro_y);
        assert_eq!(setup_page(6).h - page.h, SETUP_ROW_H);
    }

    #[test]
    fn the_set_up_window_is_not_under_the_small_window() {
        // a 13-inch display, 1440 by 900, with its menu bar and a Dock below; the small window at the top centre
        let visible = Rect { x: 0.0, y: 80.0, w: 1440.0, h: 795.0 };
        let small = (480.0, 150.0);
        let (px, py) = panel_place(Corner::TopCentre, small, visible);
        let over = Rect { x: px, y: py, w: small.0, h: small.1 };
        let size = (SETUP_W, setup_page(5).h + TITLE_BAR);
        let (x, y) = setup_place(size, visible, Some(over));
        assert_eq!((x, y), (340.0, 83.0));
        assert!(y >= visible.y && y + size.1 <= over.y - MARGIN, "all of it is on the display, and below the small window");
        // wherever the small window was dragged to, and as the pill
        for corner in [Corner::TopLeft, Corner::TopRight] {
            let (px, py) = panel_place(corner, small, visible);
            let (_, y) = setup_place(size, visible, Some(Rect { x: px, y: py, w: small.0, h: small.1 }));
            assert!(y >= visible.y && y + size.1 <= py - MARGIN, "{corner:?}");
        }
        let (px, py) = panel_place(Corner::TopCentre, (132.0, 28.0), visible);
        let (_, y) = setup_place(size, visible, Some(Rect { x: px, y: py, w: 132.0, h: 28.0 }));
        assert_eq!(y + size.1, py - MARGIN, "right below the pill");
        // nothing in the way: at the top
        assert_eq!(setup_place(size, visible, None), (340.0, 245.0));
        // a wide display with the small window in a corner: it is not in the way
        let wide = Rect { x: 0.0, y: 0.0, w: 2560.0, h: 1415.0 };
        let (px, py) = panel_place(Corner::TopLeft, small, wide);
        assert_eq!(setup_place(size, wide, Some(Rect { x: px, y: py, w: small.0, h: small.1 })), (900.0, 785.0));
        // a display too low to have it below: beside the small window, if there is room for that
        let low = Rect { x: 0.0, y: 0.0, w: 2560.0, h: 700.0 };
        let (px, py) = panel_place(Corner::TopCentre, small, low);
        assert_eq!(setup_place(size, low, Some(Rect { x: px, y: py, w: small.0, h: small.1 })), (268.0, 70.0));
        let low = Rect { x: 0.0, y: 0.0, w: 1400.0, h: 700.0 };
        let (px, py) = panel_place(Corner::TopLeft, small, low);
        assert_eq!(setup_place(size, low, Some(Rect { x: px, y: py, w: small.0, h: small.1 })), (504.0, 70.0));
        // too low and too narrow: at the lower edge, on the display it was asked for
        let small_display = Rect { x: -1366.0, y: 0.0, w: 1366.0, h: 690.0 };
        let (px, py) = panel_place(Corner::TopCentre, small, small_display);
        assert_eq!(setup_place(size, small_display, Some(Rect { x: px, y: py, w: small.0, h: small.1 })), (-1063.0, 0.0));
    }

    #[test]
    fn whose_input_it_was() {
        let own = [Rect { x: 510.0, y: 743.0, w: 420.0, h: 120.0 }];
        let mouse = |x, y| Happened::Mouse { x, y };
        assert!(is_the_persons(mouse(100.0, 100.0), 0, &own, false));
        assert!(is_the_persons(Happened::Key, 0, &own, false));
        // synthetic input (the Driver's) is nobody's activity
        assert!(!is_the_persons(mouse(100.0, 100.0), 4242, &own, false));
        assert!(!is_the_persons(Happened::Key, 4242, &own, false));
        // the mouse over the app's own window, and keys typed into it
        assert!(!is_the_persons(mouse(600.0, 800.0), 0, &own, false));
        assert!(!is_the_persons(Happened::Key, 0, &own, true));
        assert!(is_the_persons(mouse(600.0, 800.0), 0, &[], true), "no window of its own is shown");
    }
}
