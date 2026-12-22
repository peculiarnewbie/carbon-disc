//! Everything that reaches the window from outside a handler: the coordinator's events, the
//! answers to file system checks, and timers. All of it lands in `poll`.

use std::sync::Arc;

use rune::{CloseResponse, Tx, Waker, machine::Attempt};

use super::{
    format::display_aspect,
    format::{file_name, plural},
    notice::{self, Tone},
    preview,
    state::{App, CropDetection, Encoders, Estimate, MIN_RANGE_SECS, Modal, Probe, Source},
};
use crate::{
    CropMargins, SizeDerivation,
    queue::{Command, Event, JobSnapshot, JobState},
    size_derivation,
};

impl App {
    /// `AppSpec::setup`: wire the runtime's waker to the coordinator and background checks.
    pub fn setup(&mut self, waker: Waker) {
        self.checks.set_waker(&waker);
        let _ = self.waker.set(waker);
    }

    /// Runs before every frame. True when anything the view reads changed.
    pub fn poll(&mut self, now: f64, tx: &mut Tx) -> bool {
        let mut changed = self.drain_events(tx);

        let before = self.preview.request.clone();
        self.step_preview(preview::Event::Tick { now }, tx);
        changed |= self.preview.request != before;

        let before = self.notice.phase.clone();
        self.step_notice(notice::Event::Tick { now }, tx);
        changed |= self.notice.phase != before;

        changed |= self.take_checks();
        changed |= self.step_estimate(now, tx);
        if let Some(source) = &self.source {
            let path = source.output_path();
            if !path.as_os_str().is_empty() {
                self.checks.output.request_if_changed(&path, |path| {
                    let exists = path.exists();
                    (path, exists)
                });
            }
        }

        let title = self.title();
        if title != self.window_title {
            tx.set_title(title.clone());
            self.window_title = title;
        }
        changed
    }

    pub fn tell(&mut self, tone: Tone, message: impl Into<String>, tx: &mut Tx) {
        self.step_notice(
            notice::Event::Show {
                message: message.into(),
                tone,
                now: tx.clock(),
            },
            tx,
        );
    }

    pub fn step_notice(&mut self, event: notice::Event, tx: &mut Tx) {
        for effect in self.notice.step(event) {
            match effect {
                notice::Effect::WakeAt(due) => tx.wake_at(due),
            }
        }
    }

    pub fn step_preview(&mut self, event: preview::Event, tx: &mut Tx) {
        for effect in self.preview.step(event) {
            match effect {
                preview::Effect::WakeAt(due) => tx.wake_at(due),
                preview::Effect::Fetch { attempt, at, fast } => {
                    if let Some(source) = &self.source {
                        self.coordinator.send(Command::Preview {
                            id: u64::from(attempt.0),
                            path: source.media.path.clone(),
                            at_secs: at,
                            display_aspect: display_aspect(&source.media),
                            fast_seek: fast,
                        });
                    }
                }
                preview::Effect::Show(frame) => {
                    self.pixels.set(frame.width, frame.height, frame.rgba)
                }
            }
        }
    }

    /// `App::on_close_request`: closing while an encode runs asks first.
    pub fn close_request(&mut self, _tx: &mut Tx) -> CloseResponse {
        if self.running_job().is_some() && !matches!(self.modal, Modal::Quit) {
            self.modal = Modal::Quit;
            CloseResponse::Defer
        } else {
            CloseResponse::Close
        }
    }

    /// `App::on_close`: remember the choices for next time and stop background work.
    pub fn closed(&mut self, _tx: &mut Tx) {
        self.checks.cancel();
        // Nothing useful can be shown to the user at this point, so a failed save is ignored.
        let _ = self.store.save_session(&crate::persistence::Session {
            settings: self.settings_without_crop(),
            preset: self.presets.builtin,
            custom_preset: self.presets.custom.clone(),
            more_preset: self.presets.more.clone(),
            output_dir: self.output_dir.clone(),
        });
    }

    fn take_checks(&mut self) -> bool {
        let mut changed = false;
        if let Some(answer) = self.checks.output.take()
            && let Some(source) = &mut self.source
        {
            source.output_status = Some(answer);
            changed = true;
        }
        if let Some((input, suggestion)) = self.checks.suggestion.take()
            && let Some(source) = &mut self.source
            && source.media.path == input
        {
            source.set_output(&suggestion);
            changed = true;
        }
        changed
    }

    /// Keeps the size estimate in step with the settings: a change the measurement can't
    /// derive sends it back to waiting, and once the settings settle (and nothing blocks
    /// it) the sample encodes start. True when the estimate changed.
    fn step_estimate(&mut self, now: f64, tx: &mut Tx) -> bool {
        let before = self.estimate.clone();
        let current = self.build_request();
        if let Some(measured) = self.estimate.request()
            && current
                .as_ref()
                .is_none_or(|current| size_derivation(measured, current) == SizeDerivation::Invalid)
        {
            self.estimate = Estimate::Due(now + Estimate::SETTLE_SECS);
        }
        match (&self.estimate, current) {
            (Estimate::Due(_), None) => self.estimate = Estimate::Idle,
            (Estimate::Due(due), Some(request)) if *due <= now => {
                let blocked = self.running_job().is_some()
                    || request.output_duration_secs() < MIN_RANGE_SECS
                    || self.batch_blocker().is_some();
                // Stays due while blocked, and goes as soon as the block clears.
                if !blocked {
                    self.estimate_id += 1;
                    let id = self.estimate_id;
                    self.coordinator.send(Command::EstimateSize {
                        id,
                        request: request.clone(),
                    });
                    self.estimate = Estimate::Sampling {
                        id,
                        request: Box::new(request),
                        fraction: 0.0,
                    };
                }
            }
            (Estimate::Due(due), Some(_)) => tx.wake_at(*due),
            _ => {}
        }
        self.estimate != before
    }

