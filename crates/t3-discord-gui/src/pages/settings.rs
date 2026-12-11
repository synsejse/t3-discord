//! Privacy and Advanced.

use egui::{RichText, Ui};
use t3_config::ThemeChoice;

use crate::{
    app::App,
    theme::pal,
    widgets::{field, quiet_button, section, text_field},
};

impl App {
    pub(crate) fn privacy(&mut self, ui: &mut Ui) {
        let p = &mut self.draft.privacy;

        section(ui, "What the card may show", "Anyone who can see your Discord profile sees the card.");
        ui.checkbox(&mut p.show_project_name, "Project names");
        ui.checkbox(&mut p.show_thread_title, "Thread titles");
        ui.checkbox(&mut p.show_model, "The model and its logo");
        ui.checkbox(&mut p.show_environment_name, "Machine names");
        ui.add_space(4.0);
        field(ui, "Shown instead", "Replaces a project name or thread title you chose not to show.", |ui| {
            text_field(ui, &mut p.hidden_placeholder, "a secret project");
        });

        section(ui, "Projects to keep private", "Their names and thread titles are always replaced.");
        let mut remove = None;
        for (i, name) in p.hidden_projects.iter().enumerate() {
            field(ui, name, "", |ui| {
                if quiet_button(ui, "Remove").clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            p.hidden_projects.remove(i);
        }
        ui.horizontal(|ui| {
            let input = ui.add(
                egui::TextEdit::singleline(&mut self.new_hidden_project)
                    .hint_text("Project name")
                    .margin(egui::Margin::symmetric(8, 6))
                    .desired_width(240.0),
            );
            let enter = input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let name = self.new_hidden_project.trim();
            let fresh = !name.is_empty() && !p.hidden_projects.iter().any(|h| h.eq_ignore_ascii_case(name));
            if (ui.add_enabled(fresh, egui::Button::new("Keep private")).clicked() || enter) && fresh {
                p.hidden_projects.push(name.to_owned());
                self.new_hidden_project.clear();
            }
        });
    }

    pub(crate) fn advanced(&mut self, ui: &mut Ui) {
        let muted_color = pal(ui).muted;
        let c = &mut self.draft;

        section(ui, "This window", "");
        field(ui, "Appearance", "", |ui| {
            ui.radio_value(&mut c.general.theme, ThemeChoice::System, "Match the desktop");
            ui.radio_value(&mut c.general.theme, ThemeChoice::Light, "Light");
            ui.radio_value(&mut c.general.theme, ThemeChoice::Dark, "Dark");
        });

        section(ui, "Starting up", "");
        field(ui, "When the service starts", "", |ui| {
            ui.radio_value(&mut c.general.enabled_on_start, true, "Show on Discord");
            ui.radio_value(&mut c.general.enabled_on_start, false, "Stay hidden");
        });

        section(ui, "History", "Agent runs are recorded on this computer to count agent time.");
        field(ui, "Record agent runs", "", |ui| {
            ui.checkbox(&mut c.general.record_history, "");
        });
        field(ui, "Keep them for", "Set to 0 to keep them forever.", |ui| {
            ui.add(egui::DragValue::new(&mut c.general.history_retention_days).range(0..=3650).suffix(" days"));
        });

        section(ui, "Connection", "");
        field(ui, "Retry after", "The wait doubles after each failed attempt, up to the longest wait.", |ui| {
            ui.add(egui::DragValue::new(&mut c.connection.reconnect_min_secs).range(1..=60).suffix(" s"));
            ui.label("at first,");
            ui.add(egui::DragValue::new(&mut c.connection.reconnect_max_secs).range(5..=3600).suffix(" s"));
            ui.label("at most");
        });
        field(ui, "T3 Connect address", "Leave empty to use T3's own.", |ui| {
            text_field(ui, &mut c.connection.base_url_override, "https://relay.t3.codes/");
        });
        field(ui, "Log detail", "A tracing filter, such as info or t3_api=debug,info.", |ui| {
            text_field(ui, &mut c.general.log_level, "info");
        });

        section(ui, "Files", "");
        for (name, path) in [
            ("Settings", &self.paths.config_file),
            ("History and sign-in", &self.paths.database_file),
            ("Service socket", &self.paths.ipc_socket),
        ] {
            field(ui, name, "", |ui| {
                ui.add(egui::Label::new(RichText::new(path.display().to_string()).color(muted_color)).selectable(true));
            });
        }
        ui.add_space(4.0);
        if ui.button("Open the settings folder").clicked()
            && let Some(dir) = self.paths.config_file.parent()
        {
            let _ = open::that_detached(dir);
        }
    }
}
