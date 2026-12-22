//! The view: a function of [`App`]. Each part of the window lives in its own module; this one
//! holds the frame they sit in and the small pieces they share.

use rune::{Color, Cx, El, ScrollSpec, TextStyle, Tx, col, color::hex, el, row, text};
use rune_kit::{Kit, NumberField, NumberFieldState, PaletteSeed, Toast, ToastRegion};

use super::{
    notice::{self, Phase, Tone},
    state::{App, Encoders},
};

mod crop;
mod dialogs;
mod queue;
mod settings;
mod source;
mod timeline;

pub use timeline::arrow_step;

thread_local! {
    /// The dark and light kits, built once: deriving a palette isn't free.
    static KITS: [Kit; 2] = [
        Kit::from_palette(PaletteSeed {
            bg: hex("#f5f6fa").unwrap(),
            fg: hex("#1b1e2b").unwrap(),
            accent: hex("#7c3aed").unwrap(),
        }),
        Kit::from_palette(PaletteSeed {
            bg: hex("#12141c").unwrap(),
            fg: hex("#e2e8f0").unwrap(),
            accent: hex("#8b5cf6").unwrap(),
        }),
    ];
}

pub fn view(s: &App, cx: &mut Cx<App>) -> El {
    let dark = cx.system_dark();
    KITS.with(|kits| window(s, &kits[usize::from(dark)], cx))
}

fn window(s: &App, k: &Kit, cx: &mut Cx<App>) -> El {
    let mut layer = Vec::new();
    let page = col().gap(20.0).padding(18.0).w_full();
    let page = match &s.encoders {
        Encoders::Missing { program, checking } => page.child(source::setup(k, program, *checking)),
        _ => page
            .child(match &s.source {
                Some(source) => source::source(s, source, k, cx),
                None => source::empty_state(s, k),
            })
            .child(settings::settings(s, k, &mut layer)),
    };
    let main = col().grow(1.0).min_h(0.0).child(
        col()
            .key("page")
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .child(page),
    );
    let body = col()
        .h_full()
        .fill(k.c.bg_base)
        .child(source::toolbar(s, k))
        .child(
            row()
                .grow(1.0)
                .min_h(0.0)
                .child(main)
                .child(queue::queue(s, k)),
        );
    dialogs::dialogs(s, k, &mut layer);
    if s.drop_hover {
        layer.push(drop_overlay(k));
    }
    if let Some(toast) = toast(s, k) {
        layer.push(toast);
    }
    rune_kit::root(body, layer)
        .on_drop_files(|s: &mut App, files, tx| s.open_paths(files.to_vec(), tx))
        .on_drop_hover(|s: &mut App, over, _| s.drop_hover = over)
}

fn toast(s: &App, k: &Kit) -> Option<El> {
    let Phase::Shown { message, tone, .. } = &s.notice.phase else {
        return None;
    };
    let attempt = s.notice.attempt()?.0;
    let mut toast = Toast::new(format!("notice-{attempt}"), message.clone())
        .wrap_title(true)
        .closable()
        .on_close(|s: &mut App| {
            s.notice.step(notice::Event::Dismiss);
        });
    if *tone == Tone::Problem {
        toast = toast
            .role("alert")
            .progress(1.0)
            .progress_color(k.c.danger.icon);
    }
    Some(
        ToastRegion::new()
            .pin(None, None, Some(360.0), Some(96.0))
            .toast(toast.build(k))
            .build(k),
    )
}

fn drop_overlay(k: &Kit) -> El {
    col()
        .key("drop-overlay")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .padding(16.0)
        .fill(Color::BLACK.alpha(0.75))
        .child(
            col()
                .grow(1.0)
                .center()
                .gap(10.0)
                .radius(12.0)
                .border(2.0, k.c.bg_accent)
                .child(heading(k, "Drop to open", 26.0).color(Color::WHITE))
                .child(
                    text("One video opens for editing · several files or a folder are queued")
                        .font(k.ty.ui)
                        .color(Color::WHITE.alpha(0.75)),
                ),
        )
}

// ── Shared pieces ───────────────────────────────────────────────────────────────────────

pub(super) fn label(k: &Kit, value: impl Into<String>) -> El {
    text(value.into()).font(k.ty.ui).color(k.c.text_base)
}

pub(super) fn muted(k: &Kit, value: impl Into<String>) -> El {
    text(value.into()).font(k.ty.ui).color(k.c.text_muted)
}

pub(super) fn hint(k: &Kit, value: impl Into<String>) -> El {
    text(value.into())
        .font(k.ty.small)
        .color(k.c.text_muted)
        .wrap()
}

pub(super) fn error(k: &Kit, value: impl Into<String>) -> El {
    text(value.into())
        .font(k.ty.ui)
        .color(k.c.danger.icon)
        .wrap()
}

pub(super) fn heading(k: &Kit, value: impl Into<String>, size: f32) -> El {
    text(value.into())
        .font(TextStyle {
            size,
            ..k.ty.ui_medium
        })
        .color(k.c.text_base)
        .role("heading")
}

pub(super) fn panel(k: &Kit) -> El {
    col().fill(k.c.layer_01).border(1.0, k.c.border_base)
}

pub(super) fn spacer() -> El {
    el().grow(1.0)
}

/// A settings row: a fixed-width label beside its controls.
pub(super) fn field_row(k: &Kit, name: &str, controls: impl IntoIterator<Item = El>) -> El {
    row()
        .gap(8.0)
        .items_start()
        .child(muted(k, name).w(110.0).mt(5.0))
        .child(col().grow(1.0).min_w(0.0).gap(6.0).children(controls))
}

/// A whole-number field showing `value`, scrubbed by dragging sideways or typed, that calls
/// `apply` with each value it settles on.
pub(super) fn integer_field(
    k: &Kit,
    state: &NumberFieldState,
    access: fn(&mut App) -> &mut NumberFieldState,
    value: Option<u32>,
    range: (u32, u32),
    name: &str,
    apply: impl Fn(&mut App, Option<u32>, &mut Tx) + 'static,
) -> El {
    NumberField::new(state)
        .integer()
        .range(f64::from(range.0)..=f64::from(range.1))
        .allow_empty(value.is_none())
        .controlled_value(value.map(f64::from))
        .label(name)
        .scrub(true)
        .select_all_on_focus(true)
        .width(Some(90.0))
        .on_edit(access)
        .on_change_tx(move |s: &mut App, value: Option<f64>, tx: &mut Tx| {
            apply(s, value.map(|value| value.round() as u32), tx);
        })
        .build(k)
}
