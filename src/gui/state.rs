//! The window's state: what is open, what is being edited, and the explicit machines for the
//! parts that have modes (preview requests, drags, dialogs, notices).

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

use rune::{Latest, Pixels, TextEdit, Waker};
use rune_kit::{ComboboxState, NumberFieldState, SelectState};

use super::{handbrake, notice::Notice, preview::Preview};
use crate::{
    CustomPreset, EncodeRequest, EncodeSettings, SizeDerivation, SizeMeasurement,
    model::{EngineCapabilities, MediaInfo, Preset},
    persistence::Store,
    queue::{Coordinator, JobId, JobSnapshot, JobState},
    size_derivation,
};

/// The shortest clip, in seconds, the trim allows.
pub const MIN_RANGE_SECS: f64 = 0.1;

pub struct App {
    pub(super) coordinator: Coordinator,
    pub(super) store: Store,
    /// Filled in once the runtime hands over its waker; the coordinator's notify reads it.
    pub(super) waker: Arc<OnceLock<Waker>>,
    pub(super) backend: String,
    pub(super) encoders: Encoders,
    pub(super) probe: Probe,
    pub(super) source: Option<Source>,
    pub(super) preview: Preview,
    pub(super) pixels: Pixels,
    pub(super) settings: EncodeSettings,
    pub(super) presets: Presets,
    pub(super) output_dir: Option<PathBuf>,
    pub(super) jobs: Vec<JobSnapshot>,
    pub(super) crop_detection: CropDetection,
    pub(super) estimate: Estimate,
    /// The last size estimate asked for, so a late answer to an older one is ignored.
    pub(super) estimate_id: u64,
    pub(super) tab: Tab,
    pub(super) modal: Modal,
    pub(super) drag: Drag,
    pub(super) notice: Notice,
    pub(super) controls: Controls,
    pub(super) drop_hover: bool,
    pub(super) checks: Checks,
    pub(super) window_title: String,
}

/// What the machine can encode with, once FFmpeg has been asked.
pub enum Encoders {
    Detecting,
    Ready(EngineCapabilities),
    Failed(String),
    /// FFmpeg isn't installed: the window shows the setup screen instead of the editor.
    Missing {
        /// Where it was looked for.
        program: String,
        /// "Check again" was pressed and the answer hasn't come back yet.
        checking: bool,
    },
}

/// The projected output size for the current settings. Sample encodes measure it once per
/// source and encode; quality, range and audio edits derive from that measurement without
/// encoding again, and anything else measures afresh once the settings settle.
#[derive(Debug, Clone, PartialEq)]
pub enum Estimate {
    /// No source, or one that can't be estimated.
    Idle,
    /// Measures once the clock reaches this time, unless the settings change the plan first.
    Due(f64),
    Sampling {
        id: u64,
        request: Box<EncodeRequest>,
        fraction: f32,
    },
    Measured {
        request: Box<EncodeRequest>,
        measurement: SizeMeasurement,
    },
    Failed {
        request: Box<EncodeRequest>,
        message: String,
    },
}

impl Estimate {
    /// How long the settings must stay put before sample encodes start.
    pub const SETTLE_SECS: f64 = 1.5;

    /// The request the current measurement (or attempt) is for.
    pub fn request(&self) -> Option<&EncodeRequest> {
        match self {
            Self::Sampling { request, .. }
            | Self::Measured { request, .. }
            | Self::Failed { request, .. } => Some(request),
            Self::Idle | Self::Due(_) => None,
        }
    }

    /// The estimated size of `request`, when the measurement applies to it.
    pub fn bytes_for(&self, request: &EncodeRequest) -> Option<(u64, SizeDerivation)> {
        let Self::Measured {
            request: measured,
            measurement,
        } = self
        else {
            return None;
        };
        match size_derivation(measured, request) {
            SizeDerivation::Invalid => None,
            derivation => Some((measurement.estimate_for(request).total_bytes(), derivation)),
        }
    }
}

/// Reading a file the user opened.
pub enum Probe {
    Idle,
    Running,
    Failed(String),
}

pub enum CropDetection {
    Idle,
    Running,
}

