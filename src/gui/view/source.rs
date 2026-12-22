//! The toolbar, the setup screen, and the open source: its facts, preview, timeline and the
//! range it encodes.

use std::{path::Path, rc::Rc};

use rune::{Color, Cursor, Cx, El, Icon, TextStyle, Tx, col, el, row, text};
use rune_kit::{Button, ButtonVariant, IconButton, Kit, NumberField, NumberFieldState, Spinner};

use super::{crop, error, heading, hint, muted, spacer, timeline};
use crate::gui::{
    format::{
        TimecodeCodec, bytes, display_aspect, file_name, install_command, parse_timecode, plural,
        timecode,
    },
    preview::Picture,
    state::{App, CropDetection, Probe, Source, Tab},
};

static MARK_IN: Icon = icon(
    "mark-in",
    r#"<path d="M5.5 3H3v10h2.5" stroke="currentColor" stroke-width="1.5" fill="none"/><path d="M7 5l6 3-6 3z" fill="currentColor"/>"#,
);
static MARK_OUT: Icon = icon(
    "mark-out",
    r#"<path d="M10.5 3H13v10h-2.5" stroke="currentColor" stroke-width="1.5" fill="none"/><path d="M9 5L3 8l6 3z" fill="currentColor"/>"#,
);
static FULL_RANGE: Icon = icon(
    "full-range",
    r#"<path d="M2 3v10M14 3v10M4 8h8M6.5 5.5L4 8l2.5 2.5M9.5 5.5L12 8l-2.5 2.5" stroke="currentColor" stroke-width="1.3" fill="none"/>"#,
);

/// The front-caliper brake disc, in its own colours. Rune draws an icon in its own colours
/// only when it spots `fill="#…"`, and `logo.svg` quotes its attributes with `'`.
static LOGO: std::sync::LazyLock<Icon> = std::sync::LazyLock::new(|| {
    let body = include_str!("../../../assets/logo.svg").replace('\'', "\"");
    Icon::svg("carbon-disc-logo", Box::leak(body.into_boxed_str()))
});

const fn icon(name: &'static str, body: &'static str) -> Icon {
    Icon {
        name,
        view: 16.0,
        body,
    }
}

pub fn toolbar(s: &App, k: &Kit) -> El {
    let blocker = s.batch_blocker();
    let batch = |name: &str, help: &'static str, press: fn(&mut App, &mut Tx)| {
        Button::new(name)
            .disabled(blocker.is_some())
            .help(blocker.unwrap_or(help))
            .on_press(press)
            .build(k)
    };
    row()
        .key("toolbar")
        .role("toolbar")
        .label("Carbon Disc")
        .px(14.0)
        .py(10.0)
        .gap(8.0)
        .center_y()
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_base)
        .child(
            rune::icon(&*LOGO, 18.0)
                .role("img")
                .label("Carbon Disc logo"),
        )
        .child(
            text("CARBON DISC")
                .font(TextStyle {
                    size: 17.0,
                    ..k.ty.ui_medium
                })
                .color(k.c.text_accent)
                .mr(8.0),
        )
        .child(
            Button::new("Open video…")
                .shortcut("Ctrl+O")
                .help("Open one video to trim, crop and encode")
                .on_press(App::open_dialog)
                .build(k)
                .key("open"),
        )
        .child(batch(
            "Queue files…",
            "Queue several videos using the current settings",
            App::queue_files_dialog,
        ))
        .child(batch(
            "Queue folder…",
            "Queue every video in a folder and its subfolders using the current settings",
            App::queue_folder_dialog,
        ))
        .child(spacer())
        .child(
            text(s.backend.clone())
                .font(k.ty.small)
                .color(k.c.text_muted),
        )
}

/// Instead of the editor when FFmpeg can't be found: what to install, and a way to look again.
pub fn setup(k: &Kit, program: &str, checking: bool) -> El {
    let command = install_command();
    col()
        .key("setup")
        .role("region")
        .label("Carbon Disc needs FFmpeg")
        .w_full()
        .pt(48.0)
        .gap(12.0)
        .items_center()
        .child(
            rune::icon(&*LOGO, 56.0)
                .role("img")
                .label("Carbon Disc logo")
                .mb(8.0),
        )
        .child(heading(k, "Carbon Disc needs FFmpeg", 24.0))
        .child(
            muted(
                k,
                "FFmpeg does the actual encoding. Install it with your package manager, then check again — or grab a prebuilt download, which already includes it.",
            )
            .wrap()
            .max_w(460.0),
        )
        .child(
            row()
                .mt(6.0)
                .gap(12.0)
                .center_y()
                .padding(12.0)
                .radius(8.0)
                .fill(k.c.layer_01)
                .border(1.0, k.c.border_base)
                .child(
                    text(command)
                        .font(k.ty.mono)
                        .color(k.c.text_base)
                        .key("install-command"),
                )
                .child(
                    Button::new("Copy")
                        .help("Copy the command to the clipboard")
                        .on_press(App::copy_install_command)
                        .build(k)
                        .key("copy-install"),
                ),
        )
        .children(cfg!(target_os = "linux").then(|| hint(k, "…or your distribution's package manager.")))
        .child(if checking {
            row()
                .mt(4.0)
                .gap(8.0)
                .center_y()
                .role("status")
                .child(Spinner::new().build(k))
                .child(muted(k, "Looking for FFmpeg…"))
        } else {
            Button::new("Check again")
                .variant(ButtonVariant::Submit)
                .on_press(App::recheck_tools)
                .build(k)
                .key("check-again")
                .mt(4.0)
        })
        .child(hint(k, format!("Looked for: {program}")))
        .child(hint(
            k,
            "If it was just installed and still is not found, restart Carbon Disc.",
        ))
}

