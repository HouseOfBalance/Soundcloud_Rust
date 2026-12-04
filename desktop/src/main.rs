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
use std::path::{Path, PathBuf};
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

fn append_crash_log(log_path: &Path, kind: &str, details: &str) {
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if let Some(parent) = log_path.parent() {
        if !parent.as_os_str().is_empty() {
            let _ = std::fs::create_dir_all(parent);
        }
    }
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path)
    {
        let _ = writeln!(file, "[{ts}] {kind}: {details}");
    }
}

fn report_fatal_startup_error(log_path: &Path, err: &str) {
    append_crash_log(log_path, "FATAL_STARTUP_ERROR", err);

    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};

        let body = format!(
            "MotlySCL could not initialize OpenGL graphics.\n\n\
             {err}\n\n\
             Tip: Install your GPU's OpenGL 2.0+ driver or place ANGLE (libEGL.dll + libGLESv2.dll) next to motly-scl.exe.\n\n\
             Logged to: {}",
            log_path.display()
        );
        let title_wide: Vec<u16> = "MotlySCL — Startup Error"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let body_wide: Vec<u16> = body.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            let _ = MessageBoxW(
                std::ptr::null_mut(),
                body_wide.as_ptr(),
                title_wide.as_ptr(),
                MB_OK | MB_ICONERROR,
            );
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        eprintln!(
            "MotlySCL fatal startup error: {err} (logged to {})",
            log_path.display()
        );
    }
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
        append_crash_log(
            &log_path,
            "PANIC",
            &format!("on thread '{tname}' at {loc}: {msg}"),
        );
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

    let explicit_low_spec = std::fs::read_to_string(&cfg_path)
        .ok()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
        .and_then(|val| val.get("low_spec").and_then(|v| v.as_bool()))
        .is_some();
    let mut cfg = config::AppConfig::load_from(&cfg_path);

    // Compact Tokio pools (1 MB thread stack reserves virtual address space with 0 extra
    // physical RSS on 64-bit while preventing STATUS_STACK_OVERFLOW inside OEM Windows audio
    // APO DLLs; up to 6 elastic blocking threads with 12 s keep-alive exit to 0 when idle).
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .max_blocking_threads(6)
        .thread_keep_alive(std::time::Duration::from_secs(12))
        .thread_stack_size(1024 * 1024)
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(err) => {
            let msg = format!("Failed to build Tokio runtime: {err}");
            report_fatal_startup_error(&log_path, &msg);
            return Err(msg);
        }
    };

    let demo_capture =
        cfg!(feature = "demo-capture") && std::env::var_os("MOTLY_DEMO_VIEW").is_some();
    let frameless_win = cfg.frameless_titlebar || demo_capture;

    let win_cfg = platform::NativeWindowConfig {
        title: "MotlySCL".to_string(),
        inner_size: [1180.0, 760.0],
        min_inner_size: [
            platform::runner::MIN_WINDOW_WIDTH,
            platform::runner::MIN_WINDOW_HEIGHT,
        ],
        decorations: !frameless_win,
        icon_rgba: load_window_icon(),
    };

    let rt_handle = rt.handle().clone();
    let window_hidden = Arc::new(AtomicBool::new(false));
    let hidden_flag = window_hidden.clone();
    let startup_log_path = log_path.clone();

    if let Err(err) = platform::run_native_app(
        win_cfg,
        window_hidden,
        Box::new(move |egui_ctx, window, wake_tray| {
            if !demo_capture
                && !explicit_low_spec
                && platform::runner::is_detected_potato_hardware()
            {
                cfg.low_spec = true;
            }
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
    ) {
        report_fatal_startup_error(&startup_log_path, &err);
        return Err(err);
    }
    Ok(())
}
