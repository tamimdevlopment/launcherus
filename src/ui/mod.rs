mod auth;
mod library;
mod settings_page;
mod store;

use crate::games::{self, Links, Progress};
use crate::settings::Settings;
use crate::telemetry::{self, Recorder};
use crate::{api, updater};
use eframe::egui;
use serde_json::Value;
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

#[derive(Default, PartialEq, Clone, Copy)]
pub enum AuthTab { #[default] Login, Register, Reset }

#[derive(Default, PartialEq, Clone)]
pub enum Page { #[default] Store, Results, Game(Value), Company(u64, String), Library, Settings }

pub enum Job {
    Auth(Result<Value, String>),
    Home(Result<Value, String>),
    Games(Result<Value, String>),
    Library(Result<Value, String>),
    Deleted(Result<Value, String>),
}

pub struct Download {
    pub id: u64,
    pub progress: Arc<Progress>,
    result: Receiver<Result<(), String>>,
}

pub struct App {
    pub settings: Settings,
    pub tab: AuthTab,
    pub email: String,
    pub password: String,
    pub username: String,
    pub agreed: bool,
    pub token: Option<String>,
    pub message: String,
    pub query: String,
    pub library_query: String,
    pub company_query: String,
    pub company_by_downloads: bool,
    pub home: Value,
    pub recorder: Option<Recorder>,
    pub show_sidebar: bool,
    pub selected: Option<u64>,
    pub page: Page,
    pub games: Vec<Value>,
    pub owned: Vec<Value>,
    pub job: Option<Receiver<Job>>,
    pub download: Option<Download>,
    pub running: Option<(u64, std::process::Child)>,
    pub game_job: Option<crate::winjob::JobHandle>,
    pub confirm_delete: bool,
    update: Option<Receiver<Result<bool, String>>>,
}

pub fn id_of(g: &Value) -> u64 {
    g["id"].as_u64().unwrap_or(0)
}

pub fn field<'a>(g: &'a Value, key: &str) -> &'a str {
    g[key].as_str().unwrap_or("")
}

