//! The two direct-manipulation editors: the trim timeline under the preview and the crop box
//! over it. Both lay out by proportion (`grow` by seconds or pixels), so nothing is measured
//! except to turn pointer travel back into seconds or pixels.

use rune::{Color, Cursor, Cx, Drag, El, Phase, Tx, col, el, row, text};
use rune_kit::Kit;

use super::{App, MIN_RANGE_SECS};
use crate::CropMargins;

/// The smallest picture, in source pixels, that the crop may leave.
const MIN_SIZE: u32 = 16;

/// A two-handled range over the whole video. Drag either handle to trim; press or drag
/// anywhere else to move the white preview marker.
pub fn timeline(s: &App, k: &Kit, cx: &mut Cx<App>) -> El {
    let duration = s.duration();
    let track_width = cx
        .layout_size("trim-track")
        .map_or(1.0, |[w, _]| w.max(1.0));
    let to_secs = move |points: f32| f64::from(points / track_width) * duration;
    let handle = |key: &'static str, start: bool| {
        let pin = if start {
            (Some(-6.0), None)
        } else {
            (None, Some(-6.0))
        };
        el().key(key)
            .pin(pin.0, Some(-14.0), pin.1, None)
            .size(12.0, 36.0)
            .radius(4.0)
            .fill(if s.trim_drag.is_some() {
                k.c.bg_accent
            } else {
                k.c.text_accent
            })
            .cursor(Cursor::ResizeColumn)
            .on_drag(move |s: &mut App, drag: &mut Drag, _: &mut Tx| {
                let mut range = (s.trim_start, s.trim_end);
                let started = drag_phase(&mut s.trim_drag, &mut range, drag);
                (s.trim_start, s.trim_end) = range;
                let Some((from, to)) = started else {
                    return s.schedule_preview(false);
                };
                let delta = to_secs(drag.dx);
                if start {
                    s.set_trim(from + delta, to);
                    s.playhead = s.trim_start;
                } else {
                    s.set_trim(from, to + delta);
                    s.playhead = (s.trim_end - MIN_RANGE_SECS).max(0.0);
                }
                s.schedule_preview(true);
            })
    };
    let selected = el()
        .grow((s.trim_end - s.trim_start) as f32)
        .h(14.0)
        .mt(-3.0)
        .radius(5.0)
        .fill(k.c.bg_accent.alpha(0.65))
        .child(handle("trim-start", true))
        .child(handle("trim-end", false));
    let spans = |before: f64, mid: El, after: f64| {
        row()
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .child(el().grow(before as f32))
            .child(mid)
            .child(el().grow(after as f32))
    };
    let marker = el().w(0.0).h_full().child(
        col()
            .pin(Some(-5.0), Some(-26.0), None, None)
            .w(10.0)
            .items_center()
            .child(el().size(10.0, 10.0).radius(5.0).fill(Color::WHITE))
            .child(el().size(2.0, 36.0).fill(Color::WHITE)),
    );
    let track = el()
        .key("trim-track")
        .w_full()
        .h(8.0)
        .radius(4.0)
        .fill(k.c.layer_03)
        .child(spans(s.trim_start, selected, duration - s.trim_end))
        .child(spans(s.playhead, marker, duration - s.playhead));
    col().key("timeline").w_full().h(54.0).px(10.0).pt(33.0).cursor(Cursor::Pointer)
        .help("Drag the handles to trim. Click or drag elsewhere to preview. ←/→ step 1 s (Shift: 10 s) · I/O set start/end")
        .on_drag(move |s: &mut App, drag: &mut Drag, _: &mut Tx| {
            s.playhead = to_secs(drag.x - 10.0).clamp(0.0, (s.duration() - MIN_RANGE_SECS).max(0.0));
            s.schedule_preview(drag.phase != Phase::Up);
        })
        .child(track)
}

/// Shades what the crop removes. While `editing`, the box moves by dragging inside it and
/// resizes from its edges and corners.
pub fn crop_overlay(s: &App, source: (u32, u32), editing: bool, cx: &mut Cx<App>) -> El {
    let (width, height) = source;
    let crop = s.settings.crop;
    let [shown_w, shown_h] = cx.layout_size("preview").unwrap_or([1.0, 1.0]);
    let scale = (
        width as f32 / shown_w.max(1.0),
        height as f32 / shown_h.max(1.0),
    );
    let shade = || el().fill(Color::BLACK.alpha(if editing { 0.6 } else { 0.75 }));
    let grab = |grab: Grab| {
        move |s: &mut App, drag: &mut Drag, _: &mut Tx| {
            if let Some(start) = drag_phase(&mut s.crop_drag, &mut s.settings.crop, drag) {
                let dx = (drag.dx * scale.0).round() as i64;
                let dy = (drag.dy * scale.1).round() as i64;
                s.settings.crop = drag_crop(start, grab, dx, dy, width, height);
            }
        }
    };
    let mut frame = col().grow((width - crop.left - crop.right) as f32).border(
        1.0,
        if editing {
            Color::WHITE.alpha(0.85)
        } else {
            Color::WHITE.alpha(0.5)
        },
    );
    if editing {
        frame = frame.cursor(Cursor::Move).on_drag(grab(Grab::MOVE));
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
                .cursor(match (x, y) {
                    (true, true) => Cursor::Crosshair,
                    (true, false) => Cursor::ResizeColumn,
                    _ => Cursor::ResizeRow,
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
        if s.crop_drag.is_some() {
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
        .radius(6.0)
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

/// Keeps a drag's starting value in `slot`: taken on press, dropped on release, and put back
/// into `value` when the drag was cancelled. Returns the starting value while the pointer moves.
fn drag_phase<T: Copy>(slot: &mut Option<T>, value: &mut T, drag: &Drag) -> Option<T> {
    match drag.phase {
        Phase::Down => *slot = Some(*value),
        Phase::Move => return *slot,
        Phase::Up => {
            if let Some(start) = slot.take()
                && drag.cancelled()
            {
                *value = start;
            }
        }
    }
    None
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
}