pub fn empty_state(s: &App, k: &Kit) -> El {
    let zone = col()
        .key("open-zone")
        .h(260.0)
        .w_full()
        .center()
        .gap(10.0)
        .radius(10.0)
        .fill(k.c.layer_01)
        .border(
            1.5,
            if s.drop_hover {
                k.c.bg_accent
            } else {
                k.c.border_base
            },
        );
    match &s.probe {
        Probe::Running => zone
            .role("status")
            .label("Reading video")
            .child(Spinner::new().size(28.0).build(k))
            .child(muted(k, "Reading video…")),
        probe => zone
            .role("button")
            .label("Open a video")
            .focusable(true)
            .hover(k.c.hover)
            .cursor(Cursor::Pointer)
            .on_press(App::open_dialog)
            .child(heading(k, "Drop a video here", 22.0))
            .child(muted(k, "or click to browse (Ctrl+O)"))
            .child(hint(
                k,
                "Drop several files or a folder to queue them all with the settings below.",
            ))
            .children(match probe {
                Probe::Failed(problem) => {
                    Some(error(k, format!("Could not read that file: {problem}")))
                }
                _ => None,
            }),
    }
}

pub fn source(s: &App, source: &Source, k: &Kit, cx: &mut Cx<App>) -> El {
    let media = &source.media;
    let duration = media.duration_secs;
    let mut facts = vec![timecode(duration, false)];
    if let Some(video) = media.video_stream() {
        let (w, h) = (video.width.unwrap_or(0), video.height.unwrap_or(0));
        facts.push(format!("{w}×{h} {}", video.codec.to_uppercase()));
        if let Some(fps) = video.frame_rate_display() {
            facts.push(format!("{fps} fps"));
        }
    }
    let audio_count = media.audio_streams().count();
    facts.push(format!(
        "{audio_count} audio {}",
        plural(audio_count, "track")
    ));
    facts.push(
        media
            .format_name
            .split(',')
            .next()
            .unwrap_or("unknown")
            .to_uppercase(),
    );
    facts.push(bytes(media.size_bytes));
    let folder = media
        .path
        .parent()
        .unwrap_or(Path::new(""))
        .display()
        .to_string();
    let header = col()
        .gap(6.0)
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(heading(k, file_name(&media.path), 18.0))
                .children(matches!(s.probe, Probe::Running).then(|| Spinner::new().build(k))),
        )
        .child(muted(k, facts.join("  ·  ")))
        .child(hint(k, folder).truncate())
        .children(match &s.probe {
            Probe::Failed(problem) => {
                Some(error(k, format!("Could not open the new file: {problem}")))
            }
            _ => None,
        });
    if duration <= 0.1 {
        return header.child(muted(
            k,
            "This source has no usable duration, so it cannot be previewed or trimmed.",
        ));
    }
    header
        .child(tools(s, source, k))
        .child(picture(s, source, k, cx))
        .child(timeline::timeline(s, source, k, cx))
}

/// The row above the picture: crop tools and the playhead's time.
fn tools(s: &App, source: &Source, k: &Kit) -> El {
    let cropping = s.tab == Tab::Picture;
    let mut tools = row().gap(8.0).center_y().mt(10.0);
    if let Some((width, height)) = source.size() {
        tools = tools.child(
            Button::new(if cropping { "Done cropping" } else { "Crop" })
                .variant(if cropping {
                    ButtonVariant::Contrast
                } else {
                    ButtonVariant::Neutral
                })
                .help("Crop: drag the edges of the picture")
                .on_press(move |s: &mut App| {
                    s.tab = if cropping { Tab::Video } else { Tab::Picture }
                })
                .build(k)
                .key("crop-toggle"),
        );
        if cropping {
            let crop = s.settings.crop;
            let detecting = matches!(s.crop_detection, CropDetection::Running);
            tools = tools
                .child(
                    Button::new(if detecting {
                        "Detecting…"
                    } else {
                        "Detect black bars"
                    })
                    .disabled(detecting)
                    .help("Find letterbox or pillarbox bars and crop them")
                    .on_press(App::detect_crop)
                    .build(k),
                )
                .child(
                    Button::new("Reset")
                        .disabled(crop.is_zero())
                        .help("Remove the crop")
                        .on_press(|s: &mut App| s.settings.crop = crate::CropMargins::ZERO)
                        .build(k),
                )
                .child(
                    text(format!(
                        "{} × {}",
                        width - crop.left - crop.right,
                        height - crop.top - crop.bottom
                    ))
                    .font(k.ty.mono)
                    .color(k.c.text_muted),
                );
        }
    }
    tools
        .child(spacer())
        .children(
            (s.preview.loading() && s.preview.picture == Picture::Frame)
                .then(|| Spinner::new().build(k)),
        )
        .child(
            text(format!(
                "{} / {}",
                timecode(source.playhead, true),
                timecode(source.media.duration_secs, false)
            ))
            .font(k.ty.mono)
            .color(k.c.text_muted)
            .role("status")
            .label("Playhead"),
        )
}

