use std::path::Path;

use rune::{
    Color, Cx, El, FileDialogOptions, Icon, ScrollSpec, TextEdit, TextStyle, Tx, col, color::hex,
    el, row, text,
};
use rune_kit::{
    Badge, Button, ButtonVariant, Checkbox, Dialog, IconButton, IconButtonVariant, Kit, Menu,
    MenuItem, PaletteSeed, Progress, SegmentedControl, Select, Spinner, State, TextInput,
};

use super::{
    AUDIO_BITRATES, App, PendingAdd, RESOLUTION_LIMITS, Status, Tab, bytes, editors, file_name,
    format_eta, format_timecode, parse_timecode, plural, reveal, scaled_dimensions, source_size,
};
use crate::{
    EncodeRange, EncodeSettings,
    model::{AudioEncoder, Container, EncoderSpeed, Preset, VideoEncoder},
    queue::{Command, JobSnapshot, JobState},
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
static MORE: Icon = icon(
    "more",
    r#"<path d="M3 4.5h10M3 8h10M3 11.5h10" stroke="currentColor" stroke-width="1.3"/>"#,
);

const fn icon(name: &'static str, body: &'static str) -> Icon {
    Icon {
        name,
        view: 16.0,
        body,
    }
}

pub fn view(s: &App, cx: &mut Cx<App>) -> El {
    let k = &Kit::from_palette(PaletteSeed {
        bg: hex("#12141c").unwrap(),
        fg: hex("#e2e8f0").unwrap(),
        accent: hex("#8b5cf6").unwrap(),
    });
    let mut layer = Vec::new();
    let mut page = col().gap(20.0).padding(18.0).w_full();
    if s.media.is_some() {
        page = page.child(source(s, k, cx));
    } else {
        page = page.child(empty_state(s, k));
    }
    let main = col()
        .grow(1.0)
        .min_h(0.0)
        .child(
            col()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(page.child(settings(s, k, &mut layer))),
        )
        .child(action_bar(s, k));
    let body = col()
        .h_full()
        .fill(k.c.bg_base)
        .child(toolbar(s, k))
        .child(row().grow(1.0).min_h(0.0).child(main).child(queue(s, k)));
    dialogs(s, k, &mut layer);
    if s.drop_hover {
        layer.push(drop_overlay(k));
    }
    rune_kit::root(body, layer)
        .on_drop_files(|s: &mut App, files, _| s.handle_dropped(files))
        .on_drop_hover(|s: &mut App, over, _| s.drop_hover = over)
}

fn label(k: &Kit, value: impl Into<String>) -> El {
    text(value.into()).font(k.ty.ui).color(k.c.text_base)
}

fn muted(k: &Kit, value: impl Into<String>) -> El {
    text(value.into()).font(k.ty.ui).color(k.c.text_muted)
}

fn hint(k: &Kit, value: impl Into<String>) -> El {
    text(value.into())
        .font(k.ty.small)
        .color(k.c.text_muted)
        .wrap()
}

fn error(k: &Kit, value: impl Into<String>) -> El {
    text(value.into())
        .font(k.ty.ui)
        .color(k.c.danger.icon)
        .wrap()
}

fn heading(k: &Kit, value: impl Into<String>, size: f32) -> El {
    text(value.into())
        .font(TextStyle {
            size,
            ..k.ty.ui_medium
        })
        .color(k.c.text_base)
}

fn panel(k: &Kit) -> El {
    col().fill(k.c.layer_01).border(1.0, k.c.border_base)
}

/// A settings row: a fixed-width label beside its controls.
fn field_row(k: &Kit, name: &str, controls: impl IntoIterator<Item = El>) -> El {
    row()
        .gap(8.0)
        .items_start()
        .child(muted(k, name).w(110.0).mt(5.0))
        .child(col().grow(1.0).gap(6.0).children(controls))
}

/// A text field for a number other controls also change: `apply` runs on each edit that
/// parses, and the field shows the value again once it loses focus.
fn number_field(
    k: &Kit,
    edit: &TextEdit,
    access: fn(&mut App) -> &mut TextEdit,
    width: f32,
    apply: impl Fn(&mut App, &str) + 'static,
) -> El {
    TextInput::new(edit)
        .width(Some(width))
        .on_edit(access)
        .on_change(move |s: &mut App, _| {
            let text = access(s).text.clone();
            apply(s, &text);
        })
        .build(k)
}

/// A segmented control over `options`, picking with `pick`; `disabled` greys some out.
fn segments<T: Copy + PartialEq + 'static>(
    k: &Kit,
    options: &'static [T],
    current: T,
    name: fn(T) -> &'static str,
    disabled: impl Fn(T) -> bool,
    pick: fn(&mut App, T),
) -> El {
    let labels: Vec<_> = options.iter().map(|option| name(*option)).collect();
    let mut control =
        SegmentedControl::new(&labels, options.iter().position(|o| *o == current)).fit();
    for (index, option) in options.iter().enumerate() {
        if disabled(*option) {
            control = control.segment_state(index, State::Disabled);
        }
    }
    let blocked: Vec<bool> = options.iter().map(|option| disabled(*option)).collect();
    control
        .on_pick(move |s: &mut App, index, _| {
            if !blocked[index] {
                pick(s, options[index]);
            }
        })
        .build(k)
        .self_start()
}

