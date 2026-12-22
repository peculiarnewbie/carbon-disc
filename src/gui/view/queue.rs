//! The sidebar: where the open video is saved and the buttons that encode it, then the queue
//! (what is encoding, what waits, and what finished).

use rune::{El, ScrollSpec, Tx, col, el, row, text};
use rune_kit::{
    Button, ButtonVariant, IconButton, IconButtonVariant, Kit, Progress, Spinner, TextInput,
};

use super::{error, heading, hint, label, muted, panel, spacer};
use crate::{
    EncodeRange, SizeDerivation,
    gui::{
        format::{bytes, eta, file_name, settings_summary, timecode},
        state::{App, Estimate},
    },
    queue::{Command, JobSnapshot, JobState},
};

/// "Save as", the size estimate and the encode buttons, above the queue.
fn save_bar(s: &App, k: &Kit) -> El {
    let mut bar = col().key("save-bar").gap(8.0);
    if let Some(source) = &s.source {
        let folder = source.output_folder.display().to_string();
        bar = bar
            .child(
                row()
                    .gap(8.0)
                    .center_y()
                    .child(heading(k, "Save as", 14.0))
                    .child(spacer())
                    .child(estimate(s, k)),
            )
            .children((!folder.is_empty()).then(|| hint(k, folder.clone()).truncate().help(folder)))
            .child(
                row()
                    .gap(8.0)
                    .center_y()
                    .child(
                        TextInput::new(&source.output)
                            .label("Output file name")
                            .placeholder("File name")
                            .width(None)
                            .on_edit(|s: &mut App| {
                                &mut s
                                    .source
                                    .as_mut()
                                    .expect("the output field shows a source")
                                    .output
                            })
                            .build(k)
                            .key("output")
                            .grow(1.0)
                            .min_w(0.0),
                    )
                    .child(Button::new("Browse…").on_press(App::browse_output).build(k)),
            );
    }
    let blocker = s.queue_blocker();
    let start_hint = if s.jobs.iter().any(|job| job.state == JobState::Queued) {
        "Add this video to the queue and start encoding (queued jobs run first)"
    } else {
        "Encode this video now"
    };
    let taken = s
        .source
        .as_ref()
        .is_some_and(|source| source.output_taken());
    bar.child(
        row()
            .key("save-actions")
            .gap(8.0)
            .center_y()
            .child(spacer())
            .child(
                Button::new("Add to queue")
                    .disabled(blocker.is_some())
                    .help(
                        blocker.unwrap_or("Queue this video with these settings and keep editing"),
                    )
                    .on_press(|s: &mut App, tx: &mut Tx| s.add_current(false, tx))
                    .build(k)
                    .key("add-to-queue"),
            )
            .child(
                Button::new("▶  Start encode")
                    .variant(ButtonVariant::Submit)
                    .disabled(blocker.is_some())
                    .help(blocker.unwrap_or(start_hint))
                    .on_press(|s: &mut App, tx: &mut Tx| s.add_current(true, tx))
                    .build(k)
                    .key("start-encode"),
            ),
    )
    // Below the buttons: it comes from a background check, and must not move them mid-click.
    .children(taken.then(|| {
        hint(
            k,
            "A file with this name already exists. You'll be asked before it is replaced.",
        )
    }))
}

/// The projected output size, as sure as the measurement behind it allows.
fn estimate(s: &App, k: &Kit) -> El {
    let pending = || muted(k, "Estimated size…").font(k.ty.small);
    let chip = match &s.estimate {
        Estimate::Sampling { fraction, .. } => row()
            .gap(6.0)
            .center_y()
            .child(Spinner::new().build(k))
            .child(muted(k, format!("Sampling… {:.0}%", fraction * 100.0)).font(k.ty.small)),
        Estimate::Measured { measurement, .. } => {
            match s
                .build_request()
                .and_then(|request| s.estimate.bytes_for(&request))
            {
                Some((total, SizeDerivation::Same)) => label(k, format!("Estimated size ≈ {}", bytes(total)))
                    .help("Measured with short sample encodes at these settings; the real size still varies with the content."),
                Some((total, _)) => label(k, format!("Estimated size ≈ {}*", bytes(total))).help(format!(
                    "Derived from the sample encodes at Q{}, without encoding again.",
                    measurement.quality
                )),
                None => pending(),
            }
        }
        Estimate::Failed { message, .. } => text("Estimate unavailable")
            .font(k.ty.small)
            .color(k.c.danger.icon)
            .help(message.clone()),
        Estimate::Idle | Estimate::Due(_) => pending(),
    };
    el().key("estimate")
        .role("status")
        .label("Estimated size")
        .child(chip)
}

pub fn queue(s: &App, k: &Kit) -> El {
    let running = s.running_job().is_some();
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
        col()
            .gap(6.0)
            .pt(30.0)
            .items_center()
            .child(muted(k, "Nothing queued"))
            .child(
                hint(
                    k,
                    "Use “Add to queue” to line up several encodes, or drop multiple files onto the window.",
                ),
            )
    } else {
        col()
            .key("jobs")
            .role("list")
            .label("Queued jobs")
            .gap(6.0)
            .children(s.jobs.iter().map(|job| job_card(k, job)))
    };
    panel(k)
        .key("queue")
        .role("complementary")
        .label("Queue")
        .w(340.0)
        .padding(14.0)
        .gap(10.0)
        .child(save_bar(s, k))
        .child(el().h(1.0).w_full().fill(k.c.border_base).a11y_hidden())
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(heading(k, "Queue", 16.0))
                .child(muted(k, summary.join(" · ")).key("queue-summary")),
        )
        .child(
            row()
                .gap(8.0)
                .child(control.build(k).key("queue-control"))
                .child(spacer())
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
            .map_or_else(|| "end".into(), |end| timecode(end, false));
        details = format!(
            "Clip {}–{end}  ·  {details}",
            timecode(request.range.start_secs, false)
        );
    }
    // The estimate leads, so a long summary can't truncate it away.
    if let Some(size) = job.estimated_size {
        details = format!("≈ {}  ·  {details}", bytes(size));
    }
    let running = job.state == JobState::Running;
    let status = match job.state {
        JobState::Running => {
            let mut detail = Vec::new();
            if let Some(speed) = job.speed.filter(|speed| *speed > 0.0) {
                let remaining = f64::from(1.0 - job.progress) * request.output_duration_secs()
                    / f64::from(speed);
                detail.push(format!("{speed:.2}× realtime"));
                detail.push(format!("{} left", eta(remaining)));
            }
            col()
                .gap(4.0)
                .child(
                    Progress::new(Some(job.progress))
                        .show_value()
                        .label("Encoding")
                        .build(k),
                )
                .children((!detail.is_empty()).then(|| {
                    text(detail.join(" · "))
                        .font(k.ty.small)
                        .color(k.c.text_accent)
                }))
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
                        .on_press(move |s: &mut App, tx: &mut rune::Tx| s.reveal(&output, tx))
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
                            .on_press(move |s: &mut App, tx: &mut rune::Tx| s.retry(id, tx))
                            .build(k)
                            .key(format!("job-{id}-retry")),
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
        .role("listitem")
        .label(file_name(&request.input))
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
