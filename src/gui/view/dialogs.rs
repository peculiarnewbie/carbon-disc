//! The modal dialogs: replace an existing file, save a preset, and quit during an encode.

use rune::{El, Tx, col, row};
use rune_kit::{Button, ButtonVariant, Dialog, Field, Kit, TextInput};
use std::path::Path;

use crate::gui::{
    format::file_name,
    state::{App, Modal, PendingAdd},
};

pub fn dialogs(s: &App, k: &Kit, layer: &mut Vec<El>) {
    match &s.modal {
        Modal::None => {}
        Modal::Replace(PendingAdd { request, .. }) => {
            let folder = request
                .output
                .parent()
                .unwrap_or(Path::new(""))
                .display()
                .to_string();
            Dialog::new("replace", "Replace existing file?")
                .open(true)
                .fit()
                .width(420.0)
                .description(format!(
                    "{} already exists in {folder}. The existing file is kept until the new encode finishes successfully.",
                    file_name(&request.output)
                ))
                .on_close(|s: &mut App| s.modal = Modal::None)
                .child(buttons([
                    Button::new("Cancel")
                        .on_press(|s: &mut App| s.modal = Modal::None)
                        .build(k),
                    Button::new("Replace")
                        .variant(ButtonVariant::Danger)
                        .on_press(|s: &mut App, tx: &mut Tx| {
                            if let Modal::Replace(mut pending) =
                                std::mem::replace(&mut s.modal, Modal::None)
                            {
                                pending.request.overwrite = true;
                                s.enqueue(pending, tx);
                            }
                        })
                        .build(k)
                        .key("replace-confirm"),
                ]))
                .build(k, layer);
        }
        Modal::SavePreset { name, description } => {
            let trimmed = name.text.trim();
            let exists = s.presets.saved.iter().any(|preset| preset.name == trimmed);
            let mut name_field = Field::new().label("Name").control(
                TextInput::new(name)
                    .label("Name")
                    .placeholder("Required")
                    .width(None)
                    .on_edit(preset_name)
                    .on_submit(|s: &mut App, tx: &mut Tx| s.save_preset(tx))
                    .build(k)
                    .key("preset-name"),
            );
            if exists {
                name_field = name_field.suffix("A preset with this name will be updated.");
            }
            Dialog::new("save-preset", "Save preset")
                .open(true)
                .fit()
                .width(360.0)
                .on_close(|s: &mut App| s.modal = Modal::None)
                .child(
                    col()
                        .gap(8.0)
                        .px(16.0)
                        .pb(16.0)
                        .child(name_field.build(k))
                        .child(
                            Field::new()
                                .label("Description")
                                .control(
                                    TextInput::new(description)
                                        .label("Description")
                                        .placeholder("Optional")
                                        .width(None)
                                        .on_edit(preset_description)
                                        .on_submit(|s: &mut App, tx: &mut Tx| s.save_preset(tx))
                                        .build(k),
                                )
                                .build(k),
                        )
                        .child(
                            buttons([
                                Button::new("Cancel")
                                    .on_press(|s: &mut App| s.modal = Modal::None)
                                    .build(k),
                                Button::new("Save")
                                    .variant(ButtonVariant::Submit)
                                    .disabled(trimmed.is_empty())
                                    .on_press(|s: &mut App, tx: &mut Tx| s.save_preset(tx))
                                    .build(k)
                                    .key("preset-save"),
                            ])
                            .padding(0.0)
                            .mt(8.0),
                        ),
                )
                .build(k, layer);
        }
        Modal::Quit => {
            Dialog::new("quit", "An encode is still running")
                .open(true)
                .fit()
                .width(400.0)
                .description("Quitting stops it. Unfinished jobs stay in the queue for next time.")
                .on_close(|s: &mut App| s.modal = Modal::None)
                .child(buttons([
                    Button::new("Keep encoding")
                        .on_press(|s: &mut App| s.modal = Modal::None)
                        .build(k)
                        .key("keep-encoding"),
                    Button::new("Stop and quit")
                        .variant(ButtonVariant::Danger)
                        .on_press(|s: &mut App, tx: &mut Tx| {
                            s.modal = Modal::None;
                            // Closing from here skips `on_close_request`, so this doesn't ask again.
                            tx.close_window();
                        })
                        .build(k)
                        .key("stop-and-quit"),
                ]))
                .build(k, layer);
        }
    }
}

fn buttons<const N: usize>(buttons: [El; N]) -> El {
    row().gap(8.0).padding(16.0).justify_end().children(buttons)
}

fn preset_name(s: &mut App) -> &mut rune::TextEdit {
    match &mut s.modal {
        Modal::SavePreset { name, .. } => name,
        _ => &mut s.controls.discard,
    }
}

fn preset_description(s: &mut App) -> &mut rune::TextEdit {
    match &mut s.modal {
        Modal::SavePreset { description, .. } => description,
        _ => &mut s.controls.discard,
    }
}