fn toolbar(s: &App, k: &Kit) -> El {
    let blocker = s.batch_blocker();
    row()
        .px(14.0)
        .py(10.0)
        .gap(8.0)
        .center_y()
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_base)
        .child(
            text("○  CARBON DISC")
                .font(TextStyle {
                    size: 17.0,
                    ..k.ty.ui_medium
                })
                .color(k.c.text_accent)
                .mr(8.0),
        )
        .child(
            Button::new("Open video…")
                .help("Open one video to trim, crop and encode (Ctrl+O)")
                .on_press_tx(|s: &mut App, tx| s.open_source(tx))
                .build(k),
        )
        .child(
            Button::new("Queue folder…")
                .disabled(blocker.is_some())
                .help(blocker.unwrap_or(
                    "Queue every video in a folder and its subfolders using the current settings",
                ))
                .on_press_tx(|s: &mut App, tx| s.queue_folder_dialog(tx))
                .build(k),
        )
        .child(el().grow(1.0))
        .child(
            text(s.backend.clone())
                .font(k.ty.small)
                .color(k.c.text_muted),
        )
}

fn empty_state(s: &App, k: &Kit) -> El {
    let mut zone = col()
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
    if s.probing {
        return zone
            .child(Spinner::new().size(28.0).build(k))
            .child(muted(k, "Reading video…"));
    }
    zone = zone
        .hover(k.c.hover)
        .cursor(rune::Cursor::Pointer)
        .on_press_tx(|s: &mut App, tx| s.open_source(tx))
        .child(heading(k, "Drop a video here", 22.0))
        .child(muted(k, "or click to browse"))
        .child(hint(
            k,
            "Drop several files or a folder to queue them all with the settings below.",
        ));
    if let Some(problem) = &s.probe_error {
        zone = zone.child(error(k, format!("Could not read that file: {problem}")));
    }
    zone
}