fn picture(s: &App, source: &Source, k: &Kit, cx: &mut Cx<App>) -> El {
    // A fixed-ratio box, so the layout doesn't jump while frames load.
    let aspect = display_aspect(&source.media) as f32;
    // Leave room for the timeline and the settings below without scrolling.
    let max_height = (cx.window_size().1 * 0.38).clamp(180.0, 440.0);
    let mut picture = el()
        .key("preview")
        .role("img")
        .label(format!("Frame at {}", timecode(source.playhead, true)))
        .self_center()
        .aspect_fit(aspect)
        .max_h(max_height)
        .radius(6.0)
        .clip_rounded(6.0)
        .fill(Color::BLACK)
        .center();
    if s.preview.picture == Picture::Frame {
        picture = picture.pixels(&s.pixels);
    }
    let cropping = s.tab == Tab::Picture;
    if let Some(size) = source.size()
        && (cropping || !s.settings.crop.is_zero())
    {
        picture = picture.child(crop::overlay(s, size, cropping, cx));
    }
    match &s.preview.picture {
        Picture::Blank if s.preview.loading() => {
            picture.child(Spinner::new().size(28.0).color(Color::WHITE).build(k))
        }
        Picture::Failed(problem) => picture.child(
            error(k, format!("Preview unavailable: {problem}"))
                .max_w(420.0)
                .padding(12.0),
        ),
        _ => picture,
    }
}

/// The range the encode covers: start and end (typed, scrubbed or marked at the playhead) and
/// the clip's length. Sits at the end of the preset row.
pub fn range_controls(s: &App, source: &Source, k: &Kit) -> El {
    let duration = source.media.duration_secs;
    let codec = Rc::new(TimecodeCodec { max: duration });
    let time_field = |state: &NumberFieldState,
                      access: fn(&mut App) -> &mut NumberFieldState,
                      value: f64,
                      name: &str,
                      apply: fn(&mut App, f64, &mut Tx)| {
        NumberField::new(state)
            .codec_shared(codec.clone())
            .controlled_text(Some(&timecode(value, true)))
            .label(name)
            .scrub(true)
            .scrub_rate(3.0)
            .width(Some(120.0))
            .on_edit(access)
            .on_change_text_tx(move |s: &mut App, text: Option<&str>, tx: &mut Tx| {
                if let Some(seconds) = text.and_then(parse_timecode) {
                    apply(s, seconds, tx);
                }
            })
            .build(k)
    };
    let icon_button = |icon: &'static Icon,
                       name: &str,
                       key: &str,
                       enabled: bool,
                       press: fn(&mut App, &mut Tx)| {
        IconButton::new(icon)
            .label(name)
            .help(name)
            .disabled(!enabled)
            .on_press(press)
            .build(k)
            .key(key)
    };
    let trimmed = source.trimmed();
    row()
        .key("range")
        .role("group")
        .label("Range")
        .gap(6.0)
        .center_y()
        .child(muted(k, "Start"))
        .child(time_field(
            &s.controls.start,
            |s| &mut s.controls.start,
            source.trim.start,
            "Clip start",
            |s, start, tx| {
                s.set_trim(start, s.trim().end);
                let start = s.trim().start;
                s.seek(start, true, tx);
            },
        ))
        .child(icon_button(
            &MARK_IN,
            "Start the clip at the current frame (I)",
            "mark-in",
            true,
            |s, _| s.mark_in(),
        ))
        .child(muted(k, "End").ml(10.0))
        .child(time_field(
            &s.controls.end,
            |s| &mut s.controls.end,
            source.trim.end,
            "Clip end",
            |s, end, tx| {
                s.set_trim(s.trim().start, end);
                let end = s.trim().end;
                s.seek(end, true, tx);
            },
        ))
        .child(icon_button(
            &MARK_OUT,
            "End the clip at the current frame (O)",
            "mark-out",
            true,
            |s, _| s.mark_out(),
        ))
        .child(muted(k, "Length").ml(10.0))
        .child(
            text(timecode(source.trim.end - source.trim.start, false))
                .key("clip-length")
                .color(if trimmed {
                    k.c.text_accent
                } else {
                    k.c.text_base
                }),
        )
        .child(icon_button(
            &FULL_RANGE,
            "Use the whole video",
            "full-range",
            trimmed,
            |s, _| {
                let end = s.duration();
                s.set_trim(0.0, end)
            },
        ))
}
