//! The preset bar and the Video, Audio, Subtitles and Size & crop tabs.

use rune::{El, Icon, Tx, col, row};
use rune_kit::{
    Badge, Button, Checkbox, Combobox, ComboboxOption, IconButton, IconButtonVariant, Kit, Menu,
    MenuItem, SegmentedControl, Select, SelectOption, Slider, Spinner, State,
};

use super::{
    crop, error, field_row, heading, hint, integer_field, label, muted, panel, source, spacer,
};
use crate::{
    SubtitleSelection,
    gui::{
        format::{RESOLUTION_LIMITS, channels, language, scaled_dimensions, settings_summary},
        handbrake,
        state::{App, Encoders, Tab},
    },
    model::{AudioEncoder, Container, EncoderSpeed, Preset, VideoEncoder},
};

const AUDIO_BITRATES: [u16; 9] = [64, 96, 128, 160, 192, 256, 320, 384, 512];
const FRAME_RATES: [u32; 6] = [24, 25, 30, 48, 50, 60];
/// Languages the subtitle picker offers when the open file tags none (or no file is open).
const COMMON_LANGUAGES: [&str; 16] = [
    "eng", "fra", "spa", "deu", "ita", "jpn", "kor", "zho", "rus", "por", "hin", "ara", "tur",
    "pol", "nld", "swe",
];

static MORE: Icon = Icon {
    name: "more",
    view: 16.0,
    body: r#"<path d="M3 4.5h10M3 8h10M3 11.5h10" stroke="currentColor" stroke-width="1.3"/>"#,
};

pub fn settings(s: &App, k: &Kit, layer: &mut Vec<El>) -> El {
    let tracks = s
        .source
        .as_ref()
        .map_or(0, |source| source.media.audio_streams().count());
    let audio = match &s.source {
        Some(source) if tracks > 0 => format!("Audio  {}/{tracks}", source.audio_tracks.len()),
        _ => "Audio".into(),
    };
    let subtitles = match (&s.source, s.settings.subtitle_selection) {
        (Some(source), SubtitleSelection::Manual) => {
            format!("Subtitles  {}", source.subtitle_tracks.len())
        }
        _ => "Subtitles".into(),
    };
    let labels = Tab::ALL.map(|tab| match tab {
        Tab::Video => "Video".to_owned(),
        Tab::Audio => audio.clone(),
        Tab::Subtitles => subtitles.clone(),
        Tab::Picture => "Size & crop".to_owned(),
    });
    let content = match s.tab {
        Tab::Video => video(s, k, layer),
        Tab::Audio => audio_tab(s, k, layer),
        Tab::Subtitles => subtitles_tab(s, k, layer),
        Tab::Picture => picture(s, k, layer),
    };
    col().gap(12.0).child(preset_bar(s, k, layer)).child(
        panel(k)
            .radius(8.0)
            .padding(16.0)
            .gap(14.0)
            .child(
                SegmentedControl::new(&labels, Tab::ALL.iter().position(|tab| *tab == s.tab))
                    .label("Settings")
                    .as_tabs()
                    .fit()
                    .on_pick(|s: &mut App, index, _: &mut Tx| s.tab = Tab::ALL[index])
                    .build(k),
            )
            .child(
                col()
                    .key("settings-panel")
                    .role("tabpanel")
                    .gap(14.0)
                    .children(content),
            ),
    )
}