fn source(s: &App, k: &Kit, cx: &mut Cx<App>) -> El {
    let Some(media) = &s.media else { return el() };
    let duration = media.duration_secs;
    let video = media.video_stream();
    let mut facts = vec![format_timecode(duration, false)];
    if let Some(video) = video {
        let (w, h) = (video.width.unwrap_or(0), video.height.unwrap_or(0));
        facts.push(format!("{w}×{h} {}", video.codec.to_uppercase()));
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
    let section = col()
        .gap(6.0)
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(heading(k, file_name(&media.path), 18.0))
                .children(s.probing.then(|| Spinner::new().build(k))),
        )
        .child(muted(k, facts.join("  ·  ")))
        .child(hint(k, folder).truncate())
        .children(
            s.probe_error
                .as_ref()
                .map(|e| error(k, format!("Could not open the new file: {e}"))),
        );
    if duration <= 0.1 {
        return section.child(muted(
            k,
            "This source has no usable duration, so it cannot be previewed or trimmed.",
        ));
    }
    let size = source_size(media);
    let cropping = s.tab == Tab::Picture;
    let mut tools = row().gap(8.0).center_y().mt(10.0);
    if let Some((width, height)) = size {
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
                .build(k),
        );
        if cropping {
            let crop = s.settings.crop;
            tools = tools
                .child(
                    Button::new(if s.detecting_crop {
                        "Detecting…"
                    } else {
                        "Detect black bars"
                    })
                    .disabled(s.detecting_crop)
                    .help("Find letterbox or pillarbox bars and crop them")
                    .on_press(|s: &mut App| s.detect_crop())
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
    tools = tools
        .child(el().grow(1.0))
        .children((s.preview_loading && s.has_preview).then(|| Spinner::new().build(k)))
        .child(
            text(format!(
                "{} / {}",
                format_timecode(s.playhead, true),
                format_timecode(duration, false)
            ))
            .font(k.ty.mono)
            .color(k.c.text_muted),
        );

    // A fixed-ratio box, so the layout doesn't jump while frames load.
    let aspect = video
        .and_then(|v| Some(v.width? as f32 / v.height?.max(1) as f32))
        .filter(|aspect| aspect.is_finite() && *aspect > 0.1)
        .unwrap_or(16.0 / 9.0);
    let mut preview = el()
        .key("preview")
        .self_center()
        .aspect_fit(aspect)
        .max_h(440.0)
        .radius(6.0)
        .fill(Color::BLACK)
        .center();
    if s.has_preview {
        preview = preview.pixels(&s.preview);
    }
    if let Some(size) = size
        && (cropping || !s.settings.crop.is_zero())
    {
        preview = preview.child(editors::crop_overlay(s, size, cropping, cx));
    }
    if s.preview_loading && !s.has_preview {
        preview = preview.child(Spinner::new().size(28.0).color(Color::WHITE).build(k));
    } else if let Some(problem) = &s.preview_error {
        preview = preview.child(error(k, format!("Preview unavailable: {problem}")));
    }

    let trimmed = s.trim_start > 0.0 || s.trim_end < duration - 0.05;
    let icon_button = |icon: &'static Icon, name: &str, enabled: bool, press: fn(&mut App)| {
        IconButton::new(icon)
            .label(name)
            .help(name)
            .disabled(!enabled)
            .on_press(press)
            .build(k)
    };
    let trim_row = row()
        .gap(8.0)
        .center_y()
        .child(muted(k, "Start"))
        .child(number_field(
            k,
            &s.fields.start,
            |s| &mut s.fields.start,
            130.0,
            |s, value| {
                if let Some(start) = parse_timecode(value) {
                    s.set_trim(start, s.trim_end);
                    s.seek(s.trim_start)
                }
            },
        ))
        .child(icon_button(
            &MARK_IN,
            "Start the clip at the current frame (I)",
            true,
            App::set_start_at_playhead,
        ))
        .child(muted(k, "End").ml(14.0))
        .child(number_field(
            k,
            &s.fields.end,
            |s| &mut s.fields.end,
            130.0,
            |s, value| {
                if let Some(end) = parse_timecode(value) {
                    s.set_trim(s.trim_start, end);
                    s.seek(s.trim_end)
                }
            },
        ))
        .child(icon_button(
            &MARK_OUT,
            "End the clip at the current frame (O)",
            true,
            App::set_end_at_playhead,
        ))
        .child(muted(k, "Length").ml(14.0))
        .child(
            text(format_timecode(s.trim_end - s.trim_start, false)).color(if trimmed {
                k.c.text_accent
            } else {
                k.c.text_base
            }),
        )
        .child(icon_button(
            &FULL_RANGE,
            "Use the whole video",
            trimmed,
            |s| s.set_trim(0.0, s.duration()),
        ));
    section
        .child(tools)
        .child(preview)
        .child(editors::timeline(s, k, cx))
        .child(trim_row)
}

fn settings(s: &App, k: &Kit, layer: &mut Vec<El>) -> El {
    let tracks = s
        .media
        .as_ref()
        .map(|m| m.audio_streams().count())
        .unwrap_or(0);
    let audio = if tracks > 0 {
        format!("Audio  {}/{tracks}", s.audio_tracks.len())
    } else {
        "Audio".into()
    };
    let tabs = [
        (Tab::Video, "Video".to_owned()),
        (Tab::Audio, audio),
        (Tab::Picture, "Size & crop".to_owned()),
    ];
    let labels: Vec<_> = tabs.iter().map(|(_, name)| name.clone()).collect();
    let content = match s.tab {
        Tab::Video => video_settings(s, k, layer),
        Tab::Audio => audio_settings(s, k, layer),
        Tab::Picture => picture_settings(s, k, layer),
    };
    col().gap(12.0).child(preset_bar(s, k, layer)).child(
        panel(k)
            .radius(8.0)
            .padding(16.0)
            .gap(14.0)
            .child(
                SegmentedControl::new(&labels, tabs.iter().position(|(tab, _)| *tab == s.tab))
                    .fit()
                    .on_pick(|s: &mut App, index, _| {
                        s.tab = [Tab::Video, Tab::Audio, Tab::Picture][index]
                    })
                    .build(k),
            )
            .children(content),
    )
}

fn preset_bar(s: &App, k: &Kit, layer: &mut Vec<El>) -> El {
    let mut options: Vec<(&str, &str)> =
        Preset::ALL.iter().map(|p| ("Built in", p.name())).collect();
    options.extend(
        s.custom_presets
            .iter()
            .map(|p| ("Your presets", p.name.as_str())),
    );
    let current = s
        .custom_preset
        .clone()
        .unwrap_or_else(|| s.preset.name().to_owned());
    let picker = Select::grouped("preset", &options)
        .width(220.0)
        .current(Some(&current))
        .open(s.open_menu == Some("preset"))
        .on_toggle(|s: &mut App| s.toggle_menu("preset"))
        .on_close(|s: &mut App| s.open_menu = None)
        .on_choose(|s: &mut App, name: &str, _: &mut Tx| {
            s.open_menu = None;
            if let Some(preset) = Preset::ALL.into_iter().find(|p| p.name() == name) {
                s.preset = preset;
                s.custom_preset = None;
                s.apply_settings(preset.settings());
            } else if let Some(custom) = s.custom_presets.iter().find(|p| p.name == name) {
                let settings = custom.settings.clone();
                s.custom_preset = Some(name.to_owned());
                s.apply_settings(settings);
            }
        })
        .build(k, layer);
    let menu_button = IconButton::new(&MORE)
        .label("Preset actions")
        .variant(IconButtonVariant::Ghost)
        .on_press(|s: &mut App| s.toggle_menu("preset-actions"))
        .build(k);
    let menu = Menu::new("preset-actions")
        .trigger(menu_button)
        .open(s.open_menu == Some("preset-actions"))
        .on_close(|s: &mut App| s.open_menu = None)
        .item(
            MenuItem::new("Delete this preset")
                .disabled(s.custom_preset.is_none())
                .danger(true)
                .on_select(|s: &mut App| {
                    s.open_menu = None;
                    s.delete_preset()
                }),
        )
        .separator()
        .item(
            MenuItem::new("Import presets…").on_select_tx(|s: &mut App, tx| {
                s.open_menu = None;
                let options = FileDialogOptions::default().filter("Carbon Disc presets", &["json"]);
                tx.open_file(options, |s: &mut App, result, _| match result {
                    Ok(Some(path)) => s.import_presets(&path),
                    Ok(None) => {}
                    Err(problem) => s.status = Some(Status::Error(problem.to_string())),
                });
            }),
        )
        .item(
            MenuItem::new("Export your presets…")
                .disabled(s.custom_presets.is_empty())
                .on_select_tx(|s: &mut App, tx| {
                    s.open_menu = None;
                    let options = FileDialogOptions {
                        file_name: Some("carbon-disc-presets.json".into()),
                        ..Default::default()
                    }
                    .filter("Carbon Disc presets", &["json"]);
                    tx.save_file(options, |s: &mut App, result, _| {
                        s.status = match result {
                            Ok(Some(path)) => Some(
                                match crate::persistence::export_presets(&path, &s.custom_presets) {
                                    Ok(()) => Status::Info(format!(
                                        "Exported presets to {}",
                                        path.display()
                                    )),
                                    Err(problem) => {
                                        Status::Error(format!("Export failed: {problem}"))
                                    }
                                },
                            ),
                            Ok(None) => return,
                            Err(problem) => Some(Status::Error(problem.to_string())),
                        };
                    });
                }),
        )
        .build(k, layer);
    let modified = s.preset_modified();
    let description = s
        .current_custom_preset()
        .map_or(s.preset.description(), |p| p.description.as_str());
    let summary = settings_summary(&s.settings);
    col()
        .gap(6.0)
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(heading(k, "Preset", 15.0).mr(4.0))
                .child(picker)
                .children(modified.then(|| Badge::new("Modified").build(k)))
                .children(modified.then(|| {
                    Button::new("Revert")
                        .help("Discard your changes and go back to the preset's settings")
                        .on_press(|s: &mut App| s.apply_settings(s.base_settings()))
                        .build(k)
                }))
                .child(
                    Button::new("Save as preset…")
                        .help("Save the current settings so you can pick them next time")
                        .on_press(|s: &mut App| {
                            let preset = s.current_custom_preset();
                            let mut name = TextEdit::new(preset.map_or("", |p| p.name.as_str()));
                            name.focused = true;
                            let description =
                                TextEdit::new(preset.map_or("", |p| p.description.as_str()));
                            s.preset_dialog = Some((name, description));
                        })
                        .build(k),
                )
                .child(menu),
        )
        .child(muted(
            k,
            if description.is_empty() {
                summary
            } else {
                format!("{description}  ·  {summary}")
            },
        ))
}

