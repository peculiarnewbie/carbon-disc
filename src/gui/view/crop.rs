//! The crop box over the preview. It shades what the crop removes; while editing, the box
//! moves by dragging inside it and resizes from its edges and corners. Like the timeline it
//! lays out by proportion (`grow` by source pixels).

use rune::{Color, Cursor, Cx, Drag as Pointer, El, Phase, Tx, col, el, row, text};

use crate::{
    CropMargins,
    gui::state::{App, Drag},
};

/// The smallest picture, in source pixels, that the crop may leave.
const MIN_SIZE: u32 = 16;

pub fn overlay(s: &App, source: (u32, u32), editing: bool, cx: &mut Cx<App>) -> El {
    let (width, height) = source;
    let crop = s.settings.crop;
    let [shown_w, shown_h] = cx.layout_size("preview").unwrap_or([1.0, 1.0]);
    let scale = (
        width as f32 / shown_w.max(1.0),
        height as f32 / shown_h.max(1.0),
    );
    let shade = || el().fill(Color::BLACK.alpha(if editing { 0.6 } else { 0.75 }));
    let grab = |grab: Grab| {
        move |s: &mut App, drag: &mut Pointer, tx: &mut Tx| {
            if let Some(start) = drag_crop_phase(s, drag) {
                let dx = (drag.dx * scale.0).round() as i64;
                let dy = (drag.dy * scale.1).round() as i64;
                s.settings.crop = drag_crop(start, grab, dx, dy, width, height);
                tx.instant();
            }
        }
    };
    let mut frame = col()
        .key("crop-box")
        .grow((width - crop.left - crop.right) as f32)
        .border(1.0, Color::WHITE.alpha(if editing { 0.85 } else { 0.5 }));
    if editing {
        frame = frame
            .label("Crop area")
            .cursor(Cursor::Move)
            .on_drag(grab(Grab::MOVE));
        for (left, top, right, bottom) in Grab::HANDLES {
            let edge = Grab {
                left,
                top,
                right,
                bottom,
            };
            let (x, y) = (left || right, top || bottom);
            let knob = el()
                .pin(
                    left.then_some(-6.0),
                    top.then_some(-6.0),
                    right.then_some(-6.0),
                    bottom.then_some(-6.0),
                )
                .w(if x { 12.0 } else { 0.0 })
                .h(if y { 12.0 } else { 0.0 })
                .cursor(match (left, top, right, bottom) {
                    (true, true, _, _) | (_, _, true, true) => Cursor::ResizeNwse,
                    (true, _, _, true) | (_, true, true, _) => Cursor::ResizeNesw,
                    _ if x => Cursor::ResizeEw,
                    _ => Cursor::ResizeNs,
                })
                .on_drag(grab(edge));
            // Edges stretch along their side; corners carry a visible knob.
            let knob = match (x, y) {
                (true, true) => knob
                    .center()
                    .child(el().size(8.0, 8.0).radius(2.0).fill(Color::WHITE)),
                (true, false) => knob.pin(
                    left.then_some(-6.0),
                    Some(8.0),
                    right.then_some(-6.0),
                    Some(8.0),
                ),
                _ => knob.pin(
                    Some(8.0),
                    top.then_some(-6.0),
                    Some(8.0),
                    bottom.then_some(-6.0),
                ),
            };
            frame = frame.child(knob);
        }
        if matches!(s.drag, Drag::Crop(_)) {
            let size = format!(
                "{} × {}",
                width - crop.left - crop.right,
                height - crop.top - crop.bottom
            );
            frame = frame.items_center().justify_end().pb(10.0).child(
                text(size)
                    .color(Color::WHITE)
                    .px(6.0)
                    .py(3.0)
                    .radius(4.0)
                    .fill(Color::BLACK.alpha(0.65)),
            );
        }
    }
    col()
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .child(shade().grow(crop.top as f32))
        .child(
            row()
                .grow((height - crop.top - crop.bottom) as f32)
                .child(shade().grow(crop.left as f32))
                .child(frame)
                .child(shade().grow(crop.right as f32)),
        )
        .child(shade().grow(crop.bottom as f32))
}