    /// Applies everything the coordinator has sent. True when anything arrived.
    fn drain_events(&mut self, tx: &mut Tx) -> bool {
        let mut changed = false;
        // Bounded, so a flood of progress events can't hold up a frame.
        for _ in 0..256 {
            let Some(event) = self.coordinator.try_recv() else {
                break;
            };
            changed = true;
            self.apply_event(event, tx);
        }
        changed
    }

    fn apply_event(&mut self, event: Event, tx: &mut Tx) {
        match event {
            Event::Backend(name) => self.backend = name,
            Event::ProbeStarted => {
                self.probe = Probe::Running;
                self.estimate = Estimate::Idle;
            }
            Event::ProbeFinished(Ok(media)) => {
                self.probe = Probe::Idle;
                self.estimate = Estimate::Due(tx.clock() + Estimate::SETTLE_SECS);
                self.settings.crop = CropMargins::ZERO;
                self.crop_detection = CropDetection::Idle;
                self.step_preview(preview::Event::Reset, tx);
                let source = Source::new(media);
                self.request_suggestion(&source.media.path, None);
                self.source = Some(source);
                self.seek(0.0, false, tx);
                tx.instant();
            }
            Event::ProbeFinished(Err(error)) => self.probe = Probe::Failed(error),
            Event::PreviewStarted { .. } => {}
            Event::PreviewFinished { id, result, .. } => {
                let attempt = Attempt(u32::try_from(id).unwrap_or(u32::MAX));
                self.step_preview(preview::Event::Finished { attempt, result }, tx);
            }
            Event::CropDetected(result) => {
                self.crop_detection = CropDetection::Idle;
                match result {
                    Ok(crop) if crop.is_zero() => self.tell(Tone::News, "No black bars found", tx),
                    Ok(crop) => {
                        self.settings.crop = crop;
                        self.tell(
                            Tone::News,
                            format!(
                                "Cropped black bars: {} top, {} bottom, {} left, {} right",
                                crop.top, crop.bottom, crop.left, crop.right
                            ),
                            tx,
                        );
                    }
                    Err(error) => {
                        self.tell(
                            Tone::Problem,
                            format!("Could not detect black bars: {error}"),
                            tx,
                        );
                    }
                }
            }
            Event::Capabilities(Ok(capabilities)) => self.encoders = Encoders::Ready(capabilities),
            Event::Capabilities(Err(error)) => self.encoders = Encoders::Failed(error),
            Event::ToolsMissing { program } => {
                self.encoders = Encoders::Missing {
                    program,
                    checking: false,
                };
            }
            Event::SizeEstimateProgress { id, fraction } => {
                if let Estimate::Sampling {
                    id: active,
                    fraction: shown,
                    ..
                } = &mut self.estimate
                    && *active == id
                {
                    *shown = fraction;
                }
            }
            Event::SizeEstimateFinished { id, result } => {
                if let Estimate::Sampling {
                    id: active,
                    request,
                    ..
                } = &self.estimate
                    && *active == id
                {
                    let request = request.clone();
                    self.estimate = match result {
                        Ok(measurement) => Estimate::Measured {
                            request,
                            measurement,
                        },
                        Err(message) => Estimate::Failed { request, message },
                    };
                }
            }
            Event::BatchProgress { current, total } => {
                self.tell(Tone::News, format!("Reading {current} of {total}…"), tx);
            }
            Event::BatchFinished { added, failed } => {
                let files = plural(added, "file");
                if failed == 0 {
                    self.tell(Tone::News, format!("Queued {added} {files}"), tx);
                } else {
                    self.tell(
                        Tone::Problem,
                        format!("Queued {added} {files}; {failed} could not be read"),
                        tx,
                    );
                }
            }
            Event::Notice(message) => self.tell(Tone::Problem, message, tx),
            Event::Snapshot(snapshot) => self.merge_snapshot(snapshot, tx),
        }
    }

    fn merge_snapshot(&mut self, snapshot: Vec<JobSnapshot>, tx: &mut Tx) {
        // Progress events contain only the active job; full coordinator snapshots replace the list.
        if let [update] = snapshot.as_slice()
            && update.state == JobState::Running
            && let Some(job) = self.jobs.iter_mut().find(|job| job.id == update.id)
        {
            *job = update.clone();
            return;
        }
        let finished = snapshot.iter().find(|job| {
            job.state == JobState::Complete
                && self
                    .jobs
                    .iter()
                    .any(|old| old.id == job.id && old.state == JobState::Running)
        });
        if let Some(job) = finished {
            let name = file_name(&job.request.output);
            self.tell(Tone::News, format!("Finished {name}"), tx);
        }
        self.jobs = snapshot;
        // A finished encode may have just created the file the output field names.
        if let Some(source) = &self.source {
            let path = source.output_path();
            self.checks.output.request(path, |path| {
                let exists = path.exists();
                (path, exists)
            });
        }
        // The question "stop the encode and quit?" no longer applies once it has stopped.
        if matches!(self.modal, Modal::Quit) && self.running_job().is_none() {
            self.modal = Modal::None;
        }
    }
}

/// The coordinator's notify: wake the window once its waker is known.
pub fn notifier(slot: Arc<std::sync::OnceLock<Waker>>) -> impl Fn() + Send + 'static {
    move || {
        if let Some(waker) = slot.get() {
            waker();
        }
    }
}