fn video_settings(s: &App, k: &Kit, layer: &mut Vec<El>) -> Vec<El> {
    let encoder = s.settings.video_encoder;
    let encoder_row = match (&s.capabilities, &s.capability_error) {
        (Some(capabilities), _) => {
            let labels: Vec<_> = capabilities
                .video_encoders
                .iter()
                .map(|e| encoder_label(*e))
                .collect();
            let encoders = capabilities.video_encoders.clone();
            let picker = Select::new("video-encoder", &labels)
                .width(260.0)
                .current(Some(&encoder_label(encoder)))
                .open(s.open_menu == Some("video-encoder"))
                .on_toggle(|s: &mut App| s.toggle_menu("video-encoder"))
                .on_close(|s: &mut App| s.open_menu = None)
                .on_choose(move |s: &mut App, name: &str, _: &mut Tx| {
                    s.open_menu = None;
                    if let Some(encoder) = encoders.iter().find(|e| encoder_label(**e) == name) {
                        s.settings.video_encoder = *encoder;
                        s.reconcile_formats();
                    }
                })
                .build(k, layer);
            let note = if !capabilities.video_encoders.contains(&encoder) {
                Some(error(
                    k,
                    "Not available on this machine. Pick another encoder.",
                ))
            } else {
                encoder
                    .is_hardware()
                    .then(|| hint(k, "⚡ Hardware encoder: much faster, slightly larger files"))
            };
            vec![picker].into_iter().chain(note).collect()
        }
        (None, Some(problem)) => vec![error(k, format!("Encoder detection failed: {problem}"))],
        (None, None) => vec![
            row()
                .gap(8.0)
                .center_y()
                .child(Spinner::new().build(k))
                .child(muted(k, "Detecting encoders…")),
        ],
    };
    let range = encoder.quality_range();
    vec![
        field_row(k, "Encoder", encoder_row),
        field_row(
            k,
            "Quality",
            [
                row()
                    .gap(8.0)
                    .center_y()
                    .child(number_field(
                        k,
                        &s.fields.quality,
                        |s| &mut s.fields.quality,
                        80.0,
                        |s, value| {
                            let range = s.settings.video_encoder.quality_range();
                            if let Ok(quality) = value.trim().parse() {
                                s.settings.quality = (*range.start()).max(quality).min(*range.end())
                            }
                        },
                    ))
                    .child(muted(k, format!("{}–{}", range.start(), range.end()))),
                hint(
                    k,
                    if encoder.higher_quality_is_better() {
                        "Higher = better picture, bigger file"
                    } else {
                        "Lower = better picture, bigger file. Around 18–24 suits most videos."
                    },
                ),
            ],
        ),
        field_row(
            k,
            "Speed",
            [
                segments(
                    k,
                    &EncoderSpeed::ALL,
                    s.settings.speed,
                    EncoderSpeed::display_name,
                    |_| false,
                    |s, speed| s.settings.speed = speed,
                ),
                hint(k, "Slower encodes make smaller files at the same quality"),
            ],
        ),
        field_row(
            k,
            "Format",
            [
                segments(
                    k,
                    &Container::ALL,
                    s.settings.container,
                    Container::display_name,
                    |container| !container.supports_video(encoder),
                    |s, container| {
                        s.settings.container = container;
                        s.reconcile_formats()
                    },
                ),
                hint(k, "WebM needs VP9 or AV1 video"),
            ],
        ),
    ]
}

