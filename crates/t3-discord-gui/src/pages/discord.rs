//! Discord: the application the card is published under, and its images.

use egui::Ui;
use t3_config::{PresenceButton, SmallImage};

use crate::{
    app::App,
    widgets::{field, muted, quiet_button, room_before, section, text_field, text_field_sized},
};

impl App {
    pub(crate) fn discord(&mut self, ui: &mut Ui) {
        let d = &mut self.draft.discord;
        let new_keyword = &mut self.new_provider_keyword;

        section(
            ui,
            "Application",
            "Discord publishes the card under an application of yours. Its name is the title of the activity.",
        );
        let id = d.application_id.trim();
        let help = if id.is_empty() {
            "Create an application in the Developer Portal and paste its Application ID here."
        } else if !id.chars().all(|c| c.is_ascii_digit()) {
            "An Application ID is all digits."
        } else {
            ""
        };
        field(ui, "Application ID", help, |ui| {
            text_field(ui, &mut d.application_id, "1234567890123456789");
        });
        field(ui, "", "", |ui| {
            ui.hyperlink_to("Open the Discord Developer Portal", "https://discord.com/developers/applications");
        });

        section(
            ui,
            "Images",
            "Enter the name of an image uploaded to your application's Rich Presence art assets, or an https address.",
        );
        field(ui, "Large image", "", |ui| {
            text_field(ui, &mut d.large_image, "t3code");
        });
        field(ui, "Large image hover text", "Placeholders work here.", |ui| {
            text_field(ui, &mut d.large_text, "T3 Code");
        });
        field(ui, "Small image shows", "", |ui| {
            ui.radio_value(&mut d.small_image, SmallImage::Provider, "The model's logo");
            ui.radio_value(&mut d.small_image, SmallImage::Status, "The status");
            ui.radio_value(&mut d.small_image, SmallImage::None, "Nothing");
        });
        if d.small_image != SmallImage::None {
            field(ui, "Small image hover text", "Placeholders work here.", |ui| {
                text_field(ui, &mut d.small_text, "{model}");
            });
        }

        if d.small_image == SmallImage::Provider {
            section(
                ui,
                "Model logos",
                "When the model or provider name contains the word on the left, the small image is the one on the right.",
            );
            let mut remove = None;
            for (keyword, image) in d.provider_images.iter_mut() {
                field(ui, keyword, "", |ui| {
                    let room = room_before(ui, "Remove", 1);
                    text_field_sized(ui, image, "image name", room);
                    if quiet_button(ui, "Remove").clicked() {
                        remove = Some(keyword.clone());
                    }
                });
            }
            if let Some(keyword) = remove {
                d.provider_images.remove(&keyword);
            }
            field(ui, "", "", |ui| {
                ui.add(
                    egui::TextEdit::singleline(new_keyword)
                        .hint_text("A word, such as mistral")
                        .margin(egui::Margin::symmetric(8, 6))
                        .desired_width(200.0),
                );
                let key = new_keyword.trim().to_lowercase();
                let fresh = !key.is_empty() && !d.provider_images.contains_key(&key);
                if ui.add_enabled(fresh, egui::Button::new("Add word")).clicked() {
                    d.provider_images.insert(key.clone(), key);
                    new_keyword.clear();
                }
            });
        }

        if d.small_image != SmallImage::None {
            let guidance = if d.small_image == SmallImage::Provider {
                "Used when no model logo matches."
            } else {
                ""
            };
            section(ui, "Status images", guidance);
            field(ui, "Working", "", |ui| {
                text_field(ui, &mut d.small_image_working, "working");
            });
            field(ui, "Waiting", "", |ui| {
                text_field(ui, &mut d.small_image_waiting, "waiting");
            });
            field(ui, "Idle", "", |ui| {
                text_field(ui, &mut d.small_image_idle, "idle");
            });
        }

        section(ui, "Buttons", "Up to two links under the card. Other people see them; you don't see your own.");
        let mut remove = None;
        for (i, b) in d.buttons.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                // The text and its link share the row, the link getting the larger part.
                let room = room_before(ui, "Remove", 2);
                text_field_sized(ui, &mut b.label, "Button text", room * 0.36);
                text_field_sized(ui, &mut b.url, "https://", room * 0.64);
                if quiet_button(ui, "Remove").clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            d.buttons.remove(i);
        }
        if d.buttons.is_empty() {
            muted(ui, "No buttons.");
        }
        if d.buttons.len() < 2 && ui.button("Add a button").clicked() {
            d.buttons.push(PresenceButton::default());
        }
    }
}
