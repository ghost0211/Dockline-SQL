#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod db;
mod preferences;
mod profiles;
mod sql;
mod ui;

const APP_NAME: &str = "Dockline SQL";

fn main() -> eframe::Result {
    use eframe::egui::{ViewportBuilder, vec2};

    eframe::run_native(
        APP_NAME,
        eframe::NativeOptions {
            viewport: ViewportBuilder::default()
                .with_title(APP_NAME)
                .with_inner_size(vec2(1280.0, 820.0))
                .with_min_inner_size(vec2(875.0, 590.0))
                .with_decorations(!cfg!(windows)),
            ..Default::default()
        },
        Box::new(|creation| Ok(Box::new(ui::App::new(&creation.egui_ctx)))),
    )
}
