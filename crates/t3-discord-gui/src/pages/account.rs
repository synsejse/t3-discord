//! Account: signing in to T3 and choosing which machines to follow.

use egui::Ui;
use t3_ipc::{AuthState, LinkState, Request};

use crate::{
    app::App,
    link::Link,
    theme::{self, pal},
    widgets::{busy_line, muted, primary_button, section, state_line},
};

impl App {
    pub(crate) fn account(&mut self, ui: &mut Ui, link: &Link) {
        let Some(s) = link.status() else {
            self.service_absent(ui, link);
            return;
        };
        let p = pal(ui);

        match &s.auth {
            AuthState::SignedOut => {
                section(ui, "Sign in to T3", "Use the email address of your T3 account. T3 emails you a six-digit code.");
                self.email_form(ui);
            }
            AuthState::Error { message } => {
                section(ui, "Sign in to T3", "Use the email address of your T3 account. T3 emails you a six-digit code.");
                ui.colored_label(p.problem_text, message);
                self.email_form(ui);
            }
            AuthState::Working { message } => {
                section(ui, "Signing in", "");
                busy_line(ui, message.trim_end_matches('…'));
            }
            AuthState::AwaitingCode { email } => {
                section(ui, "Enter your code", &format!("T3 sent a six-digit code to {email}."));
                ui.horizontal(|ui| {
                    let field = ui.add(
                        egui::TextEdit::singleline(&mut self.code)
                            .hint_text("123456")
                            .char_limit(8)
                            .font(theme::medium(16.0))
                            .margin(egui::Margin::symmetric(8, 6))
                            .desired_width(110.0),
                    );
                    let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let ready = self.code.trim().len() >= 6;
                    let verify = ui.add_enabled_ui(ready, |ui| primary_button(ui, "Verify code")).inner;
                    if verify.clicked() || (enter && ready) {
                        self.poller.send(Request::SignInCode { code: self.code.trim().to_string() });
                    }
                    if ui.button("Use another email").clicked() {
                        self.poller.send(Request::CancelSignIn);
                    }
                });
            }
            AuthState::SignedIn { display_name, email, .. } => {
                let name = display_name.as_deref().or(email.as_deref()).unwrap_or("Your T3 account");
                section(ui, name, email.as_deref().filter(|e| *e != name).unwrap_or_default());
                ui.horizontal(|ui| {
                    if ui.button("Reconnect").clicked() {
                        self.poller.send(Request::Reconnect);
                        self.confirm("Reconnecting");
                    }
                    if ui.button("Sign out").clicked() {
                        self.poller.send(Request::SignOut);
                        self.confirm("Signed out");
                    }
                });
            }
        }
        if let Some(notice) = &s.notice {
            ui.add_space(4.0);
            state_line(ui, theme::WAITING, true, notice);
        }

        section(ui, "Machines", "Tick the machines to follow. With none ticked, all of them are followed.");
        if s.environments.is_empty() && s.listing_machines {
            busy_line(ui, "Finding your machines");
        } else if s.environments.is_empty() {
            muted(ui, "No machines yet. They appear once you sign in and T3 Code is linked to T3 Connect.");
        }
        egui::Grid::new("machines").num_columns(2).spacing([28.0, 8.0]).show(ui, |ui| {
            for env in &s.environments {
                let ids = &mut self.draft.connection.environment_ids;
                let mut ticked = ids.contains(&env.id);
                if ui.checkbox(&mut ticked, &env.name).changed() {
                    if ticked {
                        ids.push(env.id.clone());
                    } else {
                        ids.retain(|i| i != &env.id);
                    }
                }
                let (color, lit, text) = match &env.link {
                    LinkState::Connected => (theme::LIVE, true, "Connected".to_owned()),
                    LinkState::Connecting => {
                        busy_line(ui, "Connecting");
                        ui.end_row();
                        continue;
                    }
                    LinkState::Disconnected => (p.muted, false, "Not followed".to_owned()),
                    LinkState::Offline => (p.muted, false, "Machine is offline".to_owned()),
                    LinkState::ApprovalPending { code } => {
                        (theme::WAITING, true, format!("Approve this device in T3 Code with code {code}"))
                    }
                    LinkState::Error { message } => (theme::PROBLEM, true, message.clone()),
                };
                state_line(ui, color, lit, &text);
                ui.end_row();
            }
        });
    }

    fn email_form(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let field = ui.add(
                egui::TextEdit::singleline(&mut self.email)
                    .hint_text("you@example.com")
                    .margin(egui::Margin::symmetric(8, 6))
                    .desired_width(280.0),
            );
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let ready = self.email.contains('@');
            let send = ui.add_enabled_ui(ready, |ui| primary_button(ui, "Email me a code")).inner;
            if (send.clicked() || enter) && ready {
                self.poller.send(Request::SignInStart { email: self.email.trim().to_string() });
                self.code.clear();
            }
        });
    }
}