fn preset_bar(s: &App, k: &Kit, layer: &mut Vec<El>) -> El {
    let mut options: Vec<SelectOption> = Preset::ALL
        .iter()
        .map(|preset| {
            SelectOption::new(format!("builtin:{}", preset.name()), preset.name())
                .group("Built in")
                .detail(preset.description())
        })
        .collect();
    options.extend(s.presets.saved.iter().map(|preset| {
        SelectOption::new(format!("custom:{}", preset.name), preset.name.as_str())
            .group("Your presets")
            .detail(preset.description.as_str())
    }));
    // A HandBrake preset in use shows in the picker too; the rest wait behind "More…".
    options.extend(s.current_more_preset().map(|preset| {
        SelectOption::new(format!("more:{}", preset.name), preset.name)
            .group("HandBrake")
            .detail(preset.category)
    }));
    let current = match (&s.presets.custom, &s.presets.more) {
        (Some(name), _) => format!("custom:{name}"),
        (None, Some(name)) => format!("more:{name}"),
        (None, None) => format!("builtin:{}", s.presets.builtin.name()),
    };
    let picker = Select::options("preset", &options)
        .label("Preset")
        .width(220.0)
        .current(Some(&current))
        .open_state(&s.controls.preset_picker, |s: &mut App| {
            &mut s.controls.preset_picker
        })
        .on_choose(|s: &mut App, id: &str, _: &mut Tx| s.choose_preset(id))
        .build(k, layer);
    let menu_button = IconButton::new(&MORE)
        .label("Preset actions")
        .variant(IconButtonVariant::Ghost)
        .on_press(|s: &mut App| s.controls.preset_menu = !s.controls.preset_menu)
        .build(k);
    let menu = Menu::new("preset-actions")
        .label("Preset actions")
        .trigger(menu_button)
        .open(s.controls.preset_menu)
        .on_close(|s: &mut App| s.controls.preset_menu = false)
        .item(
            MenuItem::new("Delete this preset")
                .disabled(s.presets.custom.is_none())
                .danger(true)
                .on_select_tx(|s: &mut App, tx| {
                    s.controls.preset_menu = false;
                    s.delete_preset(tx);
                }),
        )
        .separator()
        .item(
            MenuItem::new("Import presets…").on_select_tx(|s: &mut App, tx| {
                s.controls.preset_menu = false;
                s.import_presets_dialog(tx);
            }),
        )
        .item(
            MenuItem::new("Export your presets…")
                .disabled(s.presets.saved.is_empty())
                .on_select_tx(|s: &mut App, tx| {
                    s.controls.preset_menu = false;
                    s.export_presets_dialog(tx);
                }),
        )
        .build(k, layer);
    let modified = s.preset_modified();
    let description = if let Some(preset) = s.current_custom_preset() {
        preset.description.clone()
    } else if let Some(preset) = s.current_more_preset() {
        format!("HandBrake preset · {}", preset.category)
    } else {
        s.presets.builtin.description().to_owned()
    };
    let summary = settings_summary(&s.settings);
    col()
        .gap(6.0)
        .child(
            row()
                .gap(8.0)
                .center_y()
                .flex_wrap()
                .child(heading(k, "Preset", 15.0).mr(4.0))
                .child(picker)
                .child(more_presets(s, k, layer))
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
                        .on_press(App::open_save_preset)
                        .build(k)
                        .key("save-preset"),
                )
                .child(menu)
                .child(spacer())
                .children(
                    s.source
                        .as_ref()
                        .map(|source| source::range_controls(s, source, k)),
                ),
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

/// HandBrake's official presets behind a searchable "More…" list: there are too many to sit
/// in the preset picker itself. Searching matches names, folders and settings.
fn more_presets(s: &App, k: &Kit, layer: &mut Vec<El>) -> El {
    let options: Vec<ComboboxOption> = handbrake::MORE_PRESETS
        .iter()
        .map(|preset| {
            ComboboxOption::new(preset.name, preset.name).detail(format!(
                "{}  ·  {}",
                preset.category,
                settings_summary(&preset.settings)
            ))
        })
        .collect();
    Combobox::new(
        "more-presets",
        &s.controls.more_presets,
        &options,
        |s: &mut App| &mut s.controls.more_presets,
    )
    .label("HandBrake presets")
    .search_placeholder("Search presets…")
    .empty_message("No presets match your search.")
    .current(s.presets.more.as_deref())
    .trigger(
        Button::new("More…")
            .help("HandBrake's official presets, searchable")
            .build(k),
    )
    .menu_width(660.0)
    .max_height(380.0)
    .on_choose(|s: &mut App, name: &str, _: &mut Tx| s.choose_preset(&format!("more:{name}")))
    .build(k, layer)
}

/// A segmented control over `options`; `disabled` greys some out.
fn segments<T: Copy + PartialEq + 'static>(
    k: &Kit,
    name: &str,
    options: &'static [T],
    current: T,
    label: fn(T) -> &'static str,
    disabled: impl Fn(T) -> bool,
    pick: fn(&mut App, T),
) -> El {
    let labels: Vec<_> = options.iter().map(|option| label(*option)).collect();
    let mut control = SegmentedControl::new(&labels, options.iter().position(|o| *o == current))
        .label(name)
        .fit();
    let blocked: Vec<bool> = options.iter().map(|option| disabled(*option)).collect();
    for (index, blocked) in blocked.iter().enumerate() {
        if *blocked {
            control = control.segment_state(index, State::Disabled);
        }
    }
    control
        .on_pick(move |s: &mut App, index, _: &mut Tx| {
            if !blocked[index] {
                pick(s, options[index]);
            }
        })
        .build(k)
        .self_start()
}

