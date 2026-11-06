use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use rune::{FileDialogOptions, Key, KeyEvent, Pixels, TextEdit, Tx};

use crate::{
    AudioTrackSettings, CropMargins, CustomPreset, EncodeRange, EncodeRequest, EncodeSettings,
    engine::ffmpeg::FfmpegEngine,
    model::{AudioEncoder, Container, EngineCapabilities, MediaInfo, Preset},
    persistence::Session,
    queue::{Command, Coordinator, Event, JobId, JobSnapshot, JobState},
};

mod editors;
mod view;

const VIDEO_EXTENSIONS: [&str; 10] = [
    "mp4", "mkv", "webm", "mov", "avi", "m4v", "ts", "mts", "m2ts", "mpg",
];
const RESOLUTION_LIMITS: [(&str, u32, u32); 5] = [
    ("2160p (4K)", 3840, 2160),
    ("1440p", 2560, 1440),
    ("1080p", 1920, 1080),
    ("720p", 1280, 720),
    ("480p", 854, 480),
];
const AUDIO_BITRATES: [u16; 9] = [64, 96, 128, 160, 192, 256, 320, 384, 512];
const MIN_RANGE_SECS: f64 = 0.1;

/// Opens the window and runs until it closes. `rune_args` are Rune's own flags.
pub fn run(initial_path: Option<PathBuf>, rune_args: Vec<String>) {
    let spec = rune::AppSpec {
        min_size: Some((960.0, 600.0)),
        poll: Some(App::poll),
        on_key: Some(App::on_key),
        ..rune::AppSpec::new(
            "Carbon Disc",
            (1360.0, 900.0),
            || unreachable!("App::init supplies the state"),
            view::view,
        )
    };
    let app = rune::App::new(spec)
        .args(rune_args)
        .on_close(|app, _| app.save_session());
    let handle = app.handle();
    app.init(move || {
        let coordinator =
            Coordinator::spawn_with_notify(Arc::new(FfmpegEngine::default()), move || {
                handle.update_if(|app: &mut App, _| app.drain_events())
            });
        App::new(coordinator, initial_path)
    })
    .run();
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Video,
    Audio,
    Picture,
}

enum Status {
    Info(String),
    Error(String),
}

/// A job waiting on the "replace existing file?" confirmation.
struct PendingAdd {
    request: EncodeRequest,
    start: bool,
    replaces: Option<JobId>,
}

/// Text fields for numbers that other controls also change. A field shows its value again
/// whenever it is not being typed in.
#[derive(Default)]
struct Fields {
    quality: TextEdit,
    start: TextEdit,
    end: TextEdit,
    crop: [TextEdit; 4],
    max_width: TextEdit,
    max_height: TextEdit,
}

pub struct App {
    coordinator: Coordinator,
    backend: String,
    media: Option<MediaInfo>,
    probing: bool,
    probe_error: Option<String>,
    settings: EncodeSettings,
    preset: Preset,
    custom_preset: Option<String>,
    custom_presets: Vec<CustomPreset>,
    output: TextEdit,
    output_dir: Option<PathBuf>,
    trim_start: f64,
    trim_end: f64,
    playhead: f64,
    preview: Pixels,
    has_preview: bool,
    preview_loading: bool,
    preview_error: Option<String>,
    preview_due: Option<Instant>,
    preview_fast_seek: bool,
    next_preview_id: u64,
    active_preview_id: Option<u64>,
    audio_tracks: BTreeSet<u32>,
    pending_add: Option<PendingAdd>,
    status: Option<Status>,
    jobs: Vec<JobSnapshot>,
    capabilities: Option<EngineCapabilities>,
    capability_error: Option<String>,
    detecting_crop: bool,
    /// Name and description fields while the "Save preset" dialog is open.
    preset_dialog: Option<(TextEdit, TextEdit)>,
    tab: Tab,
    /// The key of the open select or menu.
    open_menu: Option<&'static str>,
    /// The crop or trim range when the current drag began.
    crop_drag: Option<CropMargins>,
    trim_drag: Option<(f64, f64)>,
    fields: Fields,
    drop_hover: bool,
    window_title: String,
}

