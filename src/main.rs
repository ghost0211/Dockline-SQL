#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod ai;
mod db;
mod excel;
mod import;
mod preferences;
mod profiles;
mod session_store;
mod sql;
mod ssh;
mod ui;
mod updater;

const APP_NAME: &str = "Dockline SQL";
pub(crate) const APP_ICON_RGBA: &[u8] = include_bytes!("../assets/icon-64.rgba");

fn main() -> eframe::Result {
    use eframe::egui::{IconData, ViewportBuilder, vec2};
    use std::{path::PathBuf, sync::Arc};

    let startup_files: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let saved = session_store::load();
    let width = saved.window_width.unwrap_or(1280.0).clamp(900.0, 3840.0);
    let height = saved.window_height.unwrap_or(820.0).clamp(620.0, 2160.0);

    eframe::run_native(
        APP_NAME,
        eframe::NativeOptions {
            viewport: ViewportBuilder::default()
                .with_title(APP_NAME)
                .with_icon(Arc::new(IconData {
                    rgba: APP_ICON_RGBA.to_vec(),
                    width: 64,
                    height: 64,
                }))
                .with_inner_size(vec2(width, height))
                .with_min_inner_size(vec2(875.0, 590.0))
                .with_decorations(!cfg!(windows)),
            ..Default::default()
        },
        Box::new(move |creation| {
            Ok(Box::new(ui::App::new_with_files(
                &creation.egui_ctx,
                startup_files,
            )))
        }),
    )
}