fn audio_settings(s: &App, k: &Kit, layer: &mut Vec<El>) -> Vec<El> {
    let tracks: Vec<_> = s.media.iter().flat_map(|m| m.audio_streams()).collect();
    let mut rows = Vec::new();
    if s.media.is_none() {
        rows.push(muted(
            k,
            "Open a video to choose its audio tracks. Queued files keep their first audio track.",
        ));
    } else if tracks.is_empty() {
        rows.push(muted(k, "This video has no audio."));
    }
    for (number, track) in tracks.iter().enumerate() {
        let index = track.index;
        let mut name = format!(
            "{}.  {}",
            number + 1,
            language_name(track.language.as_deref())
        );
        if let Some(title) = &track.title {
            name.push_str(&format!(" — {title}"));
        }
        rows.push(
            Checkbox::new(s.audio_tracks.contains(&index))
                .label(name)
                .description(format!(
                    "{} · {}",
                    track.codec.to_uppercase(),
                    channel_layout(track.channels)
                ))
                .on_toggle(move |s: &mut App| {
                    if !s.audio_tracks.remove(&index) {
                        s.audio_tracks.insert(index);
                    }
                })
                .build(k),
        );
    }
    if tracks.len() > 1 {
        let all: Vec<u32> = tracks.iter().map(|t| t.index).collect();
        rows.push(
            row()
                .gap(8.0)
                .child(
                    Button::new("Select all")
                        .on_press(move |s: &mut App| s.audio_tracks.extend(&all))
                        .build(k),
                )
                .child(
                    Button::new("Select none")
                        .on_press(|s: &mut App| s.audio_tracks.clear())
                        .build(k),
                ),
        );
    }
    if s.media.is_some() && !tracks.is_empty() && s.audio_tracks.is_empty() {
        rows.push(error(k, "No tracks selected: the output will be silent."));
    }
    let container = s.settings.container;
    let bitrates: Vec<_> = AUDIO_BITRATES.iter().map(|b| format!("{b} kb/s")).collect();
    vec![
        field_row(k, "Tracks", rows),
        field_row(
            k,
            "Codec",
            [
                segments(
                    k,
                    &AudioEncoder::ALL,
                    s.settings.audio_encoder,
                    AudioEncoder::display_name,
                    |encoder| !container.supports_audio(encoder),
                    |s, encoder| s.settings.audio_encoder = encoder,
                ),
                hint(
                    k,
                    match s.settings.audio_encoder {
                        AudioEncoder::Aac => "AAC plays everywhere",
                        AudioEncoder::Opus => "Opus sounds better at the same bitrate",
                        AudioEncoder::Copy => "Keeps the original audio untouched",
                    },
                ),
            ],
        ),
        field_row(
            k,
            "Bitrate",
            [Select::new("audio-bitrate", &bitrates)
                .width(140.0)
                .current(Some(&format!("{} kb/s", s.settings.audio_bitrate_kbps)))
                .disabled(s.settings.audio_encoder == AudioEncoder::Copy)
                .open(s.open_menu == Some("audio-bitrate"))
                .on_toggle(|s: &mut App| s.toggle_menu("audio-bitrate"))
                .on_close(|s: &mut App| s.open_menu = None)
                .on_choose(|s: &mut App, name: &str, _: &mut Tx| {
                    s.open_menu = None;
                    if let Some(bitrate) = name.split(' ').next().and_then(|n| n.parse().ok()) {
                        s.settings.audio_bitrate_kbps = bitrate;
                    }
                })
                .build(k, layer)],
        ),
    ]
}

