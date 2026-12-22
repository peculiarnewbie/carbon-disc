//! What the controls do. Handlers in the view call these; none of them touches the file
//! system on the UI thread (the coordinator and background checks do).

use std::path::{Path, PathBuf};

use rune::{FileDialogOptions, Tx};

use super::{
    format::install_command,
    format::{capitalize, file_name, plural},
    handbrake,
    notice::Tone,
    preview,
    state::{App, CropDetection, Encoders, MIN_RANGE_SECS, Modal, PendingAdd, Trim},
};
use crate::{
    AudioTrackSettings, CustomPreset, EncodeRange, EncodeRequest, EncodeSettings,
    model::{AudioEncoder, Container, Preset},
    queue::{Command, JobId},
    resolve_subtitles,
};

pub const VIDEO_EXTENSIONS: [&str; 10] = [
    "mp4", "mkv", "webm", "mov", "avi", "m4v", "ts", "mts", "m2ts", "mpg",
];

impl App {
    pub fn open_dialog(&mut self, tx: &mut Tx) {
        let options = FileDialogOptions::default()
            .filter("Video", &VIDEO_EXTENSIONS)
            .filter("All files", &["*"]);
        tx.open_file(options, |app: &mut App, result, tx| match result {
            Ok(Some(path)) => app.coordinator.send(Command::Probe(path)),
            Ok(None) => {}
            Err(error) => app.tell(Tone::Problem, error.to_string(), tx),
        });
    }

    pub fn queue_files_dialog(&mut self, tx: &mut Tx) {
        let options = FileDialogOptions::default()
            .filter("Video", &VIDEO_EXTENSIONS)
            .filter("All files", &["*"]);
        tx.open_files(options, |app: &mut App, result, tx| match result {
            Ok(Some(paths)) if !paths.is_empty() => {
                let count = paths.len();
                app.tell(
                    Tone::News,
                    format!("Reading {count} {}…", plural(count, "file")),
                    tx,
                );
                let settings = app.settings_without_crop();
                app.coordinator
                    .send(Command::BatchFiles { paths, settings });
            }
            Ok(_) => {}
            Err(error) => app.tell(Tone::Problem, error.to_string(), tx),
        });
    }

    pub fn queue_folder_dialog(&mut self, tx: &mut Tx) {
        tx.open_folder(
            FileDialogOptions::default(),
            |app: &mut App, result, tx| match result {
                Ok(Some(path)) => {
                    app.tell(Tone::News, format!("Scanning {}…", path.display()), tx);
                    let settings = app.settings_without_crop();
                    app.coordinator
                        .send(Command::BatchFolder { path, settings });
                }
                Ok(None) => {}
                Err(error) => app.tell(Tone::Problem, error.to_string(), tx),
            },
        );
    }

    /// Paths dropped on the window: one video opens for editing, anything else is queued.
    pub fn open_paths(&mut self, paths: Vec<PathBuf>, tx: &mut Tx) {
        self.drop_hover = false;
        if matches!(self.encoders, Encoders::Missing { .. }) {
            self.tell(
                Tone::Problem,
                "Install FFmpeg first — the setup screen shows how.",
                tx,
            );
            return;
        }
        self.coordinator.send(Command::Open {
            paths,
            batch: self.batch_settings(),
        });
    }

    /// "Check again" on the setup screen.
    pub fn recheck_tools(&mut self) {
        if let Encoders::Missing { checking, .. } = &mut self.encoders {
            *checking = true;
            self.coordinator.send(Command::RecheckTools);
        }
    }

    pub fn copy_install_command(&mut self, tx: &mut Tx) {
        tx.copy(install_command());
        self.tell(Tone::News, "Install command copied to the clipboard", tx);
    }

    fn batch_settings(&self) -> Result<EncodeSettings, String> {
        match self.batch_blocker() {
            Some(reason) => Err(reason.to_owned()),
            None => Ok(self.settings_without_crop()),
        }
    }

    // ── Time ────────────────────────────────────────────────────────────────────────────

    /// Moves the playhead and asks for its frame; `dragging` while the pointer still moves.
    pub fn seek(&mut self, at: f64, dragging: bool, tx: &mut Tx) {
        let limit = (self.duration() - MIN_RANGE_SECS).max(0.0);
        let Some(source) = &mut self.source else {
            return;
        };
        source.playhead = at.clamp(0.0, limit);
        let at = source.playhead;
        self.step_preview(
            preview::Event::Seek {
                at,
                dragging,
                now: tx.clock(),
            },
            tx,
        );
    }

    pub fn set_trim(&mut self, start: f64, end: f64) {
        let duration = self.duration();
        if let Some(source) = &mut self.source {
            let start = start.clamp(0.0, (duration - MIN_RANGE_SECS).max(0.0));
            source.trim = Trim {
                start,
                end: end.clamp(start + MIN_RANGE_SECS, duration),
            };
        }
    }