/// The open source and everything chosen for it alone.
pub struct Source {
    pub media: MediaInfo,
    pub trim: Trim,
    pub playhead: f64,
    pub audio_tracks: BTreeSet<u32>,
    /// Subtitle streams picked by hand, for [`crate::SubtitleSelection::Manual`].
    pub subtitle_tracks: BTreeSet<u32>,
    /// The folder the encode is saved in; the field below edits only the file name.
    pub output_folder: PathBuf,
    pub output: TextEdit,
    /// Whether the last checked output path exists, with the path it was checked for.
    pub output_status: Option<(PathBuf, bool)>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Trim {
    pub start: f64,
    pub end: f64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Video,
    Audio,
    Subtitles,
    Picture,
}

impl Tab {
    pub const ALL: [Self; 4] = [Self::Video, Self::Audio, Self::Subtitles, Self::Picture];
}

pub struct Presets {
    pub builtin: Preset,
    /// The custom preset in use, by name; it wins over `more` and `builtin`.
    pub custom: Option<String>,
    /// The HandBrake preset in use, by name; it wins over `builtin`.
    pub more: Option<String>,
    pub saved: Vec<CustomPreset>,
}

/// The one dialog that can be open at a time.
#[expect(
    clippy::large_enum_variant,
    reason = "there is only ever one, held inline in `App`"
)]
pub enum Modal {
    None,
    /// "Replace existing file?" for a job that would overwrite something.
    Replace(PendingAdd),
    SavePreset {
        name: TextEdit,
        description: TextEdit,
    },
    /// Closing the window while an encode runs.
    Quit,
}

/// A job waiting on the "replace existing file?" confirmation.
pub struct PendingAdd {
    pub request: EncodeRequest,
    pub start: bool,
    pub replaces: Option<JobId>,
}

/// A pointer drag on the timeline or crop box, holding what it started from so Escape can
/// put it back.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Drag {
    Idle,
    Trim(Trim),
    Crop(crate::CropMargins),
}

/// Kit controls' own state: drafts for number fields, open state for pickers.
#[derive(Default)]
pub struct Controls {
    pub quality: NumberFieldState,
    pub start: NumberFieldState,
    pub end: NumberFieldState,
    pub crop: [NumberFieldState; 4],
    pub max_width: NumberFieldState,
    pub max_height: NumberFieldState,
    pub preset_picker: SelectState,
    pub encoder_picker: SelectState,
    pub bitrate_picker: SelectState,
    pub resolution_picker: SelectState,
    pub frame_rate_picker: SelectState,
    pub subtitle_picker: SelectState,
    pub languages: ComboboxState,
    pub more_presets: ComboboxState,
    pub preset_menu: bool,
    /// Takes edits that reach a dialog's text field after the dialog closed in the same frame.
    pub discard: TextEdit,
}

/// File system questions answered off the UI thread.
pub struct Checks {
    /// Does the output path exist?
    pub output: Latest<(PathBuf, bool)>,
    /// A free output path for a source: `(source, suggestion)`.
    pub suggestion: Latest<(PathBuf, PathBuf)>,
}

impl Checks {
    pub fn new() -> Self {
        Self {
            output: Latest::default().debounce(std::time::Duration::from_millis(120)),
            suggestion: Latest::default(),
        }
    }

    pub fn set_waker(&self, waker: &Waker) {
        self.output.set_waker(waker.clone());
        self.suggestion.set_waker(waker.clone());
    }

    pub fn cancel(&self) {
        self.output.cancel();
        self.suggestion.cancel();
    }
}

impl App {
    pub fn new(coordinator: Coordinator, store: Store, waker: Arc<OnceLock<Waker>>) -> Self {
        let mut problems = Vec::new();
        let saved = store.load_presets().unwrap_or_else(|error| {
            problems.push(format!("Could not load custom presets: {error}"));
            Vec::new()
        });
        let session = store.load_session().unwrap_or_else(|error| {
            problems.push(format!("Could not restore last session: {error}"));
            None
        });
        let session = session.unwrap_or_else(|| crate::persistence::Session {
            settings: Preset::Balanced.settings(),
            preset: Preset::Balanced,
            custom_preset: None,
            more_preset: None,
            output_dir: None,
        });
        let mut settings = session.settings;
        // Crop belongs to a particular source, so it never carries over between launches.
        settings.crop = crate::CropMargins::ZERO;
        let custom = session
            .custom_preset
            .filter(|name| saved.iter().any(|preset| &preset.name == name));
        let more = session
            .more_preset
            .filter(|name| handbrake::find(name).is_some());
        let mut app = Self {
            coordinator,
            store,
            waker,
            backend: "Detecting backend…".into(),
            encoders: Encoders::Detecting,
            probe: Probe::Idle,
            source: None,
            preview: Preview::default(),
            pixels: Pixels::new(),
            settings,
            presets: Presets {
                builtin: session.preset,
                custom,
                more,
                saved,
            },
            output_dir: session.output_dir,
            jobs: Vec::new(),
            crop_detection: CropDetection::Idle,
            estimate: Estimate::Idle,
            estimate_id: 0,
            tab: Tab::Video,
            modal: Modal::None,
            drag: Drag::Idle,
            notice: Notice::default(),
            controls: Controls::default(),
            drop_hover: false,
            checks: Checks::new(),
            window_title: String::new(),
        };
        if let Some(problem) = problems.pop() {
            app.notice.set_pending_error(problem);
        }
        app
    }