fn picture_settings(s: &App, k: &Kit, layer: &mut Vec<El>) -> Vec<El> {
    let source = s.media.as_ref().and_then(source_size);
    let current = (s.settings.max_width, s.settings.max_height);
    let limits: Vec<_> = RESOLUTION_LIMITS
        .iter()
        .filter(|(_, w, h)| source.is_none_or(|(sw, sh)| *w < sw || *h < sh))
        .collect();
    let mut labels = vec!["Same as source".to_owned()];
    labels.extend(limits.iter().map(|(name, _, _)| format!("Up to {name}")));
    labels.push("Custom…".into());
    let selected = match current {
        (None, None) => labels[0].clone(),
        _ => RESOLUTION_LIMITS
            .iter()
            .find(|(_, w, h)| current == (Some(*w), Some(*h)))
            .map_or_else(
                || "Custom…".to_owned(),
                |(name, _, _)| format!("Up to {name}"),
            ),
    };
    let custom = selected == "Custom…";
    let mut resolution = vec![
        Select::new("resolution", &labels)
            .width(200.0)
            .current(Some(&selected))
            .open(s.open_menu == Some("resolution"))
            .on_toggle(|s: &mut App| s.toggle_menu("resolution"))
            .on_close(|s: &mut App| s.open_menu = None)
            .on_choose(move |s: &mut App, name: &str, _: &mut Tx| {
                s.open_menu = None;
                let (width, height) = match RESOLUTION_LIMITS
                    .iter()
                    .find(|(n, _, _)| name == format!("Up to {n}"))
                {
                    Some((_, w, h)) => (Some(*w), Some(*h)),
                    None if name == "Custom…" => (
                        Some(source.map_or(1920, |s| s.0)),
                        Some(source.map_or(1080, |s| s.1)),
                    ),
                    None => (None, None),
                };
                (s.settings.max_width, s.settings.max_height) = (width, height);
            })
            .build(k, layer),
    ];
    if custom {
        let pixels = |max: u32| {
            move |value: &str| {
                value
                    .trim()
                    .parse::<u32>()
                    .ok()
                    .map(|v| v.clamp(16, max) & !1)
            }
        };
        resolution.push(
            row()
                .gap(8.0)
                .center_y()
                .child(label(k, "Fit within"))
                .child(number_field(
                    k,
                    &s.fields.max_width,
                    |s| &mut s.fields.max_width,
                    90.0,
                    move |s, value| {
                        if let Some(width) = pixels(7680)(value) {
                            s.settings.max_width = Some(width)
                        }
                    },
                ))
                .child(label(k, "×"))
                .child(number_field(
                    k,
                    &s.fields.max_height,
                    |s| &mut s.fields.max_height,
                    90.0,
                    move |s, value| {
                        if let Some(height) = pixels(4320)(value) {
                            s.settings.max_height = Some(height)
                        }
                    },
                ))
                .child(muted(k, "px")),
        );
    }
    resolution.push(hint(
        k,
        "Videos are only ever scaled down, keeping their shape.",
    ));
    let Some((width, height)) = source else {
        return vec![
            field_row(k, "Resolution", resolution),
            field_row(k, "Crop", [muted(k, "Open a video to crop it.")]),
        ];
    };
    let crop = s.settings.crop;
    let crop_fields = [("Top", 0), ("Bottom", 1), ("Left", 2), ("Right", 3)].map(|(name, side)| {
        let access: fn(&mut App) -> &mut TextEdit = match side {
            0 => |s| &mut s.fields.crop[0],
            1 => |s| &mut s.fields.crop[1],
            2 => |s| &mut s.fields.crop[2],
            _ => |s| &mut s.fields.crop[3],
        };
        row()
            .gap(6.0)
            .center_y()
            .child(muted(k, name))
            .child(number_field(
                k,
                &s.fields.crop[side],
                access,
                70.0,
                move |s, value| {
                    let Ok(pixels) = value.trim().parse::<u32>() else {
                        return;
                    };
                    let c = &mut s.settings.crop;
                    let (margin, room) = match side {
                        0 => (&mut c.top, height.saturating_sub(c.bottom + 16)),
                        1 => (&mut c.bottom, height.saturating_sub(c.top + 16)),
                        2 => (&mut c.left, width.saturating_sub(c.right + 16)),
                        _ => (&mut c.right, width.saturating_sub(c.left + 16)),
                    };
                    *margin = pixels.min(room) & !1;
                },
            ))
    });
    let cropped = (
        width - crop.left - crop.right,
        height - crop.top - crop.bottom,
    );
    let (out_w, out_h) = scaled_dimensions(cropped.0.max(2), cropped.1.max(2), &s.settings);
    let from = if crop.is_zero() {
        format!("from {width} × {height}")
    } else {
        format!(
            "from {width} × {height}, cropped to {} × {}",
            cropped.0, cropped.1
        )
    };
    vec![
        field_row(k, "Resolution", resolution),
        field_row(
            k,
            "Crop",
            [
                hint(
                    k,
                    "Drag the edges or corners on the preview, or use Detect black bars there. Fine-tune in pixels here.",
                ),
                row().gap(14.0).flex_wrap().children(crop_fields),
            ],
        ),
        field_row(
            k,
            "Output",
            [row()
                .gap(8.0)
                .child(heading(k, format!("{out_w} × {out_h}"), 14.0))
                .child(muted(k, from))],
        ),
    ]
}

fn action_bar(s: &App, k: &Kit) -> El {
    let mut bar = col()
        .gap(8.0)
        .px(18.0)
        .py(12.0)
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_base);
    if s.media.is_some() {
        bar = bar.child(
            row()
                .gap(8.0)
                .center_y()
                .child(heading(k, "Save as", 14.0))
                .child(
                    TextInput::new(&s.output)
                        .placeholder("Choose an output file")
                        .width(None)
                        .on_edit(|s: &mut App| &mut s.output)
                        .build(k)
                        .grow(1.0),
                )
                .child(
                    Button::new("Browse…")
                        .on_press_tx(|s: &mut App, tx| {
                            let output = s.output_path();
                            let container = s.settings.container;
                            let options = FileDialogOptions {
                                file_name: output
                                    .file_name()
                                    .map(|n| n.to_string_lossy().into_owned()),
                                directory: output
                                    .parent()
                                    .filter(|f| f.is_dir())
                                    .map(Path::to_path_buf),
                                ..Default::default()
                            }
                            .filter(container.display_name(), &[container.extension()]);
                            tx.save_file(options, move |s: &mut App, result, _| match result {
                                Ok(Some(path)) => {
                                    s.output_dir = path.parent().map(Path::to_path_buf);
                                    s.output.replace_text(
                                        path.with_extension(container.extension())
                                            .display()
                                            .to_string(),
                                    );
                                }
                                Ok(None) => {}
                                Err(problem) => s.status = Some(Status::Error(problem.to_string())),
                            });
                        })
                        .build(k),
                ),
        );
        if !s.output.text.trim().is_empty() && s.output_path().exists() {
            bar = bar.child(hint(
                k,
                "A file with this name already exists. You'll be asked before it is replaced.",
            ));
        }
    }
    let blocker = s.queue_blocker();
    let status = match &s.status {
        Some(Status::Error(message)) => error(k, message.clone()).truncate().help(message.clone()),
        Some(Status::Info(message)) => muted(k, message.clone()).truncate(),
        None => el(),
    };
    let start_hint = if s.jobs.iter().any(|job| job.state == JobState::Queued) {
        "Add this video to the queue and start encoding (queued jobs run first)"
    } else {
        "Encode this video now"
    };
    bar.child(
        row()
            .gap(8.0)
            .center_y()
            .child(status.grow(1.0))
            .child(
                Button::new("Add to queue")
                    .disabled(blocker.is_some())
                    .help(
                        blocker.unwrap_or("Queue this video with these settings and keep editing"),
                    )
                    .on_press(|s: &mut App| s.add_current(false))
                    .build(k),
            )
            .child(
                Button::new("▶  Start encode")
                    .variant(ButtonVariant::Submit)
                    .disabled(blocker.is_some())
                    .help(blocker.unwrap_or(start_hint))
                    .on_press(|s: &mut App| s.add_current(true))
                    .build(k),
            ),
    )
}