fn video(s: &App, k: &Kit, layer: &mut Vec<El>) -> Vec<El> {
    let encoder = s.settings.video_encoder;
    let encoder_row = match &s.encoders {
        Encoders::Ready(capabilities) => {
            let mut options: Vec<SelectOption> = capabilities
                .video_encoders
                .iter()
                .map(|e| encoder_option(*e))
                .collect();
            let available = capabilities.video_encoders.contains(&encoder);
            if !available {
                options.push(
                    encoder_option(encoder)
                        .detail("Not available on this machine")
                        .disabled(true),
                );
            }
            let picker = Select::options("video-encoder", &options)
                .label("Video encoder")
                .width(280.0)
                .current(Some(encoder.ffmpeg_name()))
                .invalid(!available)
                .open_state(&s.controls.encoder_picker, |s: &mut App| {
                    &mut s.controls.encoder_picker
                })
                .on_choose(|s: &mut App, id: &str, _: &mut Tx| {
                    if let Some(encoder) = VideoEncoder::ALL
                        .into_iter()
                        .find(|e| e.ffmpeg_name() == id)
                    {
                        s.settings.video_encoder = encoder;
                        s.reconcile_formats();
                    }
                })
                .build(k, layer);
            let note = if available {
                encoder
                    .is_hardware()
                    .then(|| hint(k, "⚡ Hardware encoder: much faster, slightly larger files"))
            } else {
                Some(error(
                    k,
                    "Not available on this machine. Pick another encoder.",
                ))
            };
            vec![picker].into_iter().chain(note).collect()
        }
        Encoders::Failed(problem) => vec![error(k, format!("Encoder detection failed: {problem}"))],
        Encoders::Missing { .. } => vec![error(k, "FFmpeg isn't installed.")],
        Encoders::Detecting => vec![
            row()
                .gap(8.0)
                .center_y()
                .child(Spinner::new().build(k))
                .child(muted(k, "Detecting encoders…")),
        ],
    };
    let range = encoder.quality_range();
    let (low, high) = (*range.start(), *range.end());
    let quality = row()
        .gap(12.0)
        .center_y()
        .child(
            Slider::new("quality-slider", f32::from(s.settings.quality))
                .range(f32::from(low)..=f32::from(high))
                .step(1.0)
                .label("Quality")
                .hide_label()
                .width(240.0)
                .on_change(move |s: &mut App, value: f32, _| {
                    s.settings.quality = (value.round() as u8).clamp(low, high);
                })
                .build(k),
        )
        .child(integer_field(
            k,
            &s.controls.quality,
            |s| &mut s.controls.quality,
            Some(u32::from(s.settings.quality)),
            (u32::from(low), u32::from(high)),
            "Quality",
            |s, value, _| {
                if let Some(value) = value {
                    let range = s.settings.video_encoder.quality_range();
                    s.settings.quality = u8::try_from(value)
                        .unwrap_or(u8::MAX)
                        .clamp(*range.start(), *range.end());
                }
            },
        ))
        .child(muted(k, format!("{low}–{high}")));
    vec![
        field_row(k, "Encoder", encoder_row),
        field_row(
            k,
            "Quality",
            [
                quality,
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
                    "Speed",
                    &EncoderSpeed::ALL,
                    s.settings.speed,
                    EncoderSpeed::display_name,
                    |_| false,
                    |s, speed| s.settings.speed = speed,
                ),
                hint(k, "Slower encodes make smaller files at the same quality"),
            ],
        ),
        field_row(k, "Frame rate", frame_rate(s, k, layer)),
        field_row(
            k,
            "Format",
            [
                segments(
                    k,
                    "Format",
                    &Container::ALL,
                    s.settings.container,
                    Container::display_name,
                    |container| !container.supports_video(encoder),
                    |s, container| {
                        s.settings.container = container;
                        s.reconcile_formats();
                    },
                ),
                hint(k, "WebM needs VP9 or AV1 video"),
            ],
        ),
    ]
}