    pub fn trim(&self) -> Trim {
        self.source.as_ref().map_or(
            Trim {
                start: 0.0,
                end: 0.0,
            },
            |source| source.trim,
        )
    }

    pub fn playhead(&self) -> f64 {
        self.source.as_ref().map_or(0.0, |source| source.playhead)
    }

    /// Starts the clip at the playhead (I).
    pub fn mark_in(&mut self) {
        let (trim, at) = (self.trim(), self.playhead());
        let end = if trim.end - at < MIN_RANGE_SECS {
            self.duration()
        } else {
            trim.end
        };
        self.set_trim(at, end);
    }

    /// Ends the clip at the playhead (O).
    pub fn mark_out(&mut self) {
        let (trim, at) = (self.trim(), self.playhead());
        let start = if at - trim.start < MIN_RANGE_SECS {
            0.0
        } else {
            trim.start
        };
        self.set_trim(start, at);
    }

    // ── Queueing ────────────────────────────────────────────────────────────────────────

    pub fn build_request(&self) -> Option<EncodeRequest> {
        let source = self.source.as_ref()?;
        let media = &source.media;
        Some(EncodeRequest {
            input: media.path.clone(),
            output: source.output_path(),
            source_duration_secs: media.duration_secs,
            source_width: media.video_stream().and_then(|stream| stream.width),
            source_height: media.video_stream().and_then(|stream| stream.height),
            range: if source.trimmed() {
                EncodeRange::new(source.trim.start, source.trim.end)
            } else {
                EncodeRange::ALL
            },
            audio_tracks: source
                .audio_tracks
                .iter()
                .map(|&source_index| AudioTrackSettings {
                    source_index,
                    encoder: self.settings.audio_encoder,
                    bitrate_kbps: self.settings.audio_bitrate_kbps,
                })
                .collect(),
            subtitle_tracks: resolve_subtitles(
                &media.streams,
                self.settings.subtitle_selection,
                &self.settings.subtitle_languages,
                &source.subtitle_tracks.iter().copied().collect::<Vec<_>>(),
            ),
            overwrite: false,
            settings: self.settings.clone(),
        })
    }

    pub fn add_current(&mut self, start: bool, tx: &mut Tx) {
        if let Some(request) = self.build_request() {
            // The background check drives the hint; the click asks the disk itself, since a
            // file can appear after the check (one stat on a click is cheap).
            let taken = request.output.exists();
            self.submit(request, start, None, taken, tx);
        }
    }

    /// Validates a request and either queues it or asks before replacing an existing file.
    fn submit(
        &mut self,
        request: EncodeRequest,
        start: bool,
        replaces: Option<JobId>,
        output_exists: bool,
        tx: &mut Tx,
    ) {
        if let Err(error) = request.validate() {
            self.tell(Tone::Problem, capitalize(&error.to_string()), tx);
            return;
        }
        if self.jobs.iter().any(|job| {
            Some(job.id) != replaces && job.is_pending() && job.request.output == request.output
        }) {
            let message = format!(
                "Another queued job already saves to {}",
                request.output.display()
            );
            self.tell(Tone::Problem, message, tx);
            return;
        }
        let pending = PendingAdd {
            request,
            start,
            replaces,
        };
        if output_exists {
            self.modal = Modal::Replace(pending);
        } else {
            self.enqueue(pending, tx);
        }
    }

    pub fn enqueue(&mut self, pending: PendingAdd, tx: &mut Tx) {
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
        // The estimate travels with the job when the measurement still applies to it.
        let estimated_size = self.estimate.bytes_for(&request).map(|(bytes, _)| bytes);
        self.coordinator.send(Command::Add {
            request,
            estimated_size,
        });
        if start {
            self.coordinator.send(Command::Start);
            self.tell(Tone::News, format!("Encoding {name}"), tx);
        } else {
            self.tell(Tone::News, format!("Added {name} to the queue"), tx);
        }
        // Move the destination along so queueing another clip from this source does not collide.
        if replaces.is_none()
            && let Some(source) = &self.source
            && source.output_path() == output
        {
            let input = source.media.path.clone();
            self.request_suggestion(&input, Some(output));
        }
    }

    /// Puts a failed or cancelled job back in the queue. Its output may exist by now (a
    /// restored job says so), so this always asks before replacing it.
    pub fn retry(&mut self, id: JobId, tx: &mut Tx) {
        if let Some(job) = self.jobs.iter().find(|job| job.id == id) {
            let mut request = job.request.clone();
            request.overwrite = false;
            let exists = job
                .error
                .as_deref()
                .is_some_and(|error| error.starts_with("Destination already exists"));
            self.submit(request, false, Some(id), exists, tx);
        }
    }

