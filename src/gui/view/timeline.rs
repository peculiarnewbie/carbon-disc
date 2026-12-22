//! The trim timeline under the preview: a two-handled range over the whole video with the
//! playhead on top. It lays out by proportion (`grow` by seconds), so nothing is measured
//! except to turn pointer travel back into seconds.
//!
//! Drag a handle to trim; press or drag anywhere else to move the playhead. Each handle and
//! the track are sliders to assistive technology and take arrow keys (Shift: ten times
//! further) when focused.

use rune::{Color, Cursor, Cx, Drag as Pointer, El, Key, KeyEvent, Phase, Tx, col, el, row};
use rune_kit::Kit;

use crate::gui::{
    format::timecode,
    state::{App, Drag, MIN_RANGE_SECS, Source, Trim},
};

const KEY_STEP: f64 = 1.0;

#[derive(Clone, Copy)]
enum Handle {
    Start,
    End,
}

pub fn timeline(s: &App, source: &Source, k: &Kit, cx: &mut Cx<App>) -> El {
    let duration = source.media.duration_secs;
    let trim = source.trim;
    let track_width = cx
        .layout_size("trim-track")
        .map_or(1.0, |[w, _]| w.max(1.0));
    let to_secs = move |points: f32| f64::from(points / track_width) * duration;
    let dragging = matches!(s.drag, Drag::Trim(_));

    let handle = |handle: Handle| {
        let (key, name, value) = match handle {
            Handle::Start => ("trim-start", "Clip start", trim.start),
            Handle::End => ("trim-end", "Clip end", trim.end),
        };
        let (left, right) = match handle {
            Handle::Start => (Some(-6.0), None),
            Handle::End => (None, Some(-6.0)),
        };
        el().key(key)
            .role("slider")
            .label(name)
            .range_value(value, 0.0, duration)
            .a11y_value(timecode(value, true))
            .focusable(true)
            .pin(left, Some(-14.0), right, None)
            .size(12.0, 36.0)
            .radius(4.0)
            .fill(if dragging {
                k.c.bg_accent
            } else {
                k.c.text_accent
            })
            .cursor(Cursor::ResizeColumn)
            .on_key(move |s: &mut App, event: &KeyEvent, tx: &mut Tx| {
                let Some(delta) = arrow_step(event) else {
                    return false;
                };
                let trim = s.trim();
                match handle {
                    Handle::Start => s.set_trim(trim.start + delta, trim.end),
                    Handle::End => s.set_trim(trim.start, trim.end + delta),
                }
                let at = match handle {
                    Handle::Start => s.trim().start,
                    Handle::End => (s.trim().end - MIN_RANGE_SECS).max(0.0),
                };
                s.seek(at, false, tx);
                true
            })
            .on_drag(move |s: &mut App, drag: &mut Pointer, tx: &mut Tx| {
                let Some(from) = drag_trim(s, drag) else {
                    let at = s.playhead();
                    return s.seek(at, false, tx);
                };
                let delta = to_secs(drag.dx);
                match handle {
                    Handle::Start => s.set_trim(from.start + delta, from.end),
                    Handle::End => s.set_trim(from.start, from.end + delta),
                }
                let at = match handle {
                    Handle::Start => s.trim().start,
                    Handle::End => (s.trim().end - MIN_RANGE_SECS).max(0.0),
                };
                s.seek(at, true, tx);
                tx.instant();
            })
    };
    let selected = el()
        .grow((trim.end - trim.start) as f32)
        .h(14.0)
        .mt(-3.0)
        .radius(5.0)
        .fill(k.c.bg_accent.alpha(0.65))
        .child(handle(Handle::Start))
        .child(handle(Handle::End));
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
            .child(
                el().size(10.0, 10.0)
                    .radius(5.0)
                    .fill(Color::WHITE)
                    .border(1.0, Color::BLACK.alpha(0.4)),
            )
            .child(el().size(2.0, 36.0).fill(Color::WHITE)),
    );
    let track = el()
        .key("trim-track")
        .w_full()
        .h(8.0)
        .radius(4.0)
        .fill(k.c.layer_03)
        .child(spans(trim.start, selected, duration - trim.end))
        .child(spans(source.playhead, marker, duration - source.playhead));
    col()
        .key("timeline")
        .role("slider")
        .label("Playhead")
        .range_value(source.playhead, 0.0, duration)
        .a11y_value(timecode(source.playhead, true))
        .focusable(true)
        .w_full()
        .h(54.0)
        .px(10.0)
        .pt(33.0)
        .cursor(Cursor::Pointer)
        .help("Drag the handles to trim. Click or drag elsewhere to preview. ←/→ step 1 s (Shift: 10 s) · I/O set start/end")
        .on_key(|s: &mut App, event: &KeyEvent, tx: &mut Tx| {
            let Some(delta) = arrow_step(event) else {
                return false;
            };
            let at = s.playhead() + delta;
            s.seek(at, false, tx);
            true
        })
        .on_drag(move |s: &mut App, drag: &mut Pointer, tx: &mut Tx| {
            s.seek(to_secs(drag.x - 10.0), drag.phase != Phase::Up, tx);
            tx.instant();
        })
        .child(track)
}

/// Seconds an arrow key moves a point in time, if `event` is one.
pub fn arrow_step(event: &KeyEvent) -> Option<f64> {
    let step = if event.mods.shift {
        KEY_STEP * 10.0
    } else {
        KEY_STEP
    };
    match event.key {
        Key::Left => Some(-step),
        Key::Right => Some(step),
        _ => None,
    }
}

/// Tracks a trim drag in [`App::drag`]: remembers the trim on press, forgets it on release
/// (restoring it when the drag was cancelled), and returns it while the pointer moves.
fn drag_trim(s: &mut App, drag: &Pointer) -> Option<Trim> {
    match (drag.phase, s.drag) {
        (Phase::Down, _) => {
            s.drag = Drag::Trim(s.trim());
            None
        }
        (Phase::Move, Drag::Trim(from)) => Some(from),
        (Phase::Up, Drag::Trim(from)) => {
            s.drag = Drag::Idle;
            if drag.cancelled() {
                s.set_trim(from.start, from.end);
            }
            None
        }
        _ => None,
    }
}
