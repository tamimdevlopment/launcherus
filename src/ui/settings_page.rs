use super::{App, Page};
use crate::i18n::Lang;
use crate::settings::set_autostart;
use eframe::egui;

const RUNTIME_EXE_NAME_WIN: &str = "TurboWarp.exe";
const RUNTIME_EXE_NAME_LINUX: &str = "turbowarp-desktop";

fn shared_runtime_path() -> Option<std::path::PathBuf> {
    if cfg!(windows) {
        let pf = std::env::var_os("ProgramFiles")?;
        Some(std::path::PathBuf::from(pf).join("Launcherus").join("win-unpacked").join(RUNTIME_EXE_NAME_WIN))
    } else {
        let p = std::path::PathBuf::from("/usr/lib/launcherus/linux-unpacked").join(RUNTIME_EXE_NAME_LINUX);
        p.is_file().then_some(p)
    }
}
impl App {
    pub(super) fn save_settings(&mut self) {
        if let Err(e) = self.settings.save() { self.message = e; }
    }

    pub(super) fn settings_view(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;
        if ui.button(self.t("Back", "رجوع")).clicked() { self.page = Page::Store; }
        ui.heading(self.t("Settings", "الإعدادات"));
        let label = self.t("Open launcherus engine", "فتح محرك launcherus");
        if ui.button(label).clicked() {
            match shared_runtime_path() {
                Some(path) if path.is_file() => {
                    if let Err(e) = std::process::Command::new(path).spawn() {
                        self.message = e.to_string();
                    }
                }
                _ => self.message = "TURBOWARP_RUNTIME_NOT_FOUND".into(),
            }
        }
        let (dark, light) = (self.t("Dark", "داكن"), self.t("Light", "فاتح"));
        ui.horizontal(|ui| {
            changed |= ui.selectable_value(&mut self.settings.light, false, dark).changed();
            changed |= ui.selectable_value(&mut self.settings.light, true, light).changed();
        });
        ui.horizontal(|ui| {
            changed |= ui.selectable_value(&mut self.settings.lang, Lang::En, "English").changed();
            changed |= ui.selectable_value(&mut self.settings.lang, Lang::Ar, crate::i18n::shape("العربية")).changed();
        });

        ui.label(self.t("Game install folder", "مسار تثبيت الألعاب"));
        ui.label(self.settings.install_dir.display().to_string());
        // Existing games are not moved; the folder cannot change during a download or a game.
        let idle = self.download.is_none() && self.running.is_none();
        let change = self.t("Change", "تغيير");
        if ui.add_enabled(idle, egui::Button::new(change)).clicked() {
            if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                self.settings.install_dir = folder;
                changed = true;
            }
        }

        let label = self.t("Start with the system", "التشغيل مع بدء النظام");
        if ui.checkbox(&mut self.settings.autostart, label).changed() {
            if let Err(e) = set_autostart(self.settings.autostart) {
                self.settings.autostart = !self.settings.autostart;
                self.message = e;
            }
            changed = true;
        }
        if changed { self.save_settings(); }
        ui.add_space(8.0);
        if ui.button(self.t("Log out", "تسجيل خروج")).clicked() { self.logout(); }
        ui.add_space(20.0);
        ui.separator();
        ui.add_space(8.0);
        let label = self.t("Delete Account — Stop Data Collection", "حذف الحساب — إيقاف جمع البيانات");
        let button = egui::Button::new(egui::RichText::new(label).color(egui::Color32::WHITE))
            .fill(egui::Color32::from_rgb(200, 35, 35));
        if ui.add(button).clicked() { self.confirm_delete = true; }

        if self.confirm_delete {
            egui::Window::new(self.t("Delete your account?", "حذف حسابك؟"))
                .collapsible(false)
                .resizable(false)
                .show(ui.ctx(), |ui| {
                    ui.label(self.t(
                        "This permanently deletes your account and library, and stops any future gameplay data collection. This cannot be undone.",
                        "هذا يحذف حسابك ومكتبتك نهائياً، ويوقف جمع أي بيانات لعب مستقبلاً. لا يمكن التراجع عن هذا.",
                    ));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.button(self.t("Cancel", "إلغاء")).clicked() { self.confirm_delete = false; }
                        let confirm = egui::Button::new(self.t("Yes, delete it", "نعم، احذفه"))
                            .fill(egui::Color32::from_rgb(200, 35, 35));
                        if ui.add(confirm).clicked() { self.delete_account(ui.ctx()); }
                    });
                });
        }
    }
}