impl App {
    fn new(coordinator: Coordinator, initial_path: Option<PathBuf>) -> Self {
        let probing = initial_path.is_some();
        if let Some(path) = initial_path {
            coordinator.send(Command::Probe(path));
        }
        let mut status = None;
        let custom_presets = crate::persistence::load_presets().unwrap_or_else(|error| {
            status = Some(Status::Error(format!(
                "Could not load custom presets: {error}"
            )));
            Vec::new()
        });
        let session = crate::persistence::load_session().unwrap_or_else(|error| {
            status = Some(Status::Error(format!(
                "Could not restore last session: {error}"
            )));
            None
        });
        let session = session.unwrap_or_else(|| Session {
            settings: Preset::Balanced.settings(),
            preset: Preset::Balanced,
            custom_preset: None,
            output_dir: None,
        });
        let mut settings = session.settings;
        // Crop belongs to a particular source, so it never carries over between launches.
        settings.crop = CropMargins::ZERO;
        let custom_preset = session
            .custom_preset
            .filter(|name| custom_presets.iter().any(|preset| &preset.name == name));
        Self {
            coordinator,
            backend: "Detecting backend…".into(),
            media: None,
            probing,
            probe_error: None,
            settings,
            preset: session.preset,
            custom_preset,
            custom_presets,
            output: TextEdit::default(),
            output_dir: session.output_dir,
            trim_start: 0.0,
            trim_end: 0.0,
            playhead: 0.0,
            preview: Pixels::new(),
            has_preview: false,
            preview_loading: false,
            preview_error: None,
            preview_due: None,
            preview_fast_seek: false,
            next_preview_id: 1,
            active_preview_id: None,
            audio_tracks: BTreeSet::new(),
            pending_add: None,
            status,
            jobs: Vec::new(),
            capabilities: None,
            capability_error: None,
            detecting_crop: false,
            preset_dialog: None,
            tab: Tab::Video,
            open_menu: None,
            crop_drag: None,
            trim_drag: None,
            fields: Fields::default(),
            drop_hover: false,
            window_title: String::new(),
        }
    }

    /// Applies everything the coordinator has sent. True when anything arrived.
    fn drain_events(&mut self) -> bool {
        let mut changed = false;
        while let Some(event) = self.coordinator.try_recv() {
            changed = true;
            match event {
                Event::Backend(name) => self.backend = name,
                Event::ProbeStarted => {
                    self.probing = true;
                    self.probe_error = None;
                    self.next_preview_id += 1;
                    self.active_preview_id = None;
                    self.preview_loading = false;
                    self.has_preview = false;
                    self.preview_error = None;
                    self.preview_due = None;
                }
                Event::ProbeFinished(Ok(media)) => {
                    self.probing = false;
                    self.audio_tracks.clear();
                    if let Some(first_audio) = media.audio_streams().next() {
                        self.audio_tracks.insert(first_audio.index);
                    }
                    self.trim_start = 0.0;
                    self.trim_end = media.duration_secs;
                    self.playhead = 0.0;
                    self.preview_fast_seek = false;
                    self.preview_due = Some(Instant::now());
                    self.settings.crop = CropMargins::ZERO;
                    self.detecting_crop = false;
                    let output = self.suggested_output(&media.path, None);
                    self.output.replace_text(output.display().to_string());
                    self.media = Some(media);
                }
                Event::ProbeFinished(Err(error)) => {
                    self.probing = false;
                    self.probe_error = Some(error);
                }
                Event::PreviewStarted { id, at_secs } => {
                    if self.active_preview_id == Some(id) && (at_secs - self.playhead).abs() < 0.051
                    {
                        self.preview_loading = true;
                    }
                }
                Event::PreviewFinished {
                    id,
                    at_secs,
                    result,
                } => {
                    if self.active_preview_id == Some(id) {
                        self.preview_loading = false;
                        self.active_preview_id = None;
                    }
                    if self.active_preview_id.is_none()
                        && id + 1 == self.next_preview_id
                        && (at_secs - self.playhead).abs() < 0.051
                    {
                        match result {
                            Ok(frame) => {
                                self.preview.set(frame.width, frame.height, frame.rgba);
                                self.has_preview = true;
                                self.preview_error = None;
                            }
                            Err(error) => self.preview_error = Some(error),
                        }
                    }
                }
                Event::CropDetected(result) => {
                    self.detecting_crop = false;
                    self.status = Some(match result {
                        Ok(crop) if crop.is_zero() => Status::Info("No black bars found".into()),
                        Ok(crop) => {
                            self.settings.crop = crop;
                            Status::Info(format!(
                                "Cropped black bars: {} top, {} bottom, {} left, {} right",
                                crop.top, crop.bottom, crop.left, crop.right
                            ))
                        }
                        Err(error) => {
                            Status::Error(format!("Could not detect black bars: {error}"))
                        }
                    });
                }
                Event::Capabilities(Ok(capabilities)) => {
                    self.capabilities = Some(capabilities);
                    self.capability_error = None;
                }
                Event::Capabilities(Err(error)) => self.capability_error = Some(error),
                Event::BatchProgress { current, total } => {
                    self.status = Some(Status::Info(format!("Reading {current} of {total}…")));
                }
                Event::BatchFinished { added, failed } => {
                    let files = plural(added, "file");
                    self.status = Some(if failed == 0 {
                        Status::Info(format!("Queued {added} {files}"))
                    } else {
                        Status::Error(format!(
                            "Queued {added} {files}; {failed} could not be read"
                        ))
                    });
                }
                Event::Notice(message) => self.status = Some(Status::Error(message)),
                Event::Snapshot(snapshot) => self.merge_snapshot(snapshot),
            }
        }
        changed
    }