fn dialogs(s: &App, k: &Kit, layer: &mut Vec<El>) {
    if let Some(PendingAdd { request, .. }) = &s.pending_add {
        let folder = request
            .output
            .parent()
            .unwrap_or(Path::new(""))
            .display()
            .to_string();
        Dialog::new("replace", "Replace existing file?").open(true).fit().width(420.0)
            .description(format!("{} already exists in {folder}. The existing file is kept until the new encode finishes successfully.", file_name(&request.output)))
            .on_close(|s: &mut App| s.pending_add = None)
            .child(row().gap(8.0).padding(16.0).justify_end()
                .child(Button::new("Cancel").on_press(|s: &mut App| s.pending_add = None).build(k))
                .child(Button::new("Replace").variant(ButtonVariant::Danger).on_press(|s: &mut App| {
                    if let Some(mut pending) = s.pending_add.take() {
                        pending.request.overwrite = true;
                        s.enqueue(pending);
                    }
                }).build(k)))
            .build(k, layer);
    }
    if let Some((name, description)) = &s.preset_dialog {
        let trimmed = name.text.trim();
        let exists = s.custom_presets.iter().any(|preset| preset.name == trimmed);
        Dialog::new("save-preset", "Save preset")
            .open(true)
            .fit()
            .width(360.0)
            .on_close(|s: &mut App| s.preset_dialog = None)
            .child(
                col()
                    .gap(8.0)
                    .px(16.0)
                    .pb(16.0)
                    .child(
                        TextInput::new(name)
                            .label("Name")
                            .placeholder("Name")
                            .on_edit(|s: &mut App| &mut s.preset_dialog.as_mut().unwrap().0)
                            .on_submit(|s: &mut App, _| s.save_preset())
                            .build(k),
                    )
                    .child(
                        TextInput::new(description)
                            .placeholder("Description (optional)")
                            .on_edit(|s: &mut App| &mut s.preset_dialog.as_mut().unwrap().1)
                            .build(k),
                    )
                    .children(exists.then(|| hint(k, "A preset with this name will be updated.")))
                    .child(
                        row()
                            .gap(8.0)
                            .justify_end()
                            .mt(8.0)
                            .child(
                                Button::new("Cancel")
                                    .on_press(|s: &mut App| s.preset_dialog = None)
                                    .build(k),
                            )
                            .child(
                                Button::new("Save")
                                    .variant(ButtonVariant::Submit)
                                    .disabled(trimmed.is_empty())
                                    .on_press(|s: &mut App| s.save_preset())
                                    .build(k),
                            ),
                    ),
            )
            .build(k, layer);
    }
}

fn queue(s: &App, k: &Kit) -> El {
    let running = s.jobs.iter().any(|job| job.state == JobState::Running);
    let waiting = s
        .jobs
        .iter()
        .filter(|job| job.state == JobState::Queued)
        .count();
    let finished = s.jobs.iter().filter(|job| !job.is_pending()).count();
    let summary: Vec<_> = [
        running.then(|| "1 encoding".to_owned()),
        (waiting > 0).then(|| format!("{waiting} waiting")),
        (finished > 0).then(|| format!("{finished} finished")),
    ]
    .into_iter()
    .flatten()
    .collect();
    let control = if running {
        Button::new("■  Stop")
            .variant(ButtonVariant::Danger)
            .help("Cancel the current encode. Waiting jobs stay queued.")
            .on_press(|s: &mut App| s.coordinator.send(Command::Cancel))
    } else {
        Button::new("▶  Start queue")
            .disabled(waiting == 0)
            .help(if waiting == 0 {
                "Nothing is waiting in the queue"
            } else {
                "Encode the waiting jobs in order"
            })
            .on_press(|s: &mut App| s.coordinator.send(Command::Start))
    };
    let list = if s.jobs.is_empty() {
        col().gap(6.0).pt(30.0).items_center()
            .child(muted(k, "Nothing queued"))
            .child(hint(k, "Use “Add to queue” to line up several encodes, or drop multiple files onto the window."))
    } else {
        col()
            .gap(6.0)
            .children(s.jobs.iter().map(|job| job_card(k, job)))
    };
    panel(k)
        .w(340.0)
        .padding(14.0)
        .gap(10.0)
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(heading(k, "Queue", 16.0))
                .child(muted(k, summary.join(" · "))),
        )
        .child(
            row()
                .gap(8.0)
                .child(control.build(k))
                .child(el().grow(1.0))
                .child(
                    Button::new("Clear finished")
                        .disabled(finished == 0)
                        .on_press(|s: &mut App| s.coordinator.send(Command::ClearFinished))
                        .build(k),
                ),
        )
        .child(
            col()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(list),
        )
}