/// Tracks a crop drag in [`App::drag`]: remembers the crop on press, forgets it on release
/// (restoring it when the drag was cancelled), and returns it while the pointer moves.
fn drag_crop_phase(s: &mut App, drag: &Pointer) -> Option<CropMargins> {
    match (drag.phase, s.drag) {
        (Phase::Down, _) => {
            s.drag = Drag::Crop(s.settings.crop);
            None
        }
        (Phase::Move, Drag::Crop(from)) => Some(from),
        (Phase::Up, Drag::Crop(from)) => {
            s.drag = Drag::Idle;
            if drag.cancelled() {
                s.settings.crop = from;
            }
            None
        }
        _ => None,
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Grab {
    left: bool,
    top: bool,
    right: bool,
    bottom: bool,
}

impl Grab {
    const MOVE: Self = Self {
        left: true,
        top: true,
        right: true,
        bottom: true,
    };
    /// Four corners, then four edges, as `(left, top, right, bottom)`.
    const HANDLES: [(bool, bool, bool, bool); 8] = [
        (true, true, false, false),
        (false, true, true, false),
        (true, false, false, true),
        (false, false, true, true),
        (true, false, false, false),
        (false, true, false, false),
        (false, false, true, false),
        (false, false, false, true),
    ];
}

/// Applies a drag of `dx`/`dy` source pixels to the crop captured when the drag began.
fn drag_crop(
    start: CropMargins,
    grab: Grab,
    dx: i64,
    dy: i64,
    width: u32,
    height: u32,
) -> CropMargins {
    let (width, height, min) = (i64::from(width), i64::from(height), i64::from(MIN_SIZE));
    let (mut left, mut right) = (i64::from(start.left), i64::from(start.right));
    let (mut top, mut bottom) = (i64::from(start.top), i64::from(start.bottom));
    if grab == Grab::MOVE {
        let (box_width, box_height) = (width - left - right, height - top - bottom);
        left = (left + dx).clamp(0, width - box_width);
        right = width - box_width - left;
        top = (top + dy).clamp(0, height - box_height);
        bottom = height - box_height - top;
    } else {
        if grab.left {
            left = (left + dx).clamp(0, width - right - min);
        }
        if grab.right {
            right = (right - dx).clamp(0, width - left - min);
        }
        if grab.top {
            top = (top + dy).clamp(0, height - bottom - min);
        }
        if grab.bottom {
            bottom = (bottom - dy).clamp(0, height - top - min);
        }
    }
    let even = |value: i64| u32::try_from(value.max(0)).unwrap_or(0) & !1;
    CropMargins {
        top: even(top),
        bottom: even(bottom),
        left: even(left),
        right: even(right),
    }
}

/// Sets one crop margin from a typed or scrubbed value, leaving at least [`MIN_SIZE`]
/// pixels and keeping it even.
pub fn set_margin(crop: &mut CropMargins, side: usize, pixels: u32, size: (u32, u32)) {
    let (width, height) = size;
    let (margin, room) = match side {
        0 => (&mut crop.top, height.saturating_sub(crop.bottom + MIN_SIZE)),
        1 => (&mut crop.bottom, height.saturating_sub(crop.top + MIN_SIZE)),
        2 => (&mut crop.left, width.saturating_sub(crop.right + MIN_SIZE)),
        _ => (&mut crop.right, width.saturating_sub(crop.left + MIN_SIZE)),
    };
    *margin = pixels.min(room) & !1;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn margins(top: u32, bottom: u32, left: u32, right: u32) -> CropMargins {
        CropMargins {
            top,
            bottom,
            left,
            right,
        }
    }

    #[test]
    fn dragging_an_edge_moves_only_that_edge_and_stays_even() {
        let grab = Grab {
            top: true,
            ..Grab::default()
        };
        assert_eq!(
            drag_crop(CropMargins::ZERO, grab, 0, 141, 1920, 1080),
            margins(140, 0, 0, 0)
        );
    }

    #[test]
    fn edges_cannot_cross_or_leave_the_picture() {
        let grab = Grab {
            left: true,
            ..Grab::default()
        };
        assert_eq!(
            drag_crop(margins(0, 0, 0, 100), grab, 5000, 0, 1920, 1080),
            margins(0, 0, 1920 - 100 - 16, 100)
        );
        assert_eq!(
            drag_crop(margins(0, 0, 50, 0), grab, -500, 0, 1920, 1080),
            margins(0, 0, 0, 0)
        );
    }

    #[test]
    fn moving_keeps_the_box_size() {
        let moved = drag_crop(
            margins(100, 100, 200, 200),
            Grab::MOVE,
            -500,
            40,
            1920,
            1080,
        );
        assert_eq!(moved, margins(140, 60, 0, 400));
    }

    #[test]
    fn typed_margins_leave_room_and_stay_even() {
        let mut crop = margins(0, 1000, 0, 0);
        set_margin(&mut crop, 0, 999, (1920, 1080));
        assert_eq!(crop.top, 64);
    }
}
