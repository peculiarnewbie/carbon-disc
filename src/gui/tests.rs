//! Headless tests of the window, on a fake engine: they click keyed controls, press keys and
//! ask to close, the way a person would, and check the state that results.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use rune::{CloseResponse, Env, Key, KeyEvent, Mods, Runtime, Shell};

use super::{
    App, app, handbrake, scenes,
    state::{Encoders, Estimate, Modal, Tab},
};
use crate::{
    CropMargins, EncodeRequest, Error, MediaInfo, PreviewFrame, Result, SizeDerivation,
    SizeMeasurement, SubtitleSelection, SubtitleTrackSettings,
    engine::{EngineEvent, MediaEngine},
    model::EngineCapabilities,
    persistence::Store,
    queue::JobState,
};

/// Probes any path as the scenes' three-minute 1920×800 source, draws a small grey frame,
/// and encodes until told to finish (or cancelled), writing a stub output file.
#[derive(Default)]
struct FakeEngine {
    finish: AtomicBool,
    encodes: AtomicUsize,
    /// Answer as if FFmpeg weren't installed.
    missing: AtomicBool,
}

impl MediaEngine for FakeEngine {
    fn name(&self) -> &'static str {
        "Fake"
    }

    fn capabilities(&self) -> Result<EngineCapabilities> {
        if self.missing.load(Ordering::SeqCst) {
            return Err(Error::ToolsMissing("/usr/bin/ffmpeg".into()));
        }
        Ok(scenes::capabilities())
    }

    fn probe(&self, path: &Path) -> Result<MediaInfo> {
        Ok(scenes::media_at(path.to_owned()))
    }

    fn preview(
        &self,
        _: &Path,
        _: f64,
        _: u32,
        _: f64,
        _: bool,
        _: Arc<AtomicBool>,
    ) -> Result<PreviewFrame> {
        Ok(PreviewFrame {
            width: 4,
            height: 2,
            rgba: vec![128; 4 * 2 * 4],
        })
    }

    fn detect_crop(&self, _: &Path, _: f64, _: u32, _: u32) -> Result<CropMargins> {
        Ok(CropMargins {
            top: 140,
            bottom: 140,
            left: 0,
            right: 0,
        })
    }

    /// A megabyte a second at whatever quality was asked, after one progress report.
    fn estimate_size(
        &self,
        request: &EncodeRequest,
        _: Arc<AtomicBool>,
        emit: &mut dyn FnMut(EngineEvent),
    ) -> Result<SizeMeasurement> {
        emit(EngineEvent::Progress {
            fraction: 0.5,
            frame: None,
            speed: None,
        });
        Ok(SizeMeasurement {
            video_bytes_per_second: 1_000_000.0,
            copy_audio_bytes_per_second: 0.0,
            quality: request.settings.quality,
            quality_halving_steps: 6.0,
        })
    }

    fn encode(
        &self,
        request: &EncodeRequest,
        cancelled: Arc<AtomicBool>,
        emit: &mut dyn FnMut(EngineEvent),
    ) -> Result<()> {
        self.encodes.fetch_add(1, Ordering::SeqCst);
        emit(EngineEvent::Progress {
            fraction: 0.25,
            frame: None,
            speed: Some(2.0),
        });
        while !self.finish.load(Ordering::SeqCst) {
            if cancelled.load(Ordering::SeqCst) {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        std::fs::write(&request.output, b"encoded").expect("the test folder is writable");
        Ok(())
    }
}

/// A scratch folder, removed when the test ends.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("carbon-disc-gui-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("the temp dir is writable");
        Folder(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Harness {
    rt: Runtime<App>,
    engine: Arc<FakeEngine>,
    folder: Folder,
}

impl Harness {
    /// The window with `clip.mkv` from a fresh scratch folder open and probed.
    fn opened(name: &str) -> Self {
        let folder = Folder::new(name);
        let engine = Arc::new(FakeEngine::default());
        let input = folder.0.join("clip.mkv");
        let rt = app(engine.clone(), Store::ephemeral(), Some(input))
            .headless_runtime((1360.0, 900.0), Env::new(true, 1.0));
        let mut harness = Harness { rt, engine, folder };
        // Encoders are found on their own thread; until then the queue buttons are disabled.
        harness.wait_for("the probe, the encoders and the output suggestion", |s| {
            matches!(s.encoders, Encoders::Ready(_))
                && s.source.as_ref().is_some_and(|source| {
                    !source.output.text.is_empty()
                        && s.preview.picture == super::preview::Picture::Frame
                })
        });
        harness
    }

    /// Steps frames (letting the coordinator's threads answer) until `done` holds.
    #[track_caller]
    fn wait_for(&mut self, what: &str, done: impl Fn(&App) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            self.rt.frame(1.0 / 60.0);
            if done(&self.rt.state) {
                return;
            }
            if Instant::now() >= deadline {
                let s = &self.rt.state;
                panic!(
                    "timed out waiting for {what}: output status {:?}, jobs {:?}, modal is none: {}",
                    s.source
                        .as_ref()
                        .map(|source| (&source.output_status, source.output_path())),
                    s.jobs
                        .iter()
                        .map(|job| (job.id, job.state))
                        .collect::<Vec<_>>(),
                    matches!(s.modal, Modal::None),
                );
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn press(&mut self, key: Key, mods: Mods) {
        self.rt.key(KeyEvent { key, mods });
        self.rt.frame(1.0 / 60.0);
    }

    fn type_text(&mut self, text: &str) {
        self.press(Key::Text(text.into()), Mods::default());
    }

    fn click(&mut self, key: &str) {
        self.rt.click(key);
        self.rt.frame(1.0 / 60.0);
    }

    fn source(&self) -> &super::state::Source {
        self.rt.state.source.as_ref().expect("a source is open")
    }

    fn output(&self) -> PathBuf {
        self.source().output_path()
    }
}

#[test]
fn opening_a_file_shows_it_with_a_free_output_name() {
    let h = Harness::opened("open");
    let source = h.source();
    assert_eq!(source.media.path, h.folder.0.join("clip.mkv"));
    assert_eq!((source.trim.start, source.trim.end), (0.0, 184.6));
    assert_eq!(h.output(), h.folder.0.join("clip-encoded.mp4"));
    assert_eq!(h.rt.state.window_title, "clip.mkv — Carbon Disc");
}

#[test]
fn arrows_move_the_playhead_and_i_and_o_mark_the_clip() {
    let mut h = Harness::opened("keys");
    h.press(Key::Right, Mods::default());
    h.press(
        Key::Right,
        Mods {
            shift: true,
            ..Mods::default()
        },
    );
    assert_eq!(h.source().playhead, 11.0);
    h.type_text("i");
    h.press(
        Key::Right,
        Mods {
            shift: true,
            ..Mods::default()
        },
    );
    h.type_text("o");
    let trim = h.source().trim;
    assert_eq!((trim.start, trim.end), (11.0, 21.0));
    // Marking an out point before the in point starts the clip from the beginning.
    h.press(Key::Left, Mods::default());
    h.press(Key::Left, Mods::default());
    h.type_text("I");
    let trim = h.source().trim;
    assert_eq!((trim.start, trim.end), (19.0, 21.0));
}

#[test]
fn typing_in_a_field_does_not_mark_the_clip() {
    let mut h = Harness::opened("typing");
    h.click("save-preset");
    assert!(matches!(h.rt.state.modal, Modal::SavePreset { .. }));
    h.type_text("o");
    assert_eq!(h.source().trim.end, 184.6, "the o went into the name field");
    let Modal::SavePreset { name, .. } = &h.rt.state.modal else {
        panic!("the dialog closed");
    };
    assert!(name.text.ends_with('o'));
}

#[test]
fn start_encode_queues_and_runs_the_clip_then_reports_it_done() {
    let mut h = Harness::opened("encode");
    h.press(
        Key::Right,
        Mods {
            shift: true,
            ..Mods::default()
        },
    );
    h.type_text("i");
    h.click("start-encode");
    h.wait_for("the encode to start", |s| {
        s.jobs.iter().any(|job| job.state == JobState::Running)
    });
    let job = &h.rt.state.jobs[0];
    assert_eq!(job.request.range.start_secs, 10.0);
    assert_eq!(job.request.output, h.folder.0.join("clip-encoded.mp4"));

    h.engine.finish.store(true, Ordering::SeqCst);
    h.wait_for("the encode to finish", |s| {
        s.jobs.iter().all(|job| job.state == JobState::Complete)
    });
    assert!(h.folder.0.join("clip-encoded.mp4").exists());
    // Queueing moved the field on to the next free name, so another add can't collide.
    assert_eq!(h.output(), h.folder.0.join("clip-encoded-2.mp4"));
}

#[test]
fn closing_during_an_encode_asks_first() {
    let mut h = Harness::opened("quit");
    h.click("start-encode");
    h.wait_for("the encode to start", |s| s.running_job().is_some());

    assert_eq!(h.rt.request_close(), CloseResponse::Defer);
    h.rt.frame(1.0 / 60.0);
    assert!(matches!(h.rt.state.modal, Modal::Quit));
    h.click("keep-encoding");
    assert!(matches!(h.rt.state.modal, Modal::None));
    assert!(!h.rt.window_closed());

    assert_eq!(h.rt.request_close(), CloseResponse::Defer);
    h.rt.frame(1.0 / 60.0);
    h.click("stop-and-quit");
    assert_eq!(h.rt.take_shell_request(), Some(Shell::Close));
}

#[test]
fn closing_while_idle_closes_at_once() {
    let mut h = Harness::opened("idle-quit");
    assert_eq!(h.rt.request_close(), CloseResponse::Close);
    assert!(h.rt.window_closed());
}

#[test]
fn an_existing_output_needs_confirmation() {
    let mut h = Harness::opened("replace");
    let output = h.output();
    std::fs::write(&output, b"keep me").expect("the test folder is writable");
    h.click("add-to-queue");
    assert!(matches!(h.rt.state.modal, Modal::Replace(_)));
    assert!(h.rt.state.jobs.is_empty());

    h.click("replace-confirm");
    h.wait_for("the job to be queued", |s| !s.jobs.is_empty());
    let job = &h.rt.state.jobs[0];
    assert!(job.request.overwrite);
    assert_eq!(job.state, JobState::Queued);
    assert_eq!(
        h.engine.encodes.load(Ordering::SeqCst),
        0,
        "add doesn't start"
    );
}

#[test]
fn the_existing_file_hint_does_not_move_the_buttons() {
    let mut h = Harness::opened("steady");
    let before = h.rt.find("start-encode");
    let output = h.output();
    h.wait_for("the first look for an existing file", |s| {
        s.source
            .as_ref()
            .is_some_and(|source| source.output_status.is_some())
    });
    h.rt.update(|s, _| {
        s.source.as_mut().expect("a source is open").output_status = Some((output, true));
    });
    h.rt.frame(1.0 / 60.0);
    assert!(h.source().output_taken());
    assert_eq!(h.rt.find("start-encode"), before);
}

#[test]
fn saving_a_preset_keeps_it_selected() {
    let mut h = Harness::opened("preset");
    h.rt.state.settings.quality = 30;
    h.click("save-preset");
    for letter in ["T", "i", "n", "y"] {
        h.type_text(letter);
    }
    h.press(Key::Enter, Mods::default());
    assert!(matches!(h.rt.state.modal, Modal::None));
    let saved = &h.rt.state.presets.saved;
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].name, "Tiny");
    assert_eq!(saved[0].settings.quality, 30);
    assert_eq!(h.rt.state.presets.custom.as_deref(), Some("Tiny"));
    assert!(!h.rt.state.preset_modified());
}

#[test]
fn an_empty_preset_name_keeps_the_dialog_open() {
    let mut h = Harness::opened("empty-preset");
    h.click("save-preset");
    h.press(Key::Enter, Mods::default());
    assert!(matches!(h.rt.state.modal, Modal::SavePreset { .. }));
    assert!(h.rt.state.presets.saved.is_empty());
}

#[test]
fn every_scene_builds_without_panicking() {
    // One runtime for all of them: each costs most of a second to start.
    let mut rt = app(Arc::new(FakeEngine::default()), Store::ephemeral(), None)
        .headless_runtime((1360.0, 900.0), Env::new(true, 1.0));
    for (name, scene) in scenes::SCENES {
        rt.update(|s, _| scene(s));
        rt.frame(1.0 / 60.0);
        if *name == "crop" {
            assert_eq!(rt.state.tab, Tab::Picture);
        }
    }
}

#[test]
fn the_size_estimate_measures_once_and_travels_with_the_job() {
    let mut h = Harness::opened("estimate");
    h.rt.frame(Estimate::SETTLE_SECS);
    h.wait_for("the sample encodes", |s| {
        matches!(s.estimate, Estimate::Measured { .. })
    });
    let state = &h.rt.state;
    let request = state.build_request().expect("a source is open");
    let (measured, derivation) = state.estimate.bytes_for(&request).expect("it applies");
    assert_eq!(derivation, SizeDerivation::Same);

    // Six quality steps halve the video: derived from the same samples, not measured again.
    h.rt.update(|s, _| s.settings.quality += 6);
    h.rt.frame(Estimate::SETTLE_SECS * 2.0);
    let state = &h.rt.state;
    assert!(matches!(state.estimate, Estimate::Measured { .. }));
    let request = state.build_request().expect("a source is open");
    let (derived, derivation) = state.estimate.bytes_for(&request).expect("it applies");
    assert_eq!(derivation, SizeDerivation::Derived);
    assert!(derived < measured);

    h.click("add-to-queue");
    h.wait_for("the job to be queued", |s| !s.jobs.is_empty());
    assert_eq!(h.rt.state.jobs[0].estimated_size, Some(derived));

    // Another encoder is a different encode: the estimate waits for the settings to settle.
    h.rt.update(|s, _| {
        s.settings.video_encoder = crate::model::VideoEncoder::H265;
        s.reconcile_formats();
    });
    h.rt.frame(1.0 / 60.0);
    assert!(matches!(h.rt.state.estimate, Estimate::Due(_)));
}

#[test]
fn picked_subtitle_tracks_go_into_the_encode() {
    let mut h = Harness::opened("subtitles");
    h.rt.update(|s, _| {
        s.tab = Tab::Subtitles;
        s.settings.subtitle_selection = SubtitleSelection::Manual;
    });
    h.rt.frame(1.0 / 60.0);
    h.click("subtitle-track-5");
    let request = h.rt.state.build_request().expect("a source is open");
    assert_eq!(
        request.subtitle_tracks,
        vec![SubtitleTrackSettings {
            source_index: 5,
            codec: "hdmv_pgs_subtitle".into(),
        }]
    );

    // Languages match their B and T codes alike: "fra" finds the "fre" track.
    h.rt.update(|s, _| {
        s.settings.subtitle_selection = SubtitleSelection::AllMatching;
        s.settings.subtitle_languages = vec!["fra".into()];
    });
    let request = h.rt.state.build_request().expect("a source is open");
    let picked: Vec<_> = request
        .subtitle_tracks
        .iter()
        .map(|track| track.source_index)
        .collect();
    assert_eq!(picked, vec![5]);
}

#[test]
fn a_handbrake_preset_replaces_the_settings_and_is_remembered() {
    let mut h = Harness::opened("handbrake");
    h.rt.update(|s, _| s.choose_preset("more:Fast 1080p30"));
    let state = &h.rt.state;
    let preset = handbrake::find("Fast 1080p30").expect("HandBrake ships it");
    assert_eq!(state.presets.more.as_deref(), Some("Fast 1080p30"));
    assert_eq!(state.preset_name(), "Fast 1080p30");
    assert_eq!(state.settings.quality, preset.settings.quality);
    assert!(!state.preset_modified());

    h.rt.update(|s, _| s.choose_preset("builtin:Balanced"));
    assert_eq!(h.rt.state.presets.more, None);
}

#[test]
fn without_ffmpeg_the_setup_screen_offers_to_check_again() {
    let engine = Arc::new(FakeEngine {
        missing: AtomicBool::new(true),
        ..FakeEngine::default()
    });
    let mut rt = app(engine.clone(), Store::ephemeral(), None)
        .headless_runtime((1360.0, 900.0), Env::new(true, 1.0));
    let deadline = Instant::now() + Duration::from_secs(5);
    while !matches!(rt.state.encoders, Encoders::Missing { .. }) {
        assert!(
            Instant::now() < deadline,
            "the missing FFmpeg was never reported"
        );
        rt.frame(1.0 / 60.0);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(rt.find("check-again").is_some());
    assert!(rt.state.batch_blocker().is_some());

    engine.missing.store(false, Ordering::SeqCst);
    rt.click("check-again");
    rt.frame(1.0 / 60.0);
    while !matches!(rt.state.encoders, Encoders::Ready(_)) {
        assert!(Instant::now() < deadline, "the check never came back");
        rt.frame(1.0 / 60.0);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(rt.find("check-again").is_none());
}
