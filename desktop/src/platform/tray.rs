use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
#[cfg(target_os = "windows")]
use std::sync::Mutex;

use crossbeam_channel::Sender;

use crate::audio::headless::BgAction;
use crate::i18n::Language;

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    HideRequested,
    ShowRequested,
    PlayPause,
    Next,
    Previous,
    Quit,
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn tooltip_track_hash(track: Option<(&str, &str)>) -> Option<u64> {
    let (title, artist) = track?;
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in title.as_bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h ^= 0xff;
    h = h.wrapping_mul(0x0100_0000_01b3);
    for &b in artist.as_bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h ^= (title.len() as u64).rotate_left(16) ^ (artist.len() as u64);
    Some(h)
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn format_win_tooltip(track: Option<(&str, &str)>) -> String {
    match track {
        Some((title, artist)) if !artist.is_empty() => {
            let mut raw = String::with_capacity(14 + title.len() + artist.len());
            raw.push_str("MotlySCL — ");
            raw.push_str(title);
            raw.push_str(" (");
            raw.push_str(artist);
            raw.push(')');
            truncate_win_tooltip(&raw)
        }
        Some((title, _)) => {
            let mut raw = String::with_capacity(11 + title.len());
            raw.push_str("MotlySCL — ");
            raw.push_str(title);
            truncate_win_tooltip(&raw)
        }
        None => "MotlySCL".to_string(),
    }
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn truncate_win_tooltip(s: &str) -> String {
    // Windows NOTIFYICONDATAW.szTip ceiling is 127 UTF-16 code units.
    if s.len() <= 124 {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len().min(256));
    let mut units = 0usize;
    for ch in s.chars() {
        let u = ch.len_utf16();
        if units + u > 124 {
            out.push('…');
            break;
        }
        out.push(ch);
        units += u;
    }
    out
}

#[cfg(target_os = "windows")]
mod win {
    use super::*;
    use crate::i18n::tr;
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IsIconic, PostMessageW, SetForegroundWindow, ShowWindow, SW_HIDE, SW_RESTORE, SW_SHOW,
        WM_CLOSE,
    };

    const ICON_PNG: &[u8] = include_bytes!("../../assets/icon.png");

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    struct TrayStateKey {
        track_hash: Option<u64>,
        playing: bool,
        lang: Language,
    }

    pub struct TrayController {
        tray: TrayIcon,
        item_toggle: MenuItem,
        item_play: MenuItem,
        item_next: MenuItem,
        item_prev: MenuItem,
        item_quit: MenuItem,
        hwnd: isize,
        hidden: Arc<AtomicBool>,
        quit_flag: Arc<AtomicBool>,
        bg_tx: Arc<Mutex<Option<Sender<BgAction>>>>,
        last_state_key: Mutex<Option<TrayStateKey>>,
        last_tooltip: Mutex<String>,
        last_playing: AtomicBool,
        lang: Mutex<Language>,
    }

    impl TrayController {
        pub fn init(
            hwnd: Option<isize>,
            action_tx: Sender<TrayAction>,
            hidden: Arc<AtomicBool>,
            wake_tray: Arc<dyn Fn() + Send + Sync>,
        ) -> Option<Self> {
            let hwnd = hwnd?;
            let decoded = image::load_from_memory(ICON_PNG).ok()?;
            let resized = image::imageops::resize(
                &decoded.to_rgba8(),
                32,
                32,
                image::imageops::FilterType::Triangle,
            );
            let icon = Icon::from_rgba(resized.into_raw(), 32, 32).ok()?;

            let init_s = tr(Language::English);
            let menu = Menu::new();
            let item_toggle = MenuItem::new(init_s.tray_hide, true, None);
            let item_play = MenuItem::new(init_s.tray_play_pause, true, None);
            let item_next = MenuItem::new(init_s.tray_next, true, None);
            let item_prev = MenuItem::new(init_s.tray_prev, true, None);
            let item_quit = MenuItem::new(init_s.tray_quit, true, None);

            let id_toggle = item_toggle.id().clone();
            let id_play = item_play.id().clone();
            let id_next = item_next.id().clone();
            let id_prev = item_prev.id().clone();
            let id_quit = item_quit.id().clone();

            let _ = menu.append(&item_toggle);
            let _ = menu.append(&PredefinedMenuItem::separator());
            let _ = menu.append(&item_play);
            let _ = menu.append(&item_next);
            let _ = menu.append(&item_prev);
            let _ = menu.append(&PredefinedMenuItem::separator());
            let _ = menu.append(&item_quit);

            let tray = TrayIconBuilder::new()
                .with_menu(Box::new(menu))
                .with_tooltip("MotlySCL")
                .with_icon(icon)
                .with_menu_on_left_click(false)
                .build()
                .ok()?;

            let quit_flag = Arc::new(AtomicBool::new(false));
            let bg_tx: Arc<Mutex<Option<Sender<BgAction>>>> = Arc::new(Mutex::new(None));

            // Left click on tray icon: restores window cleanly if hidden via `wake_tray()`,
            // or requests hide-to-tray when visible.
            let hid_click = hidden.clone();
            let tx_click = action_tx.clone();
            let wake_click = wake_tray.clone();
            TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
                if let TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } = event
                {
                    if hid_click.load(Ordering::Acquire) {
                        show_hwnd(hwnd);
                        let _ = tx_click.send(TrayAction::ShowRequested);
                        wake_click();
                    } else {
                        let _ = tx_click.send(TrayAction::HideRequested);
                        wake_click();
                    }
                }
            }));

            let hid_menu = hidden.clone();
            let quit_menu = quit_flag.clone();
            let bg_menu = bg_tx.clone();
            let wake_menu = wake_tray;
            MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
                if event.id == id_toggle {
                    if hid_menu.load(Ordering::Acquire) {
                        show_hwnd(hwnd);
                        let _ = action_tx.send(TrayAction::ShowRequested);
                        wake_menu();
                    } else {
                        let _ = action_tx.send(TrayAction::HideRequested);
                        wake_menu();
                    }
                } else if event.id == id_play {
                    if hid_menu.load(Ordering::Acquire) {
                        if let Some(ref tx) = *bg_menu.lock().unwrap_or_else(|e| e.into_inner()) {
                            let _ = tx.send(BgAction::Toggle);
                        }
                    } else {
                        let _ = action_tx.send(TrayAction::PlayPause);
                        wake_menu();
                    }
                } else if event.id == id_next {
                    if hid_menu.load(Ordering::Acquire) {
                        if let Some(ref tx) = *bg_menu.lock().unwrap_or_else(|e| e.into_inner()) {
                            let _ = tx.send(BgAction::Next);
                        }
                    } else {
                        let _ = action_tx.send(TrayAction::Next);
                        wake_menu();
                    }
                } else if event.id == id_prev {
                    if hid_menu.load(Ordering::Acquire) {
                        if let Some(ref tx) = *bg_menu.lock().unwrap_or_else(|e| e.into_inner()) {
                            let _ = tx.send(BgAction::Previous);
                        }
                    } else {
                        let _ = action_tx.send(TrayAction::Previous);
                        wake_menu();
                    }
                } else if event.id == id_quit {
                    quit_menu.store(true, Ordering::Release);
                    let _ = action_tx.send(TrayAction::Quit);
                    hid_menu.store(false, Ordering::Release);
                    unsafe {
                        ShowWindow(hwnd as HWND, SW_SHOW);
                        PostMessageW(hwnd as HWND, WM_CLOSE, 0, 0);
                    }
                    wake_menu();
                }
            }));

            Some(Self {
                tray,
                item_toggle,
                item_play,
                item_next,
                item_prev,
                item_quit,
                hwnd,
                hidden,
                quit_flag,
                bg_tx,
                last_state_key: Mutex::new(Some(TrayStateKey {
                    track_hash: None,
                    playing: false,
                    lang: Language::English,
                })),
                last_tooltip: Mutex::new("MotlySCL".to_string()),
                last_playing: AtomicBool::new(false),
                lang: Mutex::new(Language::English),
            })
        }

        pub fn attach_headless_tx(&self, tx: Sender<BgAction>) {
            *self.bg_tx.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
        }

        pub fn set_language(&self, lang: Language) {
            *self.lang.lock().unwrap_or_else(|e| e.into_inner()) = lang;
            if let Some(ref mut key) = *self.last_state_key.lock().unwrap_or_else(|e| e.into_inner())
            {
                key.lang = lang;
            }
            let s = tr(lang);
            let is_hidden = self.hidden.load(Ordering::Acquire);
            self.item_toggle
                .set_text(if is_hidden { s.tray_show } else { s.tray_hide });
            let playing = self.last_playing.load(Ordering::Relaxed);
            self.item_play
                .set_text(if playing { s.tray_pause } else { s.tray_play });
            self.item_next.set_text(s.tray_next);
            self.item_prev.set_text(s.tray_prev);
            self.item_quit.set_text(s.tray_quit);
        }

        /// Hides the window cleanly WITHOUT calling `SetProcessWorkingSetSize(-1, -1)`
        /// (which previously evicted resident pages to 2.9 MB and caused constant page-fault CPU churn).
        pub fn hide_now(&self) {
            self.hidden.store(true, Ordering::Release);
            let lang = *self.lang.lock().unwrap_or_else(|e| e.into_inner());
            self.item_toggle.set_text(tr(lang).tray_show);
            unsafe {
                ShowWindow(self.hwnd as HWND, SW_HIDE);
            }
        }

        pub fn mark_shown(&self) {
            let lang = *self.lang.lock().unwrap_or_else(|e| e.into_inner());
            self.item_toggle.set_text(tr(lang).tray_hide);
        }

        pub fn quit_requested(&self) -> bool {
            self.quit_flag.load(Ordering::Acquire)
        }

        pub fn update_now_playing(&self, track: Option<(&str, &str)>, playing: bool) {
            let track_hash = tooltip_track_hash(track);
            let lang = *self.lang.lock().unwrap_or_else(|e| e.into_inner());
            let next_key = TrayStateKey {
                track_hash,
                playing,
                lang,
            };

            let prev_key = {
                let mut state_guard = self
                    .last_state_key
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if *state_guard == Some(next_key) {
                    return;
                }
                state_guard.replace(next_key)
            };

            self.last_playing.store(playing, Ordering::Relaxed);
            if prev_key.map(|k| (k.playing, k.lang)) != Some((playing, lang)) {
                let s = tr(lang);
                self.item_play
                    .set_text(if playing { s.tray_pause } else { s.tray_play });
            }

            if prev_key.map(|k| k.track_hash) != Some(track_hash) {
                let next_tip = format_win_tooltip(track);
                let mut guard = self.last_tooltip.lock().unwrap_or_else(|e| e.into_inner());
                if *guard != next_tip {
                    *guard = next_tip.clone();
                    let _ = self.tray.set_tooltip(Some(next_tip));
                }
            }
        }
    }

    fn show_hwnd(hwnd: isize) {
        unsafe {
            let cmd = if IsIconic(hwnd as HWND) != 0 {
                SW_RESTORE
            } else {
                SW_SHOW
            };
            ShowWindow(hwnd as HWND, cmd);
            SetForegroundWindow(hwnd as HWND);
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod stub {
    use super::*;

    pub struct TrayController {
        hidden: Arc<AtomicBool>,
        quit_flag: Arc<AtomicBool>,
    }

    impl TrayController {
        pub fn init(
            _hwnd: Option<isize>,
            _action_tx: Sender<TrayAction>,
            hidden: Arc<AtomicBool>,
            _repaint: Arc<dyn Fn() + Send + Sync>,
        ) -> Option<Self> {
            Some(Self {
                hidden,
                quit_flag: Arc::new(AtomicBool::new(false)),
            })
        }

        pub fn attach_headless_tx(&self, _tx: Sender<BgAction>) {}

        pub fn set_language(&self, _lang: Language) {}

        pub fn hide_now(&self) {
            self.hidden.store(true, Ordering::Release);
        }

        pub fn mark_shown(&self) {}

        pub fn quit_requested(&self) -> bool {
            self.quit_flag.load(Ordering::Acquire)
        }

        pub fn update_now_playing(&self, _track: Option<(&str, &str)>, _playing: bool) {}
    }
}

#[cfg(not(target_os = "windows"))]
pub use stub::TrayController;
#[cfg(target_os = "windows")]
pub use win::TrayController;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tooltip_state_hash_distinguishes_tracks_without_allocating() {
        assert_eq!(tooltip_track_hash(None), None);
        let a = tooltip_track_hash(Some(("Midnight City", "M83")));
        let b = tooltip_track_hash(Some(("Midnight City", "Other Artist")));
        let c = tooltip_track_hash(Some(("Midnight", "CityM83")));
        assert!(a.is_some());
        assert_ne!(a, b);
        assert_ne!(a, c);
    }

    #[test]
    fn format_win_tooltip_respects_127_utf16_unit_ceiling() {
        assert_eq!(format_win_tooltip(None), "MotlySCL");
        assert_eq!(
            format_win_tooltip(Some(("Sunset", "Tycho"))),
            "MotlySCL — Sunset (Tycho)"
        );
        let long_title = "🎵".repeat(90); // 180 UTF-16 code units (surrogate pairs)
        let tip = format_win_tooltip(Some((&long_title, "Artist")));
        assert!(tip.encode_utf16().count() <= 126);
        assert!(tip.ends_with('…'));
    }
}