    /// Finds a free `<stem>-encoded.<ext>` in the remembered output folder (or beside the
    /// source), numbered so it never collides with an existing file or a queued job.
    pub fn request_suggestion(&self, input: &Path, also_taken: Option<PathBuf>) {
        let folder = self.output_dir.clone();
        let extension = self.settings.container.extension();
        let mut taken: Vec<PathBuf> = self
            .jobs
            .iter()
            .filter(|job| job.is_pending())
            .map(|job| job.request.output.clone())
            .collect();
        taken.extend(also_taken);
        self.checks
            .suggestion
            .request(input.to_path_buf(), move |input| {
                let suggestion = suggest_output(&input, folder.as_deref(), extension, &taken);
                (input, suggestion)
            });
    }

    // ── Settings and presets ────────────────────────────────────────────────────────────

    /// Picks a preset by its picker id: `builtin:`, `custom:` or `more:` and its name.
    pub fn choose_preset(&mut self, id: &str) {
        if let Some(name) = id.strip_prefix("builtin:")
            && let Some(preset) = Preset::ALL.into_iter().find(|p| p.name() == name)
        {
            self.presets.builtin = preset;
            self.presets.custom = None;
            self.presets.more = None;
            self.apply_settings(preset.settings());
        } else if let Some(name) = id.strip_prefix("custom:")
            && let Some(custom) = self.presets.saved.iter().find(|p| p.name == name)
        {
            let settings = custom.settings.clone();
            self.presets.custom = Some(name.to_owned());
            self.presets.more = None;
            self.apply_settings(settings);
        } else if let Some(name) = id.strip_prefix("more:")
            && let Some(preset) = handbrake::find(name)
        {
            self.presets.custom = None;
            self.presets.more = Some(preset.name.to_owned());
            self.apply_settings(preset.settings.clone());
        }
    }

    /// Switches presets while keeping the crop, which describes the source rather than the preset.
    pub fn apply_settings(&mut self, settings: EncodeSettings) {
        self.settings = EncodeSettings {
            crop: self.settings.crop,
            ..settings
        };
        self.reconcile_formats();
    }

    /// Keeps the container and audio codec compatible after the video encoder changes.
    pub fn reconcile_formats(&mut self) {
        let settings = &mut self.settings;
        if !settings.container.supports_video(settings.video_encoder) {
            settings.container = Container::Matroska;
        }
        if !settings.container.supports_audio(settings.audio_encoder) {
            settings.audio_encoder = AudioEncoder::Opus;
        }
        let range = settings.video_encoder.quality_range();
        settings.quality = settings.quality.clamp(*range.start(), *range.end());
        let extension = settings.container.extension();
        if let Some(source) = &mut self.source
            && !source.output.text.trim().is_empty()
        {
            let name = Path::new(source.output.text.trim()).with_extension(extension);
            source.output.replace_text(name.display().to_string());
        }
    }

    pub fn open_save_preset(&mut self) {
        let preset = self.current_custom_preset();
        let mut name = rune::TextEdit::new(preset.map_or("", |p| p.name.as_str()));
        name.focused = true;
        let description = rune::TextEdit::new(preset.map_or("", |p| p.description.as_str()));
        self.modal = Modal::SavePreset { name, description };
    }

    pub fn save_preset(&mut self, tx: &mut Tx) {
        let Modal::SavePreset { name, description } = &self.modal else {
            return;
        };
        let (name, description) = (
            name.text.trim().to_owned(),
            description.text.trim().to_owned(),
        );
        if name.is_empty() {
            return;
        }
        self.modal = Modal::None;
        let preset = CustomPreset {
            name: name.clone(),
            description,
            settings: self.settings_without_crop(),
        };
        match self.presets.saved.iter_mut().find(|p| p.name == name) {
            Some(existing) => *existing = preset,
            None => self.presets.saved.push(preset),
        }
        self.tell(Tone::News, format!("Saved preset “{name}”"), tx);
        self.presets.custom = Some(name);
        self.save_custom_presets(tx);
    }

    pub fn delete_preset(&mut self, tx: &mut Tx) {
        if let Some(name) = self.presets.custom.take() {
            self.presets.saved.retain(|preset| preset.name != name);
            self.save_custom_presets(tx);
            self.tell(Tone::News, format!("Deleted preset “{name}”"), tx);
        }
    }