impl App {
    pub fn new(ctx: &egui::Context) -> Self {
        let (tx, rx) = channel();
        let c = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(updater::update());
            c.request_repaint();
        });
                let mut app = App {
            settings: Settings::load(),
            tab: AuthTab::default(),
            email: String::new(),
            password: String::new(),
            username: String::new(),
            agreed: false,
            token: crate::settings::load_token(),
            message: String::new(),
            query: String::new(),
            library_query: String::new(),
            company_query: String::new(),
            company_by_downloads: false,
            home: Value::Null,
            recorder: None,
            show_sidebar: true,
            selected: None,
            page: Page::Store,
            games: Vec::new(),
            owned: Vec::new(),
            job: None,
            download: None,
            running: None,
            game_job: None,
            confirm_delete: false,
            update: Some(rx),
        };
        if app.token.is_some() { app.load_home(ctx); }
        if let Some(t) = app.token.clone() {
            std::thread::spawn(move || telemetry::flush_pending(&t));
        }
        app
    }

    /// Deletes the account server-side, then logs out locally regardless of
    /// what is still in memory (owned games, cached store pages, etc.).
    pub fn delete_account(&mut self, ctx: &egui::Context) {
        let Some(t) = self.token.clone() else { return };
        self.confirm_delete = false;
        self.run(ctx, move || Job::Deleted(api::delete_account(&t)));
    }
    pub fn logout(&mut self) {
        self.stop_game();
        crate::settings::clear_token();
        self.token = None;
        self.email.clear();
        self.password.clear();
        self.username.clear();
        self.agreed = false;
        self.home = Value::Null;
        self.games.clear();
        self.owned.clear();
        self.tab = AuthTab::Login;
        self.page = Page::Store;
    }
    pub fn t(&self, en: &str, ar: &str) -> String {
        self.settings.lang.t(en, ar)
    }

    pub fn run(&mut self, ctx: &egui::Context, f: impl FnOnce() -> Job + Send + 'static) {
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(f());
            ctx.request_repaint();
        });
        self.job = Some(rx);
    }

    pub fn load_home(&mut self, ctx: &egui::Context) {
        self.run(ctx, move || Job::Home(api::home()));
    }

    pub fn search(&mut self, ctx: &egui::Context) {
        let q = self.query.clone();
        self.page = Page::Results;
        self.run(ctx, move || Job::Games(api::games(&q, "newest", None)));
    }

    pub fn load_company(&mut self, ctx: &egui::Context, id: u64) {
        let q = self.company_query.clone();
        let sort = if self.company_by_downloads { "most_downloaded" } else { "newest" };
        self.games.clear();
        self.run(ctx, move || Job::Games(api::games(&q, sort, Some(id))));
    }

    pub fn open_library(&mut self, ctx: &egui::Context) {
        let Some(t) = self.token.clone() else { return };
        self.page = Page::Library;
        self.run(ctx, move || Job::Library(api::library(&t)));
    }

    /// Acquires the game (if needed), then downloads and installs it.
    pub fn start_download(&mut self, ctx: &egui::Context, id: u64) {
        let Some(t) = self.token.clone() else { return };
        if self.download.is_some() { return; }
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        let progress = Arc::new(Progress::default());
        let shared = progress.clone();
        let root = self.settings.install_dir.clone();
        std::thread::spawn(move || {
            let _ = api::acquire(&t, id); // already owned is fine
            let key = api::decrypt_key(&t, id).ok().and_then(|v| v["key_b64"].as_str().map(String::from));
            let result = api::download_links(&t, id).and_then(|v| {
                let get = |k: &str| v[k].as_str().filter(|s| !s.is_empty()).map(String::from);
                let links = Links {
                    torrent: get("magnet_uri").or_else(|| get("torrent_url")),
                    direct: get("direct_fallback_url"),
                    sha256: get("sha256_hash").unwrap_or_default(),
                    license: get("license"),
                };
            games::install(&root, id, &links, &shared, key.as_deref())
        });
            let _ = tx.send(result);
            ctx.request_repaint();
        });
        self.download = Some(Download { id, progress, result: rx });
    }

    pub fn play(&mut self, id: u64, exe: std::path::PathBuf, key_mapping: &Value) {
        let folder = games::dir(&self.settings.install_dir, id);
        match std::process::Command::new(exe).current_dir(&folder).spawn() {
            Ok(child) => {
                self.game_job = crate::winjob::attach(&child);
                if let Some(token) = self.token.clone() {
                    let chat = key_mapping["chat_keys"].as_array()
                        .map(|a| a.iter().filter_map(|k| k.as_str().map(String::from)).collect())
                        .unwrap_or_default();
                    let map = telemetry::mapping(key_mapping, &folder);
                    self.recorder = telemetry::start(token, id, child.id(), map, chat, key_mapping.clone());
                }
                self.running = Some((id, child));
            }
            Err(e) => self.message = e.to_string(),
        }
    }

    pub fn stop_game(&mut self) {
        if let Some((_, mut child)) = self.running.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.game_job = None;
        if let Some(r) = &self.recorder { r.finish(); }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        if let Some(result) = self.update.as_ref().and_then(|r| r.try_recv().ok()) {
            self.update = None;
            match result {
                // The token lives in memory only, so the new version asks for login again.
                Ok(true) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                Ok(false) => {}
                Err(e) => self.message = e,
            }
        }
        if let Some(result) = self.download.as_ref().and_then(|d| d.result.try_recv().ok()) {
            self.download = None;
            if let Err(e) = result { self.message = e; }
        }
        if self.running.as_mut().is_some_and(|r| !matches!(r.1.try_wait(), Ok(None))) {
            self.running = None;
            if let Some(r) = &self.recorder { r.finish(); }
        }
        if let Some(result) = self.recorder.as_ref().and_then(|r| r.result.try_recv().ok()) {
            self.recorder = None;
            if let Err(e) = result { self.message = e; }
        }
        if self.download.is_some() || self.running.is_some() || self.recorder.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
        }
        let Some(job) = self.job.as_ref().and_then(|r| r.try_recv().ok()) else { return };
        self.job = None;
        match job {
            Job::Auth(Ok(v)) => {
                self.password.clear();
                if v["backup_file"].is_object() {
                    self.save_backup(ctx, &v);
                } else {
                    self.token = v["token"].as_str().map(String::from);
                    if let Some(t) = &self.token {
                        let _ = crate::settings::save_token(t);
                    }
                    self.load_home(ctx);
                }
            }
            Job::Home(Ok(v)) => self.home = v,
            Job::Games(Ok(v)) => self.games = v["items"].as_array().cloned().unwrap_or_default(),
            Job::Library(Ok(v)) => self.owned = v["items"].as_array().cloned().unwrap_or_default(),
            Job::Deleted(Ok(_)) => {
                self.stop_game();
                self.token = None;
                self.email.clear();
                self.password.clear();
                self.username.clear();
                self.agreed = false;
                self.home = Value::Null;
                self.games.clear();
                self.owned.clear();
                self.tab = AuthTab::Login;
                self.page = Page::Store;
                self.message = self.t("Account deleted.", "تم حذف حسابك.");
            }
            Job::Auth(Err(e)) if e == "EMAIL_ALREADY_EXISTS" => {
                self.tab = AuthTab::Login;
                self.message = self.t("Email already registered, please log in.", "البريد مسجل مسبقاً، يرجى تسجيل الدخول.");
            }
            Job::Auth(Err(e)) | Job::Home(Err(e)) | Job::Games(Err(e)) | Job::Library(Err(e)) | Job::Deleted(Err(e)) => self.message = e,
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.stop_game();
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.poll(ctx);
        crate::theme::apply(ctx, self.settings.light);
        egui::TopBottomPanel::top("top").show(ctx, |ui| {
            ui.horizontal(|ui| {
                let other = match self.settings.lang {
                    crate::i18n::Lang::En => (crate::i18n::Lang::Ar, crate::i18n::shape("العربية")),
                    crate::i18n::Lang::Ar => (crate::i18n::Lang::En, "English".to_string()),
                };
                if ui.button(other.1).clicked() {
                    self.settings.lang = other.0;
                    self.save_settings();
                }
                if self.token.is_some() {
                    if ui.button(self.t("Store", "المتجر")).clicked() {
                        self.page = Page::Store;
                        self.load_home(ctx);
                    }
                    if ui.button(self.t("Library", "المكتبة")).clicked() { self.open_library(ctx); }
                }
                if ui.button(self.t("Settings", "الإعدادات")).clicked() { self.page = Page::Settings; }
                if self.recorder.as_ref().is_some_and(|r| r.active.load(std::sync::atomic::Ordering::Relaxed)) {
                    ui.colored_label(egui::Color32::RED, self.t("● Recording game keys", "● يتم تسجيل أزرار اللعبة"));
                }
                ui.label(&self.message);
            });
        });
        if self.page == Page::Settings {
            egui::CentralPanel::default().show(ctx, |ui| self.settings_view(ui));
        } else if self.token.is_none() {
            egui::CentralPanel::default().show(ctx, |ui| self.auth_view(ui));
        } else if self.page == Page::Library {
            self.library_view(ctx);
        } else {
            egui::CentralPanel::default().show(ctx, |ui| self.store_view(ui));
        }
    }
}