    /// Runs before every frame: sends a due preview request, refreshes number fields that
    /// aren't being edited and keeps the window title current.
    fn poll(&mut self, _clock: f64, tx: &mut Tx) -> bool {
        let mut changed = false;
        if let Some(due) = self.preview_due {
            let now = Instant::now();
            if due <= now {
                self.dispatch_preview();
                changed = true;
            } else {
                tx.wake_after(due - now);
            }
        }
        changed |= self.sync_fields();
        let title = self.title();
        if title != self.window_title {
            tx.set_title(title.clone());
            self.window_title = title;
        }
        changed
    }

    fn sync_fields(&mut self) -> bool {
        let crop = self.settings.crop;
        let [top, bottom, left, right] = &mut self.fields.crop;
        let values = [
            (&mut self.fields.quality, self.settings.quality.to_string()),
            (
                &mut self.fields.start,
                format_timecode(self.trim_start, true),
            ),
            (&mut self.fields.end, format_timecode(self.trim_end, true)),
            (top, crop.top.to_string()),
            (bottom, crop.bottom.to_string()),
            (left, crop.left.to_string()),
            (right, crop.right.to_string()),
            (
                &mut self.fields.max_width,
                opt_string(self.settings.max_width),
            ),
            (
                &mut self.fields.max_height,
                opt_string(self.settings.max_height),
            ),
        ];
        let mut changed = false;
        for (edit, value) in values {
            if !edit.focused && edit.text != value {
                edit.replace_text(value);
                changed = true;
            }
        }
        changed
    }

