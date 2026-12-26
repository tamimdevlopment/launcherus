use super::{App, AuthTab, Job};
use crate::api;
use eframe::egui::{self, RichText};
use serde_json::Value;

impl App {
    /// Activation happens only after the backup file is verified on disk.
    pub(super) fn save_backup(&mut self, ctx: &egui::Context, v: &Value) {
        let content = v["backup_file"]["content"].as_str().unwrap_or_default().to_string();
        let name = v["backup_file"]["file_name"].as_str().unwrap_or("backup.txt");
        let saved = !content.is_empty()
            && rfd::FileDialog::new().set_file_name(name).save_file().is_some_and(|p| {
                std::fs::write(&p, &content).is_ok()
                    && std::fs::read_to_string(&p).is_ok_and(|s| s == content)
            });
        if !saved {
            self.message = self.t("Backup codes were not saved. Try again.", "لم يُحفظ ملف الرموز. أعد المحاولة.");
        } else if let Some(t) = v["confirmation_token"].as_str().map(String::from) {
            self.run(ctx, move || Job::Auth(api::confirm(&t)));
        } else {
            // Password reset: already signed in.
            self.token = v["token"].as_str().map(String::from);
            self.load_home(ctx);
        }
    }

    pub(super) fn auth_view(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(30.0);
                ui.heading(RichText::new("Launcherus").size(34.0));
                ui.add_space(16.0);
                ui.horizontal(|ui| {
                    for (t, en, ar) in [
                        (AuthTab::Login, "Log in", "تسجيل الدخول"),
                        (AuthTab::Register, "Create account", "إنشاء حساب"),
                        (AuthTab::Reset, "Recover account", "استعادة الحساب"),
                    ] {
                        let label = self.t(en, ar);
                        ui.selectable_value(&mut self.tab, t, label);
                    }
                });
                if self.tab == AuthTab::Register {
                    ui.label(self.t("Username", "اسم المستخدم"));
                    ui.text_edit_singleline(&mut self.username);
                }
                ui.label(self.t("Email", "البريد الإلكتروني"));
                ui.text_edit_singleline(&mut self.email);
                ui.label(if self.tab == AuthTab::Reset {
                    self.t("New password", "كلمة المرور الجديدة")
                } else {
                    self.t("Password", "كلمة المرور")
                });
                ui.add(egui::TextEdit::singleline(&mut self.password).password(true));
                if self.tab == AuthTab::Register {
                    ui.label(self.t("At least 10 characters", "10 أحرف على الأقل"));
                    for line in self.settings.lang.consent() {
                        ui.label(RichText::new(line).strong());
                    }
                    let label = self.t("I agree", "أوافق");
                    ui.checkbox(&mut self.agreed, label);
                }
                ui.add_space(12.0);
                let ready = self.job.is_none()
                    && (self.tab != AuthTab::Register
                        || (self.agreed && self.password.chars().count() >= 10 && (3..=24).contains(&self.username.trim().chars().count())));
                let label = if self.tab == AuthTab::Reset {
                    self.t("Choose codes file and continue", "اختر ملف الرموز وتابع")
                } else {
                    self.t("Continue", "متابعة")
                };
                if ui.add_enabled(ready, egui::Button::new(label)).clicked() {
                    self.message.clear();
                    let (e, p, u) = (self.email.clone(), self.password.clone(), self.username.clone());
                    let ctx = ui.ctx().clone();
                    match self.tab {
                        AuthTab::Login => self.run(&ctx, move || Job::Auth(api::login(&e, &p))),
                        AuthTab::Register => self.run(&ctx, move || Job::Auth(api::register(&e, &p, &u))),
                        AuthTab::Reset => {
                            if let Some(codes) = rfd::FileDialog::new().pick_file()
                                .and_then(|f| std::fs::read_to_string(f).ok())
                            {
                                self.run(&ctx, move || Job::Auth(api::reset(&e, &codes, &p)));
                            }
                        }
                    }
                }
            });
        });
    }
}
