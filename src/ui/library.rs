//! Steam-like library: collapsible list on the left, selected game in the middle.
use super::store::image;
use super::{field, id_of, App};
use crate::games;
use crate::i18n::shape;
use eframe::egui::{self, Color32, RichText};
use std::sync::atomic::Ordering;

impl App {
    /// Progress with pause and resume for the active download.
    pub(super) fn progress_bar(&self, ui: &mut egui::Ui) {
        let Some(d) = &self.download else { return };
        let percent = d.progress.percent.load(Ordering::Relaxed);
        ui.add(egui::ProgressBar::new(percent as f32 / 100.0).show_percentage());
        let paused = d.progress.paused.load(Ordering::Relaxed);
                let label = if paused { self.t("Resume", "استئناف") } else { self.t("Pause", "إيقاف مؤقت") };
        if ui.button(label).clicked() {
            d.progress.paused.store(!paused, Ordering::Relaxed);
        }
        if ui.button(self.t("Cancel", "إلغاء")).clicked() {
            d.progress.cancelled.store(true, Ordering::Relaxed);
        }
    }

    pub(super) fn library_view(&mut self, ctx: &egui::Context) {
        if self.show_sidebar {
            egui::SidePanel::left("games").resizable(true).default_width(240.0).show(ctx, |ui| {
                if ui.button(self.t("Hide list", "إخفاء القائمة")).clicked() { self.show_sidebar = false; }
                ui.label(format!("{}: {}", self.t("Games", "الألعاب"), self.owned.len()));
                ui.text_edit_singleline(&mut self.library_query);
                let q = self.library_query.to_lowercase();
                egui::ScrollArea::vertical().show(ui, |ui| {
                    for g in self.owned.iter().filter(|g| field(g, "title").to_lowercase().contains(&q)) {
                        ui.horizontal(|ui| {
                            image(ui, field(g, "cover_url"), egui::vec2(20.0, 20.0));
                            let chosen = self.selected == Some(id_of(g));
                            if ui.selectable_label(chosen, shape(field(g, "title"))).clicked() {
                                self.selected = Some(id_of(g));
                            }
                        });
                    }
                });
            });
        }
        egui::CentralPanel::default().show(ctx, |ui| {
            if !self.show_sidebar && ui.button(self.t("Show list", "إظهار القائمة")).clicked() {
                self.show_sidebar = true;
            }
            let Some(g) = self.owned.iter().find(|g| Some(id_of(g)) == self.selected).cloned() else {
                ui.label(self.t("Select a game", "اختر لعبة"));
                return;
            };
            let id = id_of(&g);
            let cover = field(&g, "cover_url");
            if cover.starts_with("https://") {
                egui::Image::new(cover.to_string()).paint_at(ui, ui.available_rect_before_wrap());
            }
            ui.add_space(ui.available_height() * 0.6);
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.heading(shape(field(&g, "title")));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.menu_button("⋮", |ui| {
                            if ui.button(self.t("Uninstall", "حذف من الجهاز")).clicked() {
                                if let Err(e) = games::uninstall(&self.settings.install_dir, id) { self.message = e; }
                                ui.close_menu();
                            }
                        });
                    });
                });
                let exe = g["key_mapping"]["executables"][std::env::consts::OS].as_str()
                    .and_then(|p| games::executable(&self.settings.install_dir, id, p))
                    .filter(|p| p.is_file());
                let big = |text: &str, color: Color32| {
                    egui::Button::new(RichText::new(text).size(22.0).color(Color32::WHITE))
                        .fill(color)
                        .min_size(egui::vec2(160.0, 44.0))
                };
                if self.running.as_ref().is_some_and(|r| r.0 == id) {
                    if ui.add(big("STOP", Color32::from_rgb(190, 40, 40))).clicked() { self.stop_game(); }
                } else if self.download.as_ref().is_some_and(|d| d.id == id) {
                    self.progress_bar(ui);
                } else if let Some(exe) = exe {
                    let button = big("PLAY", Color32::from_rgb(40, 150, 60));
                    if ui.add_enabled(self.running.is_none(), button).clicked() { self.play(id, exe, &g["key_mapping"]); }
                } else {
                    let label = self.t("Download", "تحميل");
                    if ui.add_enabled(self.download.is_none(), egui::Button::new(label)).clicked() {
                        self.start_download(ui.ctx(), id);
                    }
                }
            });
        });
    }
}