    fn on_key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        if event.is_command('o') {
            self.open_source(tx);
            return true;
        }
        if self.media.is_none() || tx.focused().is_some() {
            return false;
        }
        let step = if event.mods.shift { 10.0 } else { 1.0 };
        match &event.key {
            Key::Left => self.seek(self.playhead - step),
            Key::Right => self.seek(self.playhead + step),
            Key::Text(text) if text.eq_ignore_ascii_case("i") => self.set_start_at_playhead(),
            Key::Text(text) if text.eq_ignore_ascii_case("o") => self.set_end_at_playhead(),
            _ => return false,
        }
        true
    }

    fn title(&self) -> String {
        if let Some(job) = self.jobs.iter().find(|job| job.state == JobState::Running) {
            format!(
                "{:.0}% · {} — Carbon Disc",
                job.progress * 100.0,
                file_name(&job.request.input)
            )
        } else if let Some(media) = &self.media {
            format!("{} — Carbon Disc", file_name(&media.path))
        } else {
            "Carbon Disc".into()
        }
    }

    fn merge_snapshot(&mut self, snapshot: Vec<JobSnapshot>) {
        // Progress events contain only the active job; full coordinator snapshots replace the list.
        if let [update] = snapshot.as_slice()
            && update.state == JobState::Running
            && let Some(job) = self.jobs.iter_mut().find(|job| job.id == update.id)
        {
            *job = update.clone();
            return;
        }
        self.jobs = snapshot;
    }

    fn save_session(&mut self) {
        // Nothing useful can be shown to the user at this point, so a failed save is ignored.
        let _ = crate::persistence::save_session(&Session {
            settings: self.settings_without_crop(),
            preset: self.preset,
            custom_preset: self.custom_preset.clone(),
            output_dir: self.output_dir.clone(),
        });
    }

    fn output_path(&self) -> PathBuf {
        PathBuf::from(self.output.text.trim())
    }

    /// Why the batch buttons are disabled, if they are.
    fn batch_blocker(&self) -> Option<&'static str> {
        match &self.capabilities {
            None => Some("Still detecting which encoders this machine supports…"),
            Some(capabilities)
                if !capabilities
                    .video_encoders
                    .contains(&self.settings.video_encoder) =>
            {
                Some("The selected video encoder is not available on this machine.")
            }
            Some(_) => None,
        }
    }

    /// Why the current source cannot be queued, if it cannot.
    fn queue_blocker(&self) -> Option<&'static str> {
        if self.media.is_none() {
            Some("Open a video first.")
        } else if let Some(reason) = self.batch_blocker() {
            Some(reason)
        } else if self.output.text.trim().is_empty() {
            Some("Choose where to save the encode.")
        } else if self.trim_end - self.trim_start < MIN_RANGE_SECS {
            Some("The selected range is too short.")
        } else {
            None
        }
    }

    fn open_source(&mut self, tx: &mut Tx) {
        let options = FileDialogOptions::default()
            .filter("Video", &VIDEO_EXTENSIONS)
            .filter("All files", &["*"]);
        tx.open_file(options, |app: &mut App, result, _| match result {
            Ok(Some(path)) => app.coordinator.send(Command::Probe(path)),
            Ok(None) => {}
            Err(error) => app.status = Some(Status::Error(error.to_string())),
        });
    }

    fn queue_folder_dialog(&mut self, tx: &mut Tx) {
        tx.open_folder(
            FileDialogOptions::default(),
            |app: &mut App, result, _| match result {
                Ok(Some(path)) => app.queue_folder(path),
                Ok(None) => {}
                Err(error) => app.status = Some(Status::Error(error.to_string())),
            },
        );
    }

    fn queue_files(&mut self, paths: Vec<PathBuf>) {
        let count = paths.len();
        self.status = Some(Status::Info(format!(
            "Reading {count} {}…",
            plural(count, "file")
        )));
        self.coordinator.send(Command::BatchFiles {
            paths,
            settings: self.settings_without_crop(),
        });
    }

    fn queue_folder(&mut self, path: PathBuf) {
        self.status = Some(Status::Info(format!("Scanning {}…", path.display())));
        self.coordinator.send(Command::BatchFolder {
            path,
            settings: self.settings_without_crop(),
        });
    }

    /// Batch files and saved presets don't share the current source's crop.
    fn settings_without_crop(&self) -> EncodeSettings {
        EncodeSettings {
            crop: CropMargins::ZERO,
            ..self.settings.clone()
        }
    }

    /// A single dropped file opens for editing; several files or folders are queued.
    fn handle_dropped(&mut self, paths: &[PathBuf]) {
        self.drop_hover = false;
        if let [path] = paths
            && path.is_file()
        {
            self.coordinator.send(Command::Probe(path.clone()));
            return;
        }
        if let Some(reason) = self.batch_blocker() {
            self.status = Some(Status::Error(format!("Cannot queue files yet. {reason}")));
            return;
        }
        let (folders, files): (Vec<_>, Vec<_>) = paths.iter().cloned().partition(|p| p.is_dir());
        for folder in folders {
            self.queue_folder(folder);
        }
        if !files.is_empty() {
            self.queue_files(files);
        }
    }

    fn build_request(&self) -> Option<EncodeRequest> {
        let media = self.media.as_ref()?;
        let whole = self.trim_start <= 0.0 && self.trim_end >= media.duration_secs - 0.05;
        Some(EncodeRequest {
            input: media.path.clone(),
            output: self.output_path(),
            source_duration_secs: media.duration_secs,
            source_width: media.video_stream().and_then(|stream| stream.width),
            source_height: media.video_stream().and_then(|stream| stream.height),
            range: if whole {
                EncodeRange::ALL
            } else {
                EncodeRange::new(self.trim_start, self.trim_end)
            },
            audio_tracks: self
                .audio_tracks
                .iter()
                .map(|&source_index| AudioTrackSettings {
                    source_index,
                    encoder: self.settings.audio_encoder,
                    bitrate_kbps: self.settings.audio_bitrate_kbps,
                })
                .collect(),
            overwrite: false,
            settings: self.settings.clone(),
        })
    }

    fn add_current(&mut self, start: bool) {
        if let Some(request) = self.build_request() {
            self.submit(request, start, None);
        }
    }

    /// Validates a request and either queues it or asks before replacing an existing file.
    fn submit(&mut self, request: EncodeRequest, start: bool, replaces: Option<JobId>) {
        if let Err(error) = request.validate() {
            self.status = Some(Status::Error(capitalize(&error.to_string())));
            return;
        }
        if self.jobs.iter().any(|job| {
            Some(job.id) != replaces && job.is_pending() && job.request.output == request.output
        }) {
            self.status = Some(Status::Error(format!(
                "Another queued job already saves to {}",
                request.output.display()
            )));
            return;
        }
        let pending = PendingAdd {
            request,
            start,
            replaces,
        };
        if pending.request.output.exists() {
            self.pending_add = Some(pending);
        } else {
            self.enqueue(pending);
        }
    }

    fn enqueue(&mut self, pending: PendingAdd) {
        let PendingAdd {
            request,
            start,
            replaces,
        } = pending;
        if let Some(id) = replaces {
            self.coordinator.send(Command::Remove(id));
        }
        let name = file_name(&request.output);
        let output = request.output.clone();
        self.coordinator.send(Command::Add(request));
        self.status = Some(Status::Info(if start {
            self.coordinator.send(Command::Start);
            format!("Encoding {name}")
        } else {
            format!("Added {name} to the queue")
        }));
        // Move the destination along so queueing another clip from this source does not collide.
        if replaces.is_none()
            && self.output_path() == output
            && let Some(media) = &self.media
        {
            let next = self.suggested_output(&media.path, Some(&output));
            self.output.replace_text(next.display().to_string());
        }
    }

    fn retry(&mut self, id: JobId) {
        if let Some(job) = self.jobs.iter().find(|job| job.id == id) {
            let mut request = job.request.clone();
            request.overwrite = false;
            self.submit(request, false, Some(id));
        }
    }

    /// `<stem>-encoded.<ext>` in the remembered output folder (or beside the source),
    /// numbered so it never collides with an existing file or a queued job.
    fn suggested_output(&self, input: &Path, also_taken: Option<&Path>) -> PathBuf {
        let folder = self
            .output_dir
            .as_deref()
            .filter(|folder| folder.is_dir())
            .or_else(|| input.parent())
            .unwrap_or(Path::new(""));
        let stem = input.file_stem().unwrap_or_default().to_string_lossy();
        let extension = self.settings.container.extension();
        let taken = |candidate: &Path| {
            candidate == input
                || candidate.exists()
                || also_taken == Some(candidate)
                || self
                    .jobs
                    .iter()
                    .any(|job| job.is_pending() && job.request.output == candidate)
        };
        let mut candidate = folder.join(format!("{stem}-encoded.{extension}"));
        for number in 2..1000 {
            if !taken(&candidate) {
                break;
            }
            candidate = folder.join(format!("{stem}-encoded-{number}.{extension}"));
        }
        candidate
    }

    fn sync_output_extension(&mut self) {
        if !self.output.text.trim().is_empty() {
            let path = self
                .output_path()
                .with_extension(self.settings.container.extension());
            self.output.replace_text(path.display().to_string());
        }
    }

    /// Switches presets while keeping the crop, which describes the source rather than the preset.
    fn apply_settings(&mut self, settings: EncodeSettings) {
        self.settings = EncodeSettings {
            crop: self.settings.crop,
            ..settings
        };
        self.reconcile_formats();
    }

    fn base_settings(&self) -> EncodeSettings {
        self.current_custom_preset()
            .map_or_else(|| self.preset.settings(), |preset| preset.settings.clone())
    }

    fn current_custom_preset(&self) -> Option<&CustomPreset> {
        let name = self.custom_preset.as_ref()?;
        self.custom_presets
            .iter()
            .find(|preset| &preset.name == name)
    }

    fn preset_modified(&self) -> bool {
        let base = EncodeSettings {
            crop: self.settings.crop,
            ..self.base_settings()
        };
        base != self.settings
    }

    /// Keeps the container and audio codec compatible after the video encoder changes.
    fn reconcile_formats(&mut self) {
        let settings = &mut self.settings;
        if !settings.container.supports_video(settings.video_encoder) {
            settings.container = Container::Matroska;
        }
        if !settings.container.supports_audio(settings.audio_encoder) {
            settings.audio_encoder = AudioEncoder::Opus;
        }
        let range = settings.video_encoder.quality_range();
        settings.quality = settings.quality.clamp(*range.start(), *range.end());
        self.sync_output_extension();
    }

    fn save_preset(&mut self) {
        let Some((name, description)) = self.preset_dialog.take() else {
            return;
        };
        let name = name.text.trim().to_owned();
        let preset = CustomPreset {
            name: name.clone(),
            description: description.text.trim().to_owned(),
            settings: self.settings_without_crop(),
        };
        match self.custom_presets.iter_mut().find(|p| p.name == name) {
            Some(existing) => *existing = preset,
            None => self.custom_presets.push(preset),
        }
        self.status = Some(Status::Info(format!("Saved preset “{name}”")));
        self.custom_preset = Some(name);
        self.save_custom_presets();
    }

    fn delete_preset(&mut self) {
        if let Some(name) = self.custom_preset.take() {
            self.custom_presets.retain(|preset| preset.name != name);
            self.save_custom_presets();
            self.status = Some(Status::Info(format!("Deleted preset “{name}”")));
        }
    }

    fn import_presets(&mut self, path: &Path) {
        match crate::persistence::import_presets(path) {
            Ok(imported) => {
                let count = imported.len();
                for preset in imported {
                    match self
                        .custom_presets
                        .iter_mut()
                        .find(|p| p.name == preset.name)
                    {
                        Some(existing) => *existing = preset,
                        None => self.custom_presets.push(preset),
                    }
                }
                self.save_custom_presets();
                self.status = Some(Status::Info(format!(
                    "Imported {count} {}",
                    plural(count, "preset")
                )));
            }
            Err(error) => self.status = Some(Status::Error(format!("Import failed: {error}"))),
        }
    }

    fn save_custom_presets(&mut self) {
        if let Err(error) = crate::persistence::save_presets(&self.custom_presets) {
            self.status = Some(Status::Error(format!("Could not save presets: {error}")));
        }
    }

    fn detect_crop(&mut self) {
        let Some(media) = &self.media else {
            return;
        };
        let Some((width, height)) = source_size(media) else {
            return;
        };
        self.detecting_crop = true;
        self.status = Some(Status::Info("Looking for black bars…".into()));
        self.coordinator.send(Command::DetectCrop {
            path: media.path.clone(),
            duration_secs: media.duration_secs,
            width,
            height,
        });
    }

    fn schedule_preview(&mut self, fast_seek: bool) {
        self.preview_fast_seek = fast_seek;
        let delay = if fast_seek { 35 } else { 80 };
        self.preview_due = Some(Instant::now() + Duration::from_millis(delay));
    }

    fn duration(&self) -> f64 {
        self.media.as_ref().map_or(0.0, |media| media.duration_secs)
    }

    fn seek(&mut self, at_secs: f64) {
        self.playhead = at_secs.clamp(0.0, (self.duration() - MIN_RANGE_SECS).max(0.0));
        self.schedule_preview(false);
    }

    fn set_trim(&mut self, start: f64, end: f64) {
        let duration = self.duration();
        self.trim_start = start.clamp(0.0, (duration - MIN_RANGE_SECS).max(0.0));
        self.trim_end = end.clamp(self.trim_start + MIN_RANGE_SECS, duration);
    }

    fn set_start_at_playhead(&mut self) {
        let end = if self.trim_end - self.playhead < MIN_RANGE_SECS {
            self.duration()
        } else {
            self.trim_end
        };
        self.set_trim(self.playhead, end);
    }

    fn set_end_at_playhead(&mut self) {
        let start = if self.playhead - self.trim_start < MIN_RANGE_SECS {
            0.0
        } else {
            self.trim_start
        };
        self.set_trim(start, self.playhead);
    }

    fn dispatch_preview(&mut self) {
        self.preview_due = None;
        if let Some(media) = &self.media {
            let id = self.next_preview_id;
            self.next_preview_id += 1;
            self.active_preview_id = Some(id);
            self.preview_loading = true;
            self.coordinator.send(Command::Preview {
                id,
                path: media.path.clone(),
                at_secs: self.playhead,
                fast_seek: self.preview_fast_seek,
            });
        }
    }
}