fn job_card(k: &Kit, job: &JobSnapshot) -> El {
    let id = job.id;
    let request = &job.request;
    let mut details = settings_summary(&request.settings);
    if request.range != EncodeRange::ALL {
        let end = request
            .range
            .end_secs
            .map_or_else(|| "end".into(), |end| format_timecode(end, false));
        details = format!(
            "Clip {}–{end}  ·  {details}",
            format_timecode(request.range.start_secs, false)
        );
    }
    let running = job.state == JobState::Running;
    let status = match job.state {
        JobState::Running => {
            let mut detail = vec!["Encoding".to_owned()];
            if let Some(speed) = job.speed.filter(|speed| *speed > 0.0) {
                let remaining = f64::from(1.0 - job.progress) * request.output_duration_secs()
                    / f64::from(speed);
                detail.push(format!("{speed:.2}× realtime"));
                detail.push(format!("{} left", format_eta(remaining)));
            }
            col()
                .gap(4.0)
                .child(Progress::new(Some(job.progress)).show_value().build(k))
                .child(
                    text(detail.join(" · "))
                        .font(k.ty.small)
                        .color(k.c.text_accent),
                )
        }
        JobState::Queued => hint(k, "Waiting"),
        JobState::Complete => {
            let output = request.output.clone();
            row()
                .gap(8.0)
                .center_y()
                .child(text("✔ Done").color(k.c.success.icon))
                .child(
                    Button::new("Show in folder")
                        .on_press(move |s: &mut App| {
                            if let Err(problem) = reveal(&output) {
                                s.status = Some(Status::Error(format!(
                                    "Could not open the folder: {problem}"
                                )));
                            }
                        })
                        .build(k),
                )
        }
        JobState::Failed | JobState::Cancelled => col()
            .gap(4.0)
            .child(
                row()
                    .gap(8.0)
                    .center_y()
                    .child(error(
                        k,
                        if job.state == JobState::Failed {
                            "Failed"
                        } else {
                            "Cancelled"
                        },
                    ))
                    .child(
                        Button::new("Retry")
                            .help("Put this job back in the queue")
                            .on_press(move |s: &mut App| s.retry(id))
                            .build(k),
                    ),
            )
            .children(
                job.error
                    .as_ref()
                    .map(|problem| hint(k, problem.clone()).color(k.c.danger.icon)),
            ),
    };
    col()
        .key(format!("job-{id}"))
        .gap(3.0)
        .padding(10.0)
        .radius(6.0)
        .fill(k.c.layer_02)
        .border(
            1.0,
            if running {
                k.c.bg_accent.alpha(0.7)
            } else {
                k.c.border_base
            },
        )
        .child(
            row()
                .gap(6.0)
                .center_y()
                .child(
                    label(k, file_name(&request.input))
                        .truncate()
                        .grow(1.0)
                        .help(request.input.display().to_string()),
                )
                .children((!running).then(|| {
                    IconButton::new(k.glyph.close)
                        .label("Remove from the queue")
                        .variant(IconButtonVariant::Ghost)
                        .on_press(move |s: &mut App| s.coordinator.send(Command::Remove(id)))
                        .build(k)
                })),
        )
        .child(
            hint(k, format!("» {}", file_name(&request.output)))
                .truncate()
                .help(request.output.display().to_string()),
        )
        .child(hint(k, details).truncate())
        .child(status.mt(2.0))
}

fn drop_overlay(k: &Kit) -> El {
    col()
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
                .child(heading(k, "Drop to open", 26.0))
                .child(muted(
                    k,
                    "One video opens for editing · several files or a folder are queued",
                )),
        )
}

impl App {
    fn toggle_menu(&mut self, key: &'static str) {
        self.open_menu = if self.open_menu == Some(key) {
            None
        } else {
            Some(key)
        };
    }
}

fn encoder_label(encoder: VideoEncoder) -> String {
    if encoder.is_hardware() {
        format!("⚡ {}", encoder.display_name())
    } else {
        encoder.display_name().to_owned()
    }
}

fn settings_summary(settings: &EncodeSettings) -> String {
    let mut parts = vec![
        settings.video_encoder.display_name().to_owned(),
        format!("Q{}", settings.quality),
        settings.speed.display_name().to_owned(),
    ];
    if let (Some(width), Some(height)) = (settings.max_width, settings.max_height) {
        parts.push(
            RESOLUTION_LIMITS
                .iter()
                .find(|(_, w, h)| (*w, *h) == (width, height))
                .map_or_else(
                    || format!("≤{width}×{height}"),
                    |(name, _, _)| format!("≤{name}"),
                ),
        );
    }
    parts.push(match settings.audio_encoder {
        AudioEncoder::Copy => "audio passthrough".to_owned(),
        encoder => format!(
            "{} {} kb/s",
            encoder.display_name(),
            settings.audio_bitrate_kbps
        ),
    });
    parts.push(settings.container.display_name().to_owned());
    parts.join(" · ")
}

fn language_name(code: Option<&str>) -> String {
    match code.unwrap_or("und") {
        "eng" | "en" => "English".into(),
        "jpn" | "ja" => "Japanese".into(),
        "spa" | "es" => "Spanish".into(),
        "fre" | "fra" | "fr" => "French".into(),
        "ger" | "deu" | "de" => "German".into(),
        "ita" | "it" => "Italian".into(),
        "por" | "pt" => "Portuguese".into(),
        "rus" | "ru" => "Russian".into(),
        "chi" | "zho" | "zh" => "Chinese".into(),
        "kor" | "ko" => "Korean".into(),
        "und" | "" => "Unknown language".into(),
        other => other.to_uppercase(),
    }
}

fn channel_layout(channels: Option<u32>) -> String {
    match channels {
        Some(1) => "Mono".into(),
        Some(2) => "Stereo".into(),
        Some(6) => "5.1".into(),
        Some(8) => "7.1".into(),
        Some(count) => format!("{count} ch"),
        None => "? ch".into(),
    }
}
