//! Named states for headless renders: `carbon-disc -- --scene loaded --snap out.png`
//! (`--list-scenes` lists them). Each builds its state from made-up media, so a render needs
//! no video file and shows the same thing on every machine.

use std::path::PathBuf;

use rune::TextEdit;

use super::{
    notice::{self, Tone},
    preview::Picture,
    state::{App, Encoders, Estimate, Modal, PendingAdd, Source, Tab, Trim},
};
use crate::{
    CropMargins, EncodeRange, EncodeRequest, MediaInfo, SizeMeasurement, SubtitleSelection,
    model::{EngineCapabilities, MediaStream, StreamKind, VideoEncoder},
    queue::{JobSnapshot, JobState},
};

/// A named state for `--scene`, applied to a fresh app.
type Scene = (&'static str, fn(&mut App));

pub const SCENES: &[Scene] = &[
    ("empty", empty),
    ("loaded", loaded),
    ("crop", crop),
    ("audio", audio),
    ("subtitles", subtitles),
    ("languages", languages),
    ("handbrake", handbrake),
    ("setup", setup),
    ("replace", replace),
    ("save-preset", save_preset),
    ("quit", quit),
    ("problem", problem),
];

fn empty(app: &mut App) {
    app.encoders = Encoders::Ready(capabilities());
}

fn loaded(app: &mut App) {
    app.encoders = Encoders::Ready(capabilities());
    let mut source = Source::new(media());
    source.trim = Trim {
        start: 12.5,
        end: 107.0,
    };
    source.playhead = 40.0;
    source.set_output(std::path::Path::new("/videos/Harbour at dusk-encoded.mp4"));
    app.source = Some(source);
    if let Some(request) = app.build_request() {
        app.estimate = Estimate::Measured {
            request: Box::new(request),
            measurement: SizeMeasurement {
                video_bytes_per_second: 410_000.0,
                copy_audio_bytes_per_second: 0.0,
                quality: app.settings.quality,
                quality_halving_steps: 6.0,
            },
        };
    }
    let (width, height, rgba) = test_card(960, 400);
    app.pixels.set(width, height, rgba);
    app.preview.picture = Picture::Frame;
    app.jobs = jobs();
}

fn crop(app: &mut App) {
    loaded(app);
    app.tab = Tab::Picture;
    app.settings.crop = CropMargins {
        top: 120,
        bottom: 120,
        left: 240,
        right: 240,
    };
}

fn audio(app: &mut App) {
    loaded(app);
    app.tab = Tab::Audio;
}

fn subtitles(app: &mut App) {
    loaded(app);
    app.tab = Tab::Subtitles;
    app.settings.subtitle_selection = SubtitleSelection::Manual;
    app.settings.burn_subtitle = true;
    if let Some(source) = &mut app.source {
        source.subtitle_tracks.insert(5);
    }
}

fn languages(app: &mut App) {
    loaded(app);
    app.tab = Tab::Subtitles;
    app.settings.subtitle_selection = SubtitleSelection::AllMatching;
    app.settings.subtitle_languages = vec!["eng".into(), "fra".into()];
}

fn handbrake(app: &mut App) {
    loaded(app);
    app.choose_preset("more:Fast 1080p30");
    app.controls
        .more_presets
        .step(rune_kit::ComboboxEvent::Toggle {
            current: app.presets.more.as_deref(),
        });
}

fn setup(app: &mut App) {
    app.encoders = Encoders::Missing {
        program: "ffmpeg".into(),
        checking: false,
    };
}

fn replace(app: &mut App) {
    loaded(app);
    app.modal = Modal::Replace(PendingAdd {
        request: request("Harbour at dusk.mkv", "Harbour at dusk-encoded.mp4"),
        start: false,
        replaces: None,
    });
}

fn save_preset(app: &mut App) {
    loaded(app);
    app.modal = Modal::SavePreset {
        name: TextEdit::new("Phone clips"),
        description: TextEdit::new("Small H.265 for sharing"),
    };
}

fn quit(app: &mut App) {
    loaded(app);
    app.modal = Modal::Quit;
}

fn problem(app: &mut App) {
    loaded(app);
    app.notice.step(notice::Event::Show {
        message: "Could not detect black bars: ffmpeg exited with status 1".into(),
        tone: Tone::Problem,
        now: 0.0,
    });
}

pub(super) fn capabilities() -> EngineCapabilities {
    EngineCapabilities {
        video_encoders: vec![
            VideoEncoder::H264,
            VideoEncoder::H265,
            VideoEncoder::Av1,
            VideoEncoder::Vp9,
            VideoEncoder::VaapiH264,
            VideoEncoder::VaapiH265,
        ],
    }
}

fn media() -> MediaInfo {
    media_at(PathBuf::from("/videos/Harbour at dusk.mkv"))
}

/// A 1920×800, three-minute, 23.976 fps source with three audio and two subtitle tracks.
pub(super) fn media_at(path: PathBuf) -> MediaInfo {
    let stream = |index, kind, codec: &str| MediaStream {
        index,
        kind,
        codec: codec.into(),
        width: None,
        height: None,
        frame_rate: None,
        channels: None,
        language: None,
        title: None,
    };
    MediaInfo {
        path,
        format_name: "matroska,webm".into(),
        duration_secs: 184.6,
        size_bytes: 1_284_000_000,
        bitrate: Some(55_600_000),
        streams: vec![
            MediaStream {
                width: Some(1920),
                height: Some(800),
                frame_rate: Some((24_000, 1_001)),
                ..stream(0, StreamKind::Video, "h264")
            },
            MediaStream {
                channels: Some(6),
                language: Some("eng".into()),
                title: Some("Surround".into()),
                ..stream(1, StreamKind::Audio, "eac3")
            },
            MediaStream {
                channels: Some(2),
                language: Some("eng".into()),
                title: Some("Commentary".into()),
                ..stream(2, StreamKind::Audio, "aac")
            },
            MediaStream {
                channels: Some(2),
                language: Some("jpn".into()),
                ..stream(3, StreamKind::Audio, "opus")
            },
            MediaStream {
                language: Some("eng".into()),
                title: Some("Full".into()),
                ..stream(4, StreamKind::Subtitle, "subrip")
            },
            MediaStream {
                language: Some("fre".into()),
                ..stream(5, StreamKind::Subtitle, "hdmv_pgs_subtitle")
            },
        ],
    }
}

fn request(input: &str, output: &str) -> EncodeRequest {
    EncodeRequest {
        input: PathBuf::from("/videos").join(input),
        output: PathBuf::from("/videos").join(output),
        source_duration_secs: 184.6,
        source_width: Some(1920),
        source_height: Some(800),
        range: EncodeRange::ALL,
        audio_tracks: Vec::new(),
        subtitle_tracks: Vec::new(),
        overwrite: false,
        settings: crate::Preset::Balanced.settings(),
    }
}

fn jobs() -> Vec<JobSnapshot> {
    let job = |id, input: &str, output: &str, state, progress| JobSnapshot {
        id,
        request: request(input, output),
        state,
        progress,
        speed: (state == JobState::Running).then_some(2.4),
        error: (state == JobState::Failed).then(|| {
            "ffmpeg exited with status 1: Invalid data found when processing input".into()
        }),
        estimated_size: (state == JobState::Queued).then_some(212_000_000),
    };
    vec![
        job(
            1,
            "Ferry crossing.mp4",
            "Ferry crossing-encoded.mp4",
            JobState::Running,
            0.42,
        ),
        job(
            2,
            "Night market.mov",
            "Night market-encoded.mp4",
            JobState::Queued,
            0.0,
        ),
        job(
            3,
            "Lighthouse.mkv",
            "Lighthouse-encoded.mp4",
            JobState::Complete,
            1.0,
        ),
        job(
            4,
            "Broken upload.mp4",
            "Broken upload-encoded.mp4",
            JobState::Failed,
            0.0,
        ),
    ]
}

/// A test card: colour bars over a sky-to-sea gradient, so crops and scaling are visible.
fn test_card(width: u32, height: u32) -> (u32, u32, Vec<u8>) {
    const BARS: [[u8; 3]; 7] = [
        [192, 192, 192],
        [192, 192, 0],
        [0, 192, 192],
        [0, 192, 0],
        [192, 0, 192],
        [192, 0, 0],
        [0, 0, 192],
    ];
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let v = y as f32 / height as f32;
            let pixel = if v > 0.35 && v < 0.65 {
                BARS[(x * 7 / width) as usize]
            } else {
                let t = if v < 0.5 { v / 0.35 } else { (1.0 - v) / 0.35 };
                let t = t.clamp(0.0, 1.0);
                [
                    (40.0 + 180.0 * t) as u8,
                    (60.0 + 90.0 * t) as u8,
                    (110.0 + 40.0 * (1.0 - t)) as u8,
                ]
            };
            rgba.extend_from_slice(&[pixel[0], pixel[1], pixel[2], 255]);
        }
    }
    (width, height, rgba)
}