impl JobSnapshot {
    fn is_pending(&self) -> bool {
        matches!(self.state, JobState::Queued | JobState::Running)
    }
}

fn source_size(media: &MediaInfo) -> Option<(u32, u32)> {
    let video = media.video_stream()?;
    Some((video.width?, video.height?))
}

fn opt_string(value: Option<u32>) -> String {
    value.map_or_else(String::new, |value| value.to_string())
}

fn plural(count: usize, word: &str) -> String {
    if count == 1 {
        word.to_owned()
    } else {
        format!("{word}s")
    }
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn format_timecode(seconds: f64, precise: bool) -> String {
    let seconds = seconds.max(0.0);
    let total = seconds as u64;
    let clock = format!(
        "{:02}:{:02}:{:02}",
        total / 3600,
        total / 60 % 60,
        total % 60
    );
    if precise {
        let millis = ((seconds.fract() * 1000.0).round() as u64).min(999);
        format!("{clock}.{millis:03}")
    } else {
        clock
    }
}

/// Accepts `90`, `90.5`, `1:30`, `1:30.5` and `0:01:30.500`.
fn parse_timecode(text: &str) -> Option<f64> {
    let parts: Vec<_> = text.trim().split(':').collect();
    if parts.len() > 3 {
        return None;
    }
    let mut seconds = 0.0;
    for (index, part) in parts.iter().enumerate() {
        let value: f64 = part.trim().parse().ok()?;
        let is_last = index == parts.len() - 1;
        if !value.is_finite() || value < 0.0 || (!is_last && value.fract() != 0.0) {
            return None;
        }
        seconds = seconds * 60.0 + value;
    }
    Some(seconds)
}

fn format_eta(seconds: f64) -> String {
    let total = seconds.max(0.0).round() as u64;
    if total >= 3600 {
        format!("{}h {:02}m", total / 3600, total / 60 % 60)
    } else if total >= 60 {
        format!("{}m {:02}s", total / 60, total % 60)
    } else {
        format!("{total}s")
    }
}

fn scaled_dimensions(width: u32, height: u32, settings: &EncodeSettings) -> (u32, u32) {
    let limit =
        |max: Option<u32>, size: u32| max.map_or(1.0, |max| f64::from(max) / f64::from(size));
    let scale = limit(settings.max_width, width)
        .min(limit(settings.max_height, height))
        .min(1.0);
    let scaled = |size: u32| ((f64::from(size) * scale).round() as u32).max(2) & !1;
    (scaled(width), scaled(height))
}

fn bytes(value: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut n = value as f64;
    let mut unit = 0;
    while n >= 1000.0 && unit < UNITS.len() - 1 {
        n /= 1000.0;
        unit += 1;
    }
    format!("{n:.1} {}", UNITS[unit])
}

/// Opens the system file manager at the encoded file.
fn reveal(path: &Path) -> std::io::Result<()> {
    let mut command = if cfg!(target_os = "windows") {
        let mut command = std::process::Command::new("explorer");
        command.arg(format!("/select,{}", path.display()));
        command
    } else if cfg!(target_os = "macos") {
        let mut command = std::process::Command::new("open");
        command.arg("-R").arg(path);
        command
    } else {
        let mut command = std::process::Command::new("xdg-open");
        command.arg(path.parent().unwrap_or(Path::new(".")));
        command
    };
    let mut child = command.spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timecodes_parse_in_common_forms() {
        assert_eq!(parse_timecode("90"), Some(90.0));
        assert_eq!(parse_timecode("1:30.5"), Some(90.5));
        assert_eq!(parse_timecode("01:01:30.250"), Some(3690.25));
        assert_eq!(parse_timecode(&format_timecode(75.125, true)), Some(75.125));
        assert_eq!(parse_timecode("1.5:00"), None);
        assert_eq!(parse_timecode("abc"), None);
        assert_eq!(parse_timecode("1:2:3:4"), None);
    }

    #[test]
    fn eta_is_compact() {
        assert_eq!(format_eta(42.0), "42s");
        assert_eq!(format_eta(192.0), "3m 12s");
        assert_eq!(format_eta(3720.0), "1h 02m");
    }
}
