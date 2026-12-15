// no console window next to the app on Windows (release builds)
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
use eframe::egui;
mod api;
mod app;
mod audio;
mod badge;
mod call;
mod config;
mod emoji;
#[cfg(target_os = "macos")]
mod macos;
mod markdown;
mod session;
mod sound;
mod sso;
mod theme;
mod update;

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    // an update asks a new program this before putting it in place
    if args.iter().any(|a| a == "--version") {
        println!("Chattercraft {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let _ = update::exe(); // its path, before an update can replace the file
    // started by the browser with the single sign-on callback: hand it to the running app
    if let Some(link) = args.iter().find(|a| a.starts_with(sso::CALLBACK)) {
        if let Err(e) = sso::forward(link) {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return Ok(());
    }
    if args.iter().any(|a| a == update::AFTER) {
        // the old one leaves its call and lets go of the sign-in link first
        std::thread::sleep(std::time::Duration::from_secs(2));
    }
    update::clean_up();
    let screenshot = args.iter().position(|a| a == "--screenshot").and_then(|i| args.get(i + 1)).cloned();
    let cfg = config::Config::load();

    let mut viewport = egui::ViewportBuilder::default()
        .with_title(app::APP_NAME)
        .with_app_id("chattercraft")
        .with_icon(std::sync::Arc::new(eframe::icon_data::from_png_bytes(app::LOGO_PNG).expect("bundled logo")))
        .with_inner_size([1280.0, 800.0])
        .with_min_inner_size([640.0, 420.0]);
    if screenshot.is_some() {
        viewport = viewport.with_active(false);
        #[cfg(target_os = "windows")]
        {
            viewport = viewport.with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
    } else if cfg.start_in_fullscreen {
        viewport = viewport.with_fullscreen(true);
    }
    #[allow(unused_mut)]
    let mut options = eframe::NativeOptions { viewport, ..Default::default() };
    #[cfg(target_os = "macos")]
    if screenshot.is_some() {
        options.event_loop_builder = Some(Box::new(|b| {
            use winit::platform::macos::EventLoopBuilderExtMacOS;
            b.with_activate_ignoring_other_apps(false);
        }));
    }
    eframe::run_native(
        app::APP_NAME,
        options,
        Box::new(move |cc| Ok(Box::new(app::App::new(cc, cfg, screenshot)))),
    )
}