    pub fn duration(&self) -> f64 {
        self.source
            .as_ref()
            .map_or(0.0, |source| source.media.duration_secs)
    }

    pub fn running_job(&self) -> Option<&JobSnapshot> {
        self.jobs.iter().find(|job| job.state == JobState::Running)
    }

    pub fn current_custom_preset(&self) -> Option<&CustomPreset> {
        let name = self.presets.custom.as_ref()?;
        self.presets
            .saved
            .iter()
            .find(|preset| &preset.name == name)
    }

    pub fn current_more_preset(&self) -> Option<&'static handbrake::MorePreset> {
        self.presets.more.as_deref().and_then(handbrake::find)
    }

    pub fn base_settings(&self) -> EncodeSettings {
        if let Some(preset) = self.current_custom_preset() {
            preset.settings.clone()
        } else if let Some(preset) = self.current_more_preset() {
            preset.settings.clone()
        } else {
            self.presets.builtin.settings()
        }
    }

    pub fn preset_name(&self) -> &str {
        self.presets
            .custom
            .as_deref()
            .or(self.presets.more.as_deref())
            .unwrap_or(self.presets.builtin.name())
    }

    pub fn preset_modified(&self) -> bool {
        let base = EncodeSettings {
            crop: self.settings.crop,
            ..self.base_settings()
        };
        base != self.settings
    }

    /// Batch files and saved presets don't share the current source's crop.
    pub fn settings_without_crop(&self) -> EncodeSettings {
        EncodeSettings {
            crop: crate::CropMargins::ZERO,
            ..self.settings.clone()
        }
    }

    /// Why the batch buttons are disabled, if they are.
    pub fn batch_blocker(&self) -> Option<&'static str> {
        match &self.encoders {
            Encoders::Missing { .. } => Some("Install FFmpeg first — see the setup screen."),
            Encoders::Detecting => Some("Still detecting which encoders this machine supports…"),
            Encoders::Failed(_) => Some("FFmpeg's encoders could not be detected."),
            Encoders::Ready(capabilities)
                if !capabilities
                    .video_encoders
                    .contains(&self.settings.video_encoder) =>
            {
                Some("The selected video encoder is not available on this machine.")
            }
            Encoders::Ready(_) => None,
        }
    }

    /// Why the current source cannot be queued, if it cannot.
    pub fn queue_blocker(&self) -> Option<&'static str> {
        let Some(source) = &self.source else {
            return Some("Open a video first.");
        };
        if let Some(reason) = self.batch_blocker() {
            Some(reason)
        } else if source.output.text.trim().is_empty() {
            Some("Choose where to save the encode.")
        } else if source.trim.end - source.trim.start < MIN_RANGE_SECS {
            Some("The selected range is too short.")
        } else {
            None
        }
    }

    pub fn title(&self) -> String {
        if let Some(job) = self.running_job() {
            format!(
                "{:.0}% · {} — Carbon Disc",
                job.progress * 100.0,
                super::format::file_name(&job.request.input)
            )
        } else if let Some(source) = &self.source {
            format!(
                "{} — Carbon Disc",
                super::format::file_name(&source.media.path)
            )
        } else {
            "Carbon Disc".into()
        }
    }
}

impl Source {
    pub fn new(media: MediaInfo) -> Self {
        let audio_tracks = media
            .audio_streams()
            .next()
            .map(|track| track.index)
            .into_iter()
            .collect();
        Self {
            trim: Trim {
                start: 0.0,
                end: media.duration_secs,
            },
            playhead: 0.0,
            audio_tracks,
            subtitle_tracks: BTreeSet::new(),
            output_folder: PathBuf::new(),
            output: TextEdit::default(),
            output_status: None,
            media,
        }
    }

    /// Where the encode is saved: nowhere while the name is blank.
    pub fn output_path(&self) -> PathBuf {
        let name = self.output.text.trim();
        if name.is_empty() {
            PathBuf::new()
        } else {
            self.output_folder.join(name)
        }
    }

    pub fn set_output(&mut self, path: &Path) {
        self.output_folder = path.parent().unwrap_or(Path::new("")).to_path_buf();
        self.output.replace_text(super::format::file_name(path));
    }

    /// Whether the output path is known to exist already.
    pub fn output_taken(&self) -> bool {
        self.output_status
            .as_ref()
            .is_some_and(|(path, exists)| *exists && *path == self.output_path())
    }

    pub fn size(&self) -> Option<(u32, u32)> {
        let video = self.media.video_stream()?;
        Some((video.width?, video.height?))
    }

    pub fn trimmed(&self) -> bool {
        self.trim.start > 0.0 || self.trim.end < self.media.duration_secs - 0.05
    }
}

impl JobSnapshot {
    pub fn is_pending(&self) -> bool {
        matches!(self.state, JobState::Queued | JobState::Running)
    }
}
