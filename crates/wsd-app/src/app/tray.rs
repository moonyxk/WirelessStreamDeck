//! Tray behaviour: closing to the tray, the tray menu's status line and profile
//! entries, and the one-time questions that go with them.

use eframe::egui::{self, Align, CornerRadius, Layout, Stroke};
use fastframe_autostart::{Start as AutostartStart, State as AutostartState};

use super::WirelessStreamDeckApp;
use super::shell::role_label;
use crate::theme::{self, radius, space};
use crate::widgets::{self, Btn};

/// Fixed tray entries for profiles; the tray needs `'static` ids, so unused
/// slots stay hidden.
pub(crate) const PROFILE_SLOTS: [&str; 8] = [
    "profile-0",
    "profile-1",
    "profile-2",
    "profile-3",
    "profile-4",
    "profile-5",
    "profile-6",
    "profile-7",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CloseAction {
    Quit,
    Hide,
    ExplainThenHide,
}

pub(super) fn close_action(
    has_tray: bool,
    close_to_tray: bool,
    quitting: bool,
    hint_shown: bool,
) -> CloseAction {
    if quitting || !has_tray || !close_to_tray {
        CloseAction::Quit
    } else if hint_shown {
        CloseAction::Hide
    } else {
        CloseAction::ExplainThenHide
    }
}

fn show_notification(title: String, body: String) {
    let spawned = std::thread::Builder::new()
        .name("wsd-notification".into())
        .spawn(move || {
            if let Err(error) = notify_rust::Notification::new()
                .appname("Wireless Stream Deck")
                .summary(&title)
                .body(&body)
                .show()
                .map(drop)
            {
                log::warn!("could not show notification: {error}");
            }
        });
    if let Err(error) = spawned {
        log::warn!("could not start notification thread: {error}");
    }
}

impl WirelessStreamDeckApp {
    pub(super) fn handle_close_request(&mut self, ctx: &egui::Context) {
        if !ctx.input(|input| input.viewport().close_requested()) {
            return;
        }
        match close_action(
            self.tray.is_some(),
            self.settings.close_to_tray,
            self.quitting,
            self.settings.tray_hint_shown,
        ) {
            CloseAction::Quit => {}
            CloseAction::Hide => {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            }
            CloseAction::ExplainThenHide => {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.tray_hint_open = true;
            }
        }
    }

    pub(super) fn quit_from_tray(&mut self, ctx: &egui::Context) {
        self.quitting = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    /// Switches to the profile behind a tray slot; `false` if `id` is no slot.
    pub(super) fn handle_tray_profile(&mut self, id: &str) -> bool {
        let Some(slot) = PROFILE_SLOTS.iter().position(|slot| *slot == id) else {
            return false;
        };
        if let Some(profile) = self.config.profiles.get(slot).map(|profile| profile.id)
            && profile != self.config.active_profile
        {
            self.config.active_profile = profile;
            self.set_page_from_profile();
        }
        true
    }

    /// Updates the tray's status line and profile entries when they changed.
    pub(super) fn refresh_tray_menu(&mut self) {
        if self.tray.is_none() {
            return;
        }
        let status = match self.settings.role {
            Some(role) => format!(
                "{} · {} {}",
                self.t(role_label(role)),
                self.network_peers.len(),
                self.t("devices online")
            ),
            None => self.t("Wireless Stream Deck"),
        };
        let mut labels = vec![status];
        labels.extend(
            self.config
                .profiles
                .iter()
                .take(PROFILE_SLOTS.len())
                .map(|profile| {
                    let mark = if profile.id == self.config.active_profile {
                        "✓"
                    } else {
                        "   "
                    };
                    format!("{mark} {}", profile.name)
                }),
        );
        if labels == self.tray_menu_labels {
            return;
        }
        let Some(tray) = self.tray.as_mut() else {
            return;
        };
        tray.set_label("status", labels[0].clone());
        for (index, slot) in PROFILE_SLOTS.iter().enumerate() {
            match labels.get(index + 1) {
                Some(label) => {
                    tray.set_label(slot, label.clone());
                    tray.set_visible(slot, true);
                }
                None => tray.set_visible(slot, false),
            }
        }
        self.tray_menu_labels = labels;
    }

    /// Shows a system notification for each new permission request while the
    /// window is hidden or in the background.
    pub(super) fn notify_new_permissions(&mut self, ctx: &egui::Context) {
        let pending = &self.pending_permissions;
        self.notified_permissions
            .retain(|request_id| pending.contains_key(request_id));
        let fresh = pending
            .iter()
            .filter(|(request_id, _)| !self.notified_permissions.contains(*request_id))
            .map(|(request_id, request)| {
                (
                    request_id.clone(),
                    format!(
                        "{}: {}",
                        self.device_label(&request.requester),
                        request.description
                    ),
                )
            })
            .collect::<Vec<_>>();
        if fresh.is_empty() {
            return;
        }
        let in_view = ctx.input(|input| input.viewport().focused.unwrap_or(false));
        let wanted = self.tray.is_some() && self.settings.permission_notifications && !in_view;
        let title = self.t("Permission approval required");
        for (request_id, body) in fresh {
            self.notified_permissions.insert(request_id);
            if wanted {
                show_notification(title.clone(), body);
            }
        }
    }

    pub(super) fn show_tray_dialogs(&mut self, ctx: &egui::Context) {
        if self.tray_hint_open {
            self.show_tray_hint(ctx);
        } else if self.settings.role.is_some() && !self.settings.autostart_asked {
            match self.autostart_state {
                Some(AutostartState::Unsupported) => {
                    self.settings.autostart_asked = true;
                    self.mark_settings_dirty();
                }
                Some(state) => self.show_autostart_question(ctx, state),
                None => {}
            }
        }
    }

    fn dialog_frame(ctx: &egui::Context) -> (egui::Frame, egui::Color32) {
        let palette = theme::palette(ctx);
        let frame = egui::Frame::new()
            .fill(palette.shell)
            .stroke(Stroke::new(theme::stroke::HAIRLINE, palette.border))
            .corner_radius(CornerRadius::same(radius::SURFACE))
            .shadow(palette.soft_shadow())
            .inner_margin(egui::Margin::same(space::XL as i8));
        (frame, palette.overlay)
    }

    fn show_tray_hint(&mut self, ctx: &egui::Context) {
        let (frame, overlay) = Self::dialog_frame(ctx);
        let title = self.t("Keeps running in the tray");
        let body = self.t(
            "Closing the window keeps Wireless Stream Deck running in the tray. Use Quit in the tray menu to exit. You can change this in Settings.",
        );
        let ok = self.t("OK");
        let mut done = false;
        let modal = egui::Modal::new(egui::Id::NULL.with("wsd-tray-hint"))
            .frame(frame)
            .backdrop_color(overlay)
            .show(ctx, |ui| {
                ui.set_width(380.0);
                ui.label(widgets::section_title(&title));
                ui.add_space(space::S);
                ui.add(egui::Label::new(&body).wrap());
                ui.add_space(space::XL);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    done = ui.add(Btn::primary(&ok)).clicked();
                });
            });
        if done || modal.should_close() {
            self.tray_hint_open = false;
            self.settings.tray_hint_shown = true;
            self.mark_settings_dirty();
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }
    }

    fn show_autostart_question(&mut self, ctx: &egui::Context, state: AutostartState) {
        let (frame, overlay) = Self::dialog_frame(ctx);
        let title = self.t("Start with the system?");
        let body = self.t(
            "Wireless Stream Deck can start hidden in the tray when you sign in. You can change this later in Settings.",
        );
        let yes = self.t("Start with the system");
        let no = self.t("Don't start");
        let enabled = state.start().is_some();
        let mut choice = None;
        let modal = egui::Modal::new(egui::Id::NULL.with("wsd-autostart-question"))
            .frame(frame)
            .backdrop_color(overlay)
            .show(ctx, |ui| {
                ui.set_width(400.0);
                ui.label(widgets::section_title(&title));
                ui.add_space(space::S);
                ui.add(egui::Label::new(&body).wrap());
                ui.add_space(space::XL);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (yes_button, no_button) = if enabled {
                        (Btn::primary(&yes), Btn::secondary(&no))
                    } else {
                        (Btn::secondary(&yes), Btn::primary(&no))
                    };
                    if ui.add(yes_button).clicked() {
                        choice = Some(true);
                    }
                    if ui.add(no_button).clicked() {
                        choice = Some(false);
                    }
                });
            });
        if modal.should_close() && choice.is_none() {
            choice = Some(enabled);
        }
        if let Some(start) = choice {
            self.settings.autostart_asked = true;
            self.mark_settings_dirty();
            let wanted = start.then_some(AutostartStart::Hidden);
            if wanted != state.start() {
                self.request_autostart(wanted);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{CloseAction, close_action};

    #[test]
    fn closing_hides_to_the_tray_only_when_there_is_one() {
        assert_eq!(close_action(true, true, false, true), CloseAction::Hide);
        assert_eq!(
            close_action(true, true, false, false),
            CloseAction::ExplainThenHide
        );
        assert_eq!(close_action(false, true, false, true), CloseAction::Quit);
        assert_eq!(close_action(true, false, false, true), CloseAction::Quit);
        assert_eq!(close_action(true, true, true, false), CloseAction::Quit);
    }
}
