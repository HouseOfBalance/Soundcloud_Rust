#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod api;
mod artwork;
mod audio;
mod config;
mod i18n;
mod models;
mod platform;
mod ui;
// [library] Session restore, history, playlist editing glue, offline pinning.
mod library;

use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

const APP_ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");

fn load_window_icon() -> Option<(Vec<u8>, u32, u32)> {
    let rgba =
        image::load_from_memory_with_format(APP_ICON_PNG, image::ImageFormat::Png)
            .ok()?
            .into_rgba8();
    if rgba.dimensions() == (64, 64) {
        return Some((rgba.into_raw(), 64, 64));
    }
    let small = image::imageops::resize(&rgba, 64, 64, image::imageops::FilterType::Triangle);
    Some((small.into_raw(), 64, 64))
}

fn install_panic_logger(log_path: PathBuf) {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let tname = thread.name().unwrap_or("unnamed");
        let loc = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown".to_string());
        let msg = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "non-string panic payload".to_string()
        };
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        if let Some(parent) = log_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
        {
            let _ = writeln!(file, "[{ts}] PANIC on thread '{tname}' at {loc}: {msg}");
        }
        prev(info);
    }));
}

fn main() -> Result<(), String> {
    let (cfg_path, cache_dir) = config::resolve_app_paths();
    let log_path = cfg_path
        .parent()
        .map(|p| p.join("crash.log"))
        .unwrap_or_else(|| PathBuf::from("crash.log"));
    install_panic_logger(log_path.clone());

    let cfg = config::AppConfig::load_from(&cfg_path);

    // Compact Tokio pools (512 KB thread stack saves ~8 MB virtual/RSS overhead;
    // up to 6 elastic blocking threads with 12 s keep-alive exit to 0 when idle while
    // preventing artwork/probe/crossfade scans from starving play_track or seek_async).
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .max_blocking_threads(6)
        .thread_keep_alive(std::time::Duration::from_secs(12))
        .thread_stack_size(512 * 1024)
        .enable_all()
        .build()
        .expect("failed to build Tokio runtime");

    let frameless_win = cfg.frameless_titlebar
        || (cfg!(feature = "demo-capture") && std::env::var_os("MOTLY_DEMO_VIEW").is_some());

    let win_cfg = platform::NativeWindowConfig {
        title: "MotlySCL".to_string(),
        inner_size: [1180.0, 760.0],
        min_inner_size: [860.0, 540.0],
        decorations: !frameless_win,
        icon_rgba: load_window_icon(),
    };

    let rt_handle = rt.handle().clone();
    let window_hidden = Arc::new(AtomicBool::new(false));
    let hidden_flag = window_hidden.clone();

    platform::run_native_app(
        win_cfg,
        window_hidden,
        Box::new(move |egui_ctx, window, wake_tray| {
            Box::new(ui::MotlyApp::new(
                egui_ctx,
                window,
                hidden_flag,
                wake_tray,
                rt_handle,
                cfg_path,
                cache_dir,
                log_path,
                cfg,
            ))
        }),
    )
}