fn frame_rate(s: &App, k: &Kit, layer: &mut Vec<El>) -> [El; 2] {
    let mut options = vec![SelectOption::new("source", "Same as source")];
    options.extend(
        FRAME_RATES
            .iter()
            .map(|fps| SelectOption::new(fps.to_string(), format!("{fps} fps"))),
    );
    let current = s
        .settings
        .frame_rate
        .map_or_else(|| "source".to_owned(), |fps| fps.to_string());
    let source_rate = s
        .source
        .as_ref()
        .and_then(|source| source.media.video_stream())
        .and_then(|video| video.frame_rate_display());
    let note = match (s.settings.frame_rate, source_rate) {
        (Some(_), Some(source)) => {
            format!("Re-times frames to hit the target; the source runs at {source} fps")
        }
        (Some(_), None) => {
            "Re-times frames to hit the target; lower rates make smaller files".to_owned()
        }
        (None, Some(source)) => format!("Encodes at the source's {source} fps"),
        (None, None) => "Keeps the source's frame rate".to_owned(),
    };
    [
        Select::options("frame-rate", &options)
            .label("Frame rate")
            .width(200.0)
            .current(Some(&current))
            .open_state(&s.controls.frame_rate_picker, |s: &mut App| {
                &mut s.controls.frame_rate_picker
            })
            .on_choose(|s: &mut App, id: &str, _: &mut Tx| {
                s.settings.frame_rate = id.parse().ok();
            })
            .build(k, layer),
        hint(k, note),
    ]
}

fn encoder_option(encoder: VideoEncoder) -> SelectOption {
    let option = SelectOption::new(encoder.ffmpeg_name(), encoder.display_name());
    if encoder.is_hardware() {
        option
            .group("Hardware")
            .detail("⚡ Faster, slightly larger files")
    } else {
        option.group("Software")
    }
}

