//! Store home, search results, game page and company page.
use super::{field, id_of, App, Page};
use crate::i18n::shape;
use eframe::egui::{self, RichText};
use serde_json::Value;

pub(super) fn image(ui: &mut egui::Ui, url: &str, size: egui::Vec2) {
    if url.starts_with("https://") {
        ui.add(egui::Image::new(url.to_string()).fit_to_exact_size(size));
    }
}

fn list<'a>(v: &'a Value) -> &'a [Value] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
}

fn company_page(g: &Value) -> Page {
    Page::Company(g["company_id"].as_u64().unwrap_or(0), field(g, "company_name").to_string())
}

fn cards(ui: &mut egui::Ui, salt: &str, games: &[Value], open: &mut Option<Page>) {
    egui::ScrollArea::horizontal().id_salt(salt).show(ui, |ui| {
        ui.horizontal(|ui| {
            for g in games {
                egui::Frame::group(ui.style()).rounding(10.0).inner_margin(10.0).show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.set_width(160.0);
                        image(ui, field(g, "cover_url"), egui::vec2(160.0, 90.0));
                        if ui.button(RichText::new(shape(field(g, "title"))).strong()).clicked() {
                            *open = Some(Page::Game(g.clone()));
                        }
                        if ui.link(shape(field(g, "company_name"))).clicked() {
                            *open = Some(company_page(g));
                        }
                    });
                });
            }
        });
    });
}

impl App {
    pub(super) fn store_view(&mut self, ui: &mut egui::Ui) {
        let mut open = None;
        let mut download = None;
        let (mut search, mut refresh_company) = (false, None);
        if self.page != Page::Store && ui.button(self.t("Back", "رجوع")).clicked() {
            open = Some(Page::Store);
        }
        match self.page.clone() {
            Page::Game(g) => {
                let id = id_of(&g);
                egui::ScrollArea::vertical().show(ui, |ui| {
                    image(ui, field(&g, "cover_url"), egui::vec2(640.0, 360.0));
                    ui.heading(shape(field(&g, "title")));
                    if ui.link(shape(field(&g, "company_name"))).clicked() {
                        open = Some(company_page(&g));
                    }
                    ui.label(shape(field(&g, "description")));
                    ui.label(format!("{:.1} MB", g["file_size_mb"].as_f64().unwrap_or(0.0)));
                    match &self.download {
                        Some(d) if d.id == id => self.progress_bar(ui),
                        _ => {
                            let label = self.t("Download", "تحميل");
                            if ui.add_enabled(self.download.is_none(), egui::Button::new(label)).clicked() {
                                download = Some(id);
                            }
                        }
                    }
                });
            }
            Page::Company(id, name) => {
                let logo = list(&self.home["top_companies"]).iter()
                    .find(|c| id_of(c) == id)
                    .map(|c| field(c, "logo_url").to_string())
                    .unwrap_or_default();
                image(ui, &logo, egui::vec2(96.0, 96.0));
                ui.heading(shape(&name));
                let search_label = self.t("Search", "بحث");
                let sort_label = self.t("Most downloaded first", "الأكثر تحميلاً أولاً");
                ui.horizontal(|ui| {
                    ui.text_edit_singleline(&mut self.company_query);
                    let clicked = ui.button(search_label).clicked();
                    let sorted = ui.checkbox(&mut self.company_by_downloads, sort_label).changed();
                    if clicked || sorted { refresh_company = Some(id); }
                });
                egui::ScrollArea::vertical().show(ui, |ui| {
                    cards(ui, "company", &self.games, &mut open);
                });
            }
            page => {
                let label = self.t("Search", "بحث");
                ui.horizontal(|ui| {
                    let edit = ui.text_edit_singleline(&mut self.query);
                    let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    search = ui.button(label).clicked() || enter;
                });
                egui::ScrollArea::vertical().show(ui, |ui| {
                    if page == Page::Results {
                        cards(ui, "results", &self.games, &mut open);
                        return;
                    }
                    ui.heading(self.t("Top 20 companies", "أفضل 20 شركة"));
                    ui.horizontal_wrapped(|ui| {
                        for c in list(&self.home["top_companies"]) {
                            if ui.button(shape(field(c, "name"))).clicked() {
                                open = Some(Page::Company(id_of(c), field(c, "name").to_string()));
                            }
                        }
                    });
                    ui.heading(self.t("Most downloaded", "الأكثر تحميلاً"));
                    cards(ui, "popular", list(&self.home["top_downloaded"]), &mut open);
                    ui.heading(self.t("Newest", "الأجدد"));
                    cards(ui, "newest", list(&self.home["newest_games"]), &mut open);
                });
            }
        }
        let ctx = ui.ctx().clone();
        if let Some(page) = open {
            if let Page::Company(id, _) = &page {
                let id = *id;
                self.company_query.clear();
                self.load_company(&ctx, id);
            }
            self.page = page;
        }
        if let Some(id) = refresh_company { self.load_company(&ctx, id); }
        if search { self.search(&ctx); }
        if let Some(id) = download { self.start_download(&ctx, id); }
    }
}
