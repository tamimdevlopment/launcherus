#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod api;
mod games;
mod i18n;
mod settings;
mod telemetry;
mod ui;
mod updater;
mod theme;
mod winjob;

use eframe::egui;

fn setup(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "dejavu".into(),
        egui::FontData::from_static(include_bytes!("../assets/DejaVuSans.ttf")),
    );
    for list in fonts.families.values_mut() {
        list.push("dejavu".into());
    }
    ctx.set_fonts(fonts);
    egui_extras::install_image_loaders(ctx);
}

/// Shows a native dialog (stderr alone is invisible to a double-clicked GUI app) and exits.
/// This build only supports Windows and Linux/X11: the bounded, permission-free key-state
/// query it relies on for telemetry (see src/telemetry.rs) has no equivalent on macOS or
/// Wayland without a system-wide input hook, which this project will not implement.
fn unsupported_platform(message: &str) -> ! {
    rfd::MessageDialog::new()
        .set_title("Launcherus")
        .set_description(message)
        .set_level(rfd::MessageLevel::Error)
        .show();
    std::process::exit(1);
}

fn main() -> eframe::Result {
    #[cfg(target_os = "macos")]
    unsupported_platform("Launcherus does not support macOS in this build. Supported platforms: Windows and Linux (X11 session).");
    #[cfg(target_os = "linux")]
    {
        let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some()
            || std::env::var("XDG_SESSION_TYPE").is_ok_and(|v| v.eq_ignore_ascii_case("wayland"));
        if wayland {
            unsupported_platform("Launcherus does not support Wayland sessions in this build. Please log in to an X11 (Xorg) session and try again.");
        }
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    unsupported_platform("Launcherus only supports Windows and Linux (X11) in this build.");

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1100.0, 700.0]),
        ..Default::default()
    };
    eframe::run_native("Launcherus", options, Box::new(|cc| {
        setup(&cc.egui_ctx);
        Ok(Box::new(ui::App::new(&cc.egui_ctx)))
    }))
}