fn audio_tab(s: &App, k: &Kit, layer: &mut Vec<El>) -> Vec<El> {
    let mut rows = Vec::new();
    match &s.source {
        None => rows.push(muted(
            k,
            "Open a video to choose its audio tracks. Queued files keep their first audio track.",
        )),
        Some(source) => {
            let tracks: Vec<_> = source.media.audio_streams().collect();
            if tracks.is_empty() {
                rows.push(muted(k, "This video has no audio."));
            }
            for (number, track) in tracks.iter().enumerate() {
                let index = track.index;
                let mut name = format!("{}.  {}", number + 1, language(track.language.as_deref()));
                if let Some(title) = &track.title {
                    name.push_str(&format!(" — {title}"));
                }
                rows.push(
                    Checkbox::new(source.audio_tracks.contains(&index))
                        .label(name)
                        .description(format!(
                            "{} · {}",
                            track.codec.to_uppercase(),
                            channels(track.channels)
                        ))
                        .on_toggle(move |s: &mut App| {
                            if let Some(source) = &mut s.source
                                && !source.audio_tracks.remove(&index)
                            {
                                source.audio_tracks.insert(index);
                            }
                        })
                        .build(k)
                        .key(format!("audio-track-{index}")),
                );
            }
            if tracks.len() > 1 {
                let all: Vec<u32> = tracks.iter().map(|t| t.index).collect();
                rows.push(
                    row()
                        .gap(8.0)
                        .child(
                            Button::new("Select all")
                                .on_press(move |s: &mut App| {
                                    if let Some(source) = &mut s.source {
                                        source.audio_tracks.extend(&all);
                                    }
                                })
                                .build(k),
                        )
                        .child(
                            Button::new("Select none")
                                .on_press(|s: &mut App| {
                                    if let Some(source) = &mut s.source {
                                        source.audio_tracks.clear();
                                    }
                                })
                                .build(k),
                        ),
                );
            }
            if !tracks.is_empty() && source.audio_tracks.is_empty() {
                rows.push(error(k, "No tracks selected: the output will be silent."));
            }
        }
    }
    let container = s.settings.container;
    let bitrates: Vec<_> = AUDIO_BITRATES
        .iter()
        .map(|b| SelectOption::new(b.to_string(), format!("{b} kb/s")))
        .collect();
    vec![
        field_row(k, "Tracks", rows),
        field_row(
            k,
            "Codec",
            [
                segments(
                    k,
                    "Audio codec",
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
            [Select::options("audio-bitrate", &bitrates)
                .label("Audio bitrate")
                .width(140.0)
                .current(Some(&s.settings.audio_bitrate_kbps.to_string()))
                .disabled(s.settings.audio_encoder == AudioEncoder::Copy)
                .open_state(&s.controls.bitrate_picker, |s: &mut App| {
                    &mut s.controls.bitrate_picker
                })
                .on_choose(|s: &mut App, id: &str, _: &mut Tx| {
                    if let Ok(bitrate) = id.parse() {
                        s.settings.audio_bitrate_kbps = bitrate;
                    }
                })
                .build(k, layer)],
        ),
    ]
}

fn subtitles_tab(s: &App, k: &Kit, layer: &mut Vec<El>) -> Vec<El> {
    let selection = s.settings.subtitle_selection;
    let options: Vec<_> = SubtitleSelection::ALL
        .iter()
        .map(|option| SelectOption::new(format!("{option:?}"), option.display_name()))
        .collect();
    let mut rows = vec![field_row(
        k,
        "Selection",
        [
            Select::options("subtitle-selection", &options)
                .label("Subtitle selection")
                .width(280.0)
                .current(Some(&format!("{selection:?}")))
                .open_state(&s.controls.subtitle_picker, |s: &mut App| {
                    &mut s.controls.subtitle_picker
                })
                .on_choose(|s: &mut App, id: &str, _: &mut Tx| {
                    if let Some(option) = SubtitleSelection::ALL
                        .into_iter()
                        .find(|option| format!("{option:?}") == id)
                    {
                        s.settings.subtitle_selection = option;
                    }
                })
                .build(k, layer),
            hint(
                k,
                match selection {
                    SubtitleSelection::None => "The output will have no subtitle tracks",
                    SubtitleSelection::Manual => {
                        "Pick tracks below. Queued files pick the same stream numbers when they have them."
                    }
                    SubtitleSelection::FirstMatching => {
                        "Adds the first track in any of the chosen languages"
                    }
                    SubtitleSelection::AllMatching => "Adds every track in the chosen languages",
                },
            ),
        ],
    )];
    match selection {
        SubtitleSelection::FirstMatching | SubtitleSelection::AllMatching => {
            rows.push(field_row(k, "Languages", languages(s, k, layer)));
        }
        SubtitleSelection::Manual => rows.push(field_row(k, "Tracks", subtitle_tracks(s, k))),
        SubtitleSelection::None => {}
    }
    rows.push(field_row(
        k,
        "Burn-in",
        [
            Checkbox::new(s.settings.burn_subtitle)
                .label("Burn the first selected track into the picture")
                .state(if selection == SubtitleSelection::None {
                    State::Disabled
                } else {
                    State::Rest
                })
                .on_toggle(|s: &mut App| {
                    if s.settings.subtitle_selection != SubtitleSelection::None {
                        s.settings.burn_subtitle = !s.settings.burn_subtitle;
                    }
                })
                .build(k)
                .key("burn-in")
                .disabled(selection == SubtitleSelection::None),
            hint(
                k,
                "Renders subtitles onto the video itself: always visible and needs no player support. Picture tracks (PGS, VobSub) can only burn in — MP4 and WebM cannot hold them as tracks.",
            ),
        ],
    ));
    rows
}

/// The languages a match picks from, in the order chosen; the open file's own tags come first.
fn languages(s: &App, k: &Kit, layer: &mut Vec<El>) -> [El; 2] {
    let chosen = &s.settings.subtitle_languages;
    let mut pool: Vec<String> = s
        .source
        .iter()
        .flat_map(|source| source.media.subtitle_streams())
        .filter_map(|stream| stream.language.clone())
        .collect();
    pool.sort();
    pool.dedup();
    if pool.is_empty() {
        pool = COMMON_LANGUAGES.map(str::to_owned).to_vec();
    }
    // A chosen code stands in for its aliases (`fra` for the file's `fre`), so no language
    // is offered twice.
    pool.retain(|code| {
        chosen.contains(code)
            || !chosen
                .iter()
                .any(|kept| language(Some(kept)) == language(Some(code)))
    });
    for code in chosen {
        if !pool.contains(code) {
            pool.push(code.clone());
        }
    }
    let options: Vec<ComboboxOption> = pool
        .iter()
        .map(|code| ComboboxOption::new(code.as_str(), language(Some(code))).detail(code.as_str()))
        .collect();
    let toggle = |s: &mut App, code: &str, _: &mut Tx| {
        let languages = &mut s.settings.subtitle_languages;
        if let Some(at) = languages.iter().position(|kept| kept == code) {
            languages.remove(at);
        } else {
            languages.push(code.to_owned());
        }
    };
    [
        Combobox::new(
            "subtitle-languages",
            &s.controls.languages,
            &options,
            |s: &mut App| &mut s.controls.languages,
        )
        .label("Subtitle languages")
        .placeholder("Choose languages")
        .search_placeholder("Search languages…")
        .multiple(true)
        .selected(chosen)
        .width(360.0)
        .on_choose(toggle)
        .on_remove(|s: &mut App, code: &str, _: &mut Tx| {
            s.settings.subtitle_languages.retain(|kept| kept != code);
        })
        .build(k, layer),
        hint(
            k,
            "Queued files resolve their own tracks from these languages.",
        ),
    ]
}

fn subtitle_tracks(s: &App, k: &Kit) -> Vec<El> {
    let Some(source) = &s.source else {
        return vec![muted(
            k,
            "Open a video to pick its subtitle tracks. Queued files pick the same stream numbers when they have them.",
        )];
    };
    let tracks: Vec<_> = source.media.subtitle_streams().collect();
    if tracks.is_empty() {
        return vec![muted(k, "This video has no subtitle tracks.")];
    }
    let burned = s
        .settings
        .burn_subtitle
        .then(|| source.subtitle_tracks.first().copied())
        .flatten();
    let mut rows: Vec<El> = tracks
        .iter()
        .enumerate()
        .map(|(number, track)| {
            let index = track.index;
            let mut name = format!("{}.  {}", number + 1, language(track.language.as_deref()));
            if let Some(title) = &track.title {
                name.push_str(&format!(" — {title}"));
            }
            if burned == Some(index) {
                name.push_str("  ·  burned in");
            }
            Checkbox::new(source.subtitle_tracks.contains(&index))
                .label(name)
                .description(track.codec.to_uppercase())
                .on_toggle(move |s: &mut App| {
                    if let Some(source) = &mut s.source
                        && !source.subtitle_tracks.remove(&index)
                    {
                        source.subtitle_tracks.insert(index);
                    }
                })
                .build(k)
                .key(format!("subtitle-track-{index}"))
        })
        .collect();
    if source.subtitle_tracks.is_empty() {
        rows.push(muted(
            k,
            "No tracks selected: the output will have no subtitles.",
        ));
    }
    rows
}

fn picture(s: &App, k: &Kit, layer: &mut Vec<El>) -> Vec<El> {
    let size = s.source.as_ref().and_then(|source| source.size());
    let current = (s.settings.max_width, s.settings.max_height);
    let mut options = vec![SelectOption::new("source", "Same as source")];
    options.extend(
        RESOLUTION_LIMITS
            .iter()
            .filter(|(_, w, h)| {
                size.is_none_or(|(sw, sh)| *w < sw || *h < sh) || current == (Some(*w), Some(*h))
            })
            .map(|(name, w, h)| SelectOption::new(format!("{w}x{h}"), format!("Up to {name}"))),
    );
    options.push(SelectOption::new("custom", "Custom…"));
    let selected = match current {
        (None, None) => "source".to_owned(),
        (Some(w), Some(h))
            if RESOLUTION_LIMITS
                .iter()
                .any(|(_, lw, lh)| (*lw, *lh) == (w, h)) =>
        {
            format!("{w}x{h}")
        }
        _ => "custom".to_owned(),
    };
    let custom = selected == "custom";
    let mut resolution = vec![
        Select::options("resolution", &options)
            .label("Resolution")
            .width(200.0)
            .current(Some(&selected))
            .open_state(&s.controls.resolution_picker, |s: &mut App| {
                &mut s.controls.resolution_picker
            })
            .on_choose(move |s: &mut App, id: &str, _: &mut Tx| {
                (s.settings.max_width, s.settings.max_height) = match id {
                    "source" => (None, None),
                    "custom" => (
                        Some(size.map_or(1920, |size| size.0)),
                        Some(size.map_or(1080, |size| size.1)),
                    ),
                    limit => limit
                        .split_once('x')
                        .and_then(|(w, h)| Some((Some(w.parse().ok()?), Some(h.parse().ok()?))))
                        .unwrap_or((None, None)),
                };
            })
            .build(k, layer),
    ];
    if custom {
        let even = |value: Option<u32>| value.map(|value| value.max(16) & !1);
        resolution.push(
            row()
                .gap(8.0)
                .center_y()
                .child(label(k, "Fit within"))
                .child(integer_field(
                    k,
                    &s.controls.max_width,
                    |s| &mut s.controls.max_width,
                    s.settings.max_width,
                    (16, 7680),
                    "Maximum width",
                    move |s, value, _| s.settings.max_width = even(value),
                ))
                .child(label(k, "×"))
                .child(integer_field(
                    k,
                    &s.controls.max_height,
                    |s| &mut s.controls.max_height,
                    s.settings.max_height,
                    (16, 4320),
                    "Maximum height",
                    move |s, value, _| s.settings.max_height = even(value),
                ))
                .child(muted(k, "px")),
        );
    }
    resolution.push(hint(
        k,
        "Videos are only ever scaled down, keeping their shape.",
    ));
    let Some((width, height)) = size else {
        return vec![
            field_row(k, "Resolution", resolution),
            field_row(k, "Crop", [muted(k, "Open a video to crop it.")]),
        ];
    };
    let crop = s.settings.crop;
    let crop_fields = [("Top", 0), ("Bottom", 1), ("Left", 2), ("Right", 3)].map(|(name, side)| {
        let access: fn(&mut App) -> &mut rune_kit::NumberFieldState = match side {
            0 => |s| &mut s.controls.crop[0],
            1 => |s| &mut s.controls.crop[1],
            2 => |s| &mut s.controls.crop[2],
            _ => |s| &mut s.controls.crop[3],
        };
        let value = [crop.top, crop.bottom, crop.left, crop.right][side];
        let room = if side < 2 { height } else { width };
        row()
            .gap(6.0)
            .center_y()
            .child(muted(k, name))
            .child(integer_field(
                k,
                &s.controls.crop[side],
                access,
                Some(value),
                (0, room.saturating_sub(16)),
                &format!("Crop {}", name.to_lowercase()),
                move |s, pixels, _| {
                    if let Some(pixels) = pixels {
                        crop::set_margin(&mut s.settings.crop, side, pixels, (width, height));
                    }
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
                    "Drag the edges or corners on the preview, or use Detect black bars there. Fine-tune in pixels here: type, or drag a field sideways.",
                ),
                row().gap(14.0).flex_wrap().children(crop_fields),
            ],
        ),
        field_row(
            k,
            "Output",
            [row()
                .gap(8.0)
                .child(heading(k, format!("{out_w} × {out_h}"), 14.0).key("output-size"))
                .child(muted(k, from))],
        ),
    ]
}
