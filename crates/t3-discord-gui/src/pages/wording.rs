//! Wording: the lines of text on the card.

use egui::Ui;
use t3_config::{FrameWhen, IdleBehavior, RotationFrame, ThreadSelection};

use crate::{
    app::{App, Preview},
    widgets::{field, muted, quiet_button, section, text_field, token},
};

impl App {
    pub(crate) fn wording(&mut self, ui: &mut Ui) {
        ui.add_space(24.0);
        ui.horizontal(|ui| {
            ui.label("Show the card above as");
            for (preview, label) in [
                (Preview::Live, "It is now"),
                (Preview::Working, "Working"),
                (Preview::Waiting, "Waiting"),
                (Preview::Idle, "Idle"),
            ] {
                ui.selectable_value(&mut self.preview, preview, label);
            }
        });

        let p = &mut self.draft.presence;

        section(ui, "While an agent is working", "");
        field(ui, "First line", "", |ui| {
            text_field(ui, &mut p.details_template, "{status} in {project}");
        });
        field(ui, "Second line", "", |ui| {
            text_field(ui, &mut p.state_template, "{thread}");
        });

        section(ui, "While an agent waits for you", "It needs an approval or an answer before it can go on.");
        field(ui, "First line", "", |ui| {
            text_field(ui, &mut p.waiting_details_template, "Waiting on you in {project}");
        });
        field(ui, "Second line", "", |ui| {
            text_field(ui, &mut p.waiting_state_template, "{thread}");
        });

        section(ui, "When nothing is running", "");
        field(ui, "After the last run", "", |ui| {
            ui.radio_value(&mut p.idle_behavior, IdleBehavior::ShowIdle, "Stay up as idle");
            ui.radio_value(&mut p.idle_behavior, IdleBehavior::Clear, "Take the card down");
        });
        field(ui, "Idle after", "How long after the last activity the card turns idle or comes down.", |ui| {
            ui.add(egui::DragValue::new(&mut p.idle_timeout_secs).range(10..=86_400).suffix(" s"));
        });
        field(ui, "First line", "", |ui| {
            text_field(ui, &mut p.idle_details_template, "Idle in {project}");
        });
        field(ui, "Second line", "", |ui| {
            text_field(ui, &mut p.idle_state_template, "{thread}");
        });

        section(ui, "Placeholders", "Each is replaced with live information. Click one to copy it.");
        let mut copied = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
            for (name, meaning) in t3_core::PLACEHOLDERS {
                if token(ui, name, meaning).clicked() {
                    ui.ctx().copy_text((*name).to_owned());
                    copied = Some(*name);
                }
            }
        });

        section(
            ui,
            "Rotating lines",
            "Extra lines shown in turn after the ones above. A line is skipped while a placeholder in it is empty.",
        );
        field(ui, "Change every", "Set to 0 to show only the main lines.", |ui| {
            ui.add(egui::DragValue::new(&mut p.rotation_interval_secs).range(0..=600).suffix(" s"));
        });
        ui.add_space(4.0);
        let mut remove = None;
        for (i, frame) in p.rotation.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt(("frame_when", i))
                    .width(118.0)
                    .selected_text(when_label(frame.when))
                    .show_ui(ui, |ui| {
                        for when in [FrameWhen::Working, FrameWhen::Waiting, FrameWhen::Idle, FrameWhen::Always] {
                            ui.selectable_value(&mut frame.when, when, when_label(when));
                        }
                    });
                let line = |value, hint, width| {
                    egui::TextEdit::singleline(value)
                        .hint_text(hint)
                        .margin(egui::Margin::symmetric(8, 6))
                        .desired_width(width)
                };
                ui.add(line(&mut frame.details, "First line", 222.0));
                ui.add(line(&mut frame.state, "Second line", 236.0));
                if quiet_button(ui, "Remove").clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            p.rotation.remove(i);
        }
        ui.horizontal(|ui| {
            if ui.button("Add a line").clicked() {
                p.rotation.push(RotationFrame::default());
            }
            if p.rotation != RotationFrame::defaults() && ui.button("Restore the default lines").clicked() {
                p.rotation = RotationFrame::defaults();
            }
        });
        if p.rotation.is_empty() {
            muted(ui, "No extra lines. The card shows only the main lines.");
        }

        section(ui, "Timer and updates", "");
        field(ui, "Elapsed timer", "", |ui| {
            ui.checkbox(&mut p.show_elapsed, "Show how long the agent has been running");
        });
        if p.show_elapsed {
            field(ui, "Timer counts", "", |ui| {
                ui.radio_value(&mut p.elapsed_whole_session, false, "The current turn");
                ui.radio_value(&mut p.elapsed_whole_session, true, "The whole session");
            });
        }
        field(ui, "With several threads", "Which thread the card is about.", |ui| {
            ui.radio_value(&mut p.thread_selection, ThreadSelection::MostRecent, "Most recent");
            ui.radio_value(&mut p.thread_selection, ThreadSelection::LongestRunning, "Longest running");
        });
        field(ui, "Update at most every", "Discord ignores updates that come too quickly.", |ui| {
            ui.add(egui::DragValue::new(&mut p.min_update_interval_secs).range(1..=60).suffix(" s"));
        });

        if let Some(name) = copied {
            self.confirm(format!("Copied {name}"));
        }
    }
}

fn when_label(when: FrameWhen) -> &'static str {
    match when {
        FrameWhen::Working => "Working",
        FrameWhen::Waiting => "Waiting",
        FrameWhen::Idle => "Idle",
        FrameWhen::Always => "Always",
    }
}