    pub fn import_presets_dialog(&mut self, tx: &mut Tx) {
        let options = FileDialogOptions::default().filter("Carbon Disc presets", &["json"]);
        tx.open_file(options, |app: &mut App, result, tx| match result {
            Ok(Some(path)) => match crate::persistence::import_presets(&path) {
                Ok(imported) => {
                    let count = imported.len();
                    for preset in imported {
                        match app.presets.saved.iter_mut().find(|p| p.name == preset.name) {
                            Some(existing) => *existing = preset,
                            None => app.presets.saved.push(preset),
                        }
                    }
                    app.save_custom_presets(tx);
                    app.tell(
                        Tone::News,
                        format!("Imported {count} {}", plural(count, "preset")),
                        tx,
                    );
                }
                Err(error) => app.tell(Tone::Problem, format!("Import failed: {error}"), tx),
            },
            Ok(None) => {}
            Err(error) => app.tell(Tone::Problem, error.to_string(), tx),
        });
    }

    pub fn export_presets_dialog(&mut self, tx: &mut Tx) {
        let options = FileDialogOptions {
            file_name: Some("carbon-disc-presets.json".into()),
            ..Default::default()
        }
        .filter("Carbon Disc presets", &["json"]);
        tx.save_file(options, |app: &mut App, result, tx| match result {
            Ok(Some(path)) => match crate::persistence::export_presets(&path, &app.presets.saved) {
                Ok(()) => app.tell(
                    Tone::News,
                    format!("Exported presets to {}", path.display()),
                    tx,
                ),
                Err(error) => app.tell(Tone::Problem, format!("Export failed: {error}"), tx),
            },
            Ok(None) => {}
            Err(error) => app.tell(Tone::Problem, error.to_string(), tx),
        });
    }

    fn save_custom_presets(&mut self, tx: &mut Tx) {
        if let Err(error) = self.store.save_presets(&self.presets.saved) {
            self.tell(
                Tone::Problem,
                format!("Could not save presets: {error}"),
                tx,
            );
        }
    }

    pub fn browse_output(&mut self, tx: &mut Tx) {
        let Some(source) = &self.source else {
            return;
        };
        let output = source.output_path();
        let container = self.settings.container;
        let options = FileDialogOptions {
            file_name: output
                .file_name()
                .map(|name| name.to_string_lossy().into_owned()),
            directory: output.parent().map(Path::to_path_buf),
            ..Default::default()
        }
        .filter(container.display_name(), &[container.extension()]);
        tx.save_file(options, move |app: &mut App, result, tx| match result {
            Ok(Some(path)) => {
                app.output_dir = path.parent().map(Path::to_path_buf);
                if let Some(source) = &mut app.source {
                    source.set_output(&path.with_extension(container.extension()));
                }
            }
            Ok(None) => {}
            Err(error) => app.tell(Tone::Problem, error.to_string(), tx),
        });
    }

    pub fn reveal(&mut self, path: &Path, tx: &mut Tx) {
        if let Err(error) = tx.reveal_path(path) {
            self.tell(
                Tone::Problem,
                format!("Could not open the folder: {error}"),
                tx,
            );
        }
    }

    pub fn detect_crop(&mut self, tx: &mut Tx) {
        let Some(source) = &self.source else {
            return;
        };
        let Some((width, height)) = source.size() else {
            return;
        };
        self.crop_detection = CropDetection::Running;
        self.coordinator.send(Command::DetectCrop {
            path: source.media.path.clone(),
            duration_secs: source.media.duration_secs,
            width,
            height,
        });
        self.tell(Tone::News, "Looking for black bars…", tx);
    }
}

/// `<stem>-encoded.<ext>` in `folder` (when it still exists) or beside `input`, numbered past
/// anything that exists or is `taken`. Touches the disk, so it runs off the UI thread.
pub fn suggest_output(
    input: &Path,
    folder: Option<&Path>,
    extension: &str,
    taken: &[PathBuf],
) -> PathBuf {
    let folder = folder
        .filter(|folder| folder.is_dir())
        .or_else(|| input.parent())
        .unwrap_or(Path::new(""));
    let stem = input.file_stem().unwrap_or_default().to_string_lossy();
    let is_taken = |candidate: &Path| {
        candidate == input || candidate.exists() || taken.iter().any(|path| path == candidate)
    };
    let mut candidate = folder.join(format!("{stem}-encoded.{extension}"));
    for number in 2..1000 {
        if !is_taken(&candidate) {
            break;
        }
        candidate = folder.join(format!("{stem}-encoded-{number}.{extension}"));
    }
    candidate
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggestions_skip_existing_and_queued_outputs() {
        let dir = std::env::temp_dir().join(format!("carbon-disc-suggest-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create fixture folder");
        let input = dir.join("clip.mp4");
        std::fs::write(dir.join("clip-encoded.mkv"), b"").expect("create existing output");
        let queued = dir.join("clip-encoded-2.mkv");
        assert_eq!(
            suggest_output(&input, None, "mkv", &[queued]),
            dir.join("clip-encoded-3.mkv")
        );
        assert_eq!(
            suggest_output(&input, Some(&dir.join("gone")), "mp4", &[]),
            dir.join("clip-encoded.mp4")
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}
