#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod ai;
mod backup;
mod data_tools;
mod db;
mod dev_tools;
mod excel;
mod explain;
mod import;
mod preferences;
mod profiles;
mod scheduler;
mod schema_diff;
mod session_store;
mod snippets;
mod sql;
mod ssh;
mod ui;
mod updater;

const APP_NAME: &str = "Dockline SQL";
pub(crate) const APP_ICON_RGBA: &[u8] = include_bytes!("../assets/icon-64.rgba");

fn main() -> eframe::Result {
    // Ephemeral OpenSSH SSH_ASKPASS responder: prints secret to OpenSSH's pipe without temp files.
    if std::env::var_os("DOCKLINE_SSH_ASKPASS_MODE").is_some() {
        use std::io::Write;
        if let Ok(secret) = std::env::var("DOCKLINE_SSH_ASKPASS_SECRET") {
            let mut stdout = std::io::stdout().lock();
            let _ = writeln!(stdout, "{secret}");
            let _ = stdout.flush();
        }
        std::process::exit(0);
    }

    use eframe::egui::{IconData, ViewportBuilder, pos2, vec2};
    use std::{path::PathBuf, sync::Arc};

    let startup_files: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let saved = session_store::load();
    let mut width = saved.window_width.unwrap_or(1280.0).clamp(720.0, 3840.0);
    let mut height = saved.window_height.unwrap_or(820.0).clamp(480.0, 2160.0);

    #[cfg(windows)]
    let screen_bounds: Option<(f32, f32)> = {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN,
        };
        let sx = unsafe { GetSystemMetrics(SM_CXSCREEN) };
        let sy = unsafe { GetSystemMetrics(SM_CYSCREEN) };
        (sx > 0 && sy > 0).then_some((sx as f32, sy as f32))
    };
    #[cfg(not(windows))]
    let screen_bounds: Option<(f32, f32)> = None;

    if let Some((sw, sh)) = screen_bounds {
        width = width.min((sw - 40.0).max(720.0));
        height = height.min((sh - 60.0).max(480.0));
    }

    let mut viewport = ViewportBuilder::default()
        .with_title(APP_NAME)
        .with_icon(Arc::new(IconData {
            rgba: APP_ICON_RGBA.to_vec(),
            width: 64,
            height: 64,
        }))
        .with_inner_size(vec2(width, height))
        .with_min_inner_size(vec2(720.0, 480.0))
        .with_drag_and_drop(true)
        .with_decorations(!cfg!(windows));

    if let (Some(x), Some(y)) = (saved.window_x, saved.window_y)
        && x.is_finite()
        && y.is_finite()
        && x >= -8.0
        && y >= -8.0
        && screen_bounds.is_none_or(|(sw, sh)| x < sw - 120.0 && y < sh - 80.0)
    {
        viewport = viewport.with_position(pos2(x, y));
    }

    eframe::run_native(
        APP_NAME,
        eframe::NativeOptions {
            viewport,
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
