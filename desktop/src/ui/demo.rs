//! Offline demo state injector compiled ONLY with `--features demo-capture` so we can
//! capture real OpenGL framebuffer screenshots of MotlySCL v1.4.0 and inspect every pixel.

use egui::{Color32, ColorImage};

use crate::artwork::{ArtworkCache, ArtworkPalette};
use crate::models::{NavTab, Playlist, SettingsTab, StreamQuality, Track, User};

fn synth_cover(size: usize, c1: [f32; 3], c2: [f32; 3], c3: [f32; 3], seed: f32) -> ColorImage {
    let mut pixels = Vec::with_capacity(size * size);
    for y in 0..size {
        for x in 0..size {
            let u = x as f32 / (size - 1) as f32;
            let v = y as f32 / (size - 1) as f32;
            let g1 = (1.0 - (((u - 0.25).powi(2) + (v - 0.25).powi(2)).sqrt() / 0.95).min(1.0)).powi(2);
            let g2 = (1.0 - (((u - 0.78).powi(2) + (v - 0.76).powi(2)).sqrt() / 0.92).min(1.0)).powi(2);
            let wave = (((u * 4.2 + v * 3.1 + seed).sin() * 0.5 + 0.5) * 0.28).clamp(0.0, 1.0);
            let dist = ((u - 0.5).powi(2) + (v - 0.5).powi(2)).sqrt();
            let ring = (1.0 - ((dist - 0.28).abs() / 0.045).min(1.0)).powi(2) * 0.30;
            let r = (c1[0] * (1.0 - u * 0.45) + c2[0] * g1 + c3[0] * (g2 + wave) + 255.0 * ring).clamp(0.0, 255.0) as u8;
            let g = (c1[1] * (1.0 - v * 0.40) + c2[1] * g1 + c3[1] * (g2 + wave) + 230.0 * ring).clamp(0.0, 255.0) as u8;
            let b = (c1[2] * (1.0 - u * 0.35) + c2[2] * g1 + c3[2] * (g2 + wave) + 210.0 * ring).clamp(0.0, 255.0) as u8;
            pixels.push(Color32::from_rgb(r, g, b));
        }
    }
    ColorImage::new([size, size], pixels)
}

pub struct DemoBundle {
    pub user: User,
    pub tracks: Vec<Track>,
    pub playlists: Vec<Playlist>,
    pub active_tab: NavTab,
    pub settings_tab: SettingsTab,
    pub now_playing_open: bool,
    pub profile: Option<crate::models::UserProfile>,
    pub quality: StreamQuality,
    pub eq_enabled: bool,
    pub eq_gains: [f32; 10],
    pub output_devices: Vec<String>,
    pub cache_bytes: u64,
    pub cache_tracks: usize,
}

pub fn build_demo(ctx: &egui::Context, artwork: &mut ArtworkCache) -> Option<DemoBundle> {
    let view = std::env::var("MOTLY_DEMO_VIEW").ok()?;

    let palettes = [
        ("https://demo.local/art-1-t500x500.jpg", [28.0, 16.0, 42.0], [255.0, 92.0, 24.0], [116.0, 56.0, 224.0], Color32::from_rgb(255, 96, 36)),
        ("https://demo.local/art-2-t500x500.jpg", [14.0, 28.0, 46.0], [42.0, 194.0, 244.0], [92.0, 82.0, 232.0], Color32::from_rgb(56, 189, 248)),
        ("https://demo.local/art-3-t500x500.jpg", [38.0, 14.0, 24.0], [244.0, 63.0, 94.0], [251.0, 146.0, 60.0], Color32::from_rgb(244, 63, 94)),
        ("https://demo.local/art-4-t500x500.jpg", [12.0, 34.0, 28.0], [16.0, 185.0, 129.0], [56.0, 189.0, 248.0], Color32::from_rgb(52, 211, 153)),
        ("https://demo.local/art-5-t500x500.jpg", [28.0, 18.0, 48.0], [168.0, 85.0, 247.0], [236.0, 72.0, 153.0], Color32::from_rgb(168, 85, 247)),
        ("https://demo.local/art-6-t500x500.jpg", [42.0, 26.0, 14.0], [245.0, 158.0, 11.0], [239.0, 68.0, 68.0], Color32::from_rgb(245, 158, 11)),
        ("https://demo.local/art-7-t500x500.jpg", [16.0, 20.0, 38.0], [99.0, 102.0, 241.0], [14.0, 165.0, 233.0], Color32::from_rgb(99, 102, 241)),
    ];

    for (idx, (url, c1, c2, c3, accent)) in palettes.iter().enumerate() {
        let thumb = synth_cover(96, *c1, *c2, *c3, idx as f32 * 1.1);
        let hero = if idx == 0 {
            Some(synth_cover(320, *c1, *c2, *c3, 0.0))
        } else {
            None
        };
        let palette = ArtworkPalette {
            dominant: Color32::from_rgb(c2[0] as u8, c2[1] as u8, c2[2] as u8),
            secondary: Color32::from_rgb(c3[0] as u8, c3[1] as u8, c3[2] as u8),
            tertiary: Color32::from_rgb(
                (c1[0] * 1.8 + 40.0).min(255.0) as u8,
                (c2[1] * 0.7 + 40.0).min(255.0) as u8,
                (c3[2] * 0.9 + 30.0).min(255.0) as u8,
            ),
        };
        artwork.insert_demo_cover(ctx, url, thumb, hero, palette, *accent);
    }

    let make = |id: u64, title: &str, artist: &str, dur_s: u64, art_idx: usize, go: bool, liked: bool| Track {
        id,
        urn: format!("soundcloud:tracks:{id}"),
        title: title.to_string(),
        artist: artist.to_string(),
        artist_id: Some(900 + art_idx as u64),
        artist_urn: Some(format!("soundcloud:users:{}", 900 + art_idx as u64)),
        artist_avatar_url: Some(palettes[(art_idx + 1) % palettes.len()].0.to_string()),
        duration_ms: dur_s * 1000,
        artwork_url: Some(palettes[art_idx % palettes.len()].0.to_string()),
        permalink_url: Some(format!("https://soundcloud.com/motlyscl/track-{id}")),
        track_authorization: None,
        is_go_plus: go,
        liked,
    };

    let tracks = vec![
        make(101, "Midnight Echoes (Extended Mix)", "Kaelen & Solis", 222, 0, true, true),
        make(102, "Gỡ choáng cá đầu — Nhạc hay không ồn", "DJ Lâm Việt", 285, 1, false, true),
        make(103, "Neon Horizon (Go+ Master)", "Vespera", 258, 2, true, true),
        make(104, "Velvet Pulse (Late Night Edit)", "Auralis", 196, 3, true, true),
        make(105, "Solar Drift — Deep Ambient Session", "Nordic Waves", 314, 4, false, true),
        make(106, "Afterglow (Analog Tape Dub)", "Miroslav", 241, 5, true, false),
        make(107, "Cloudline 256 (Club Rework)", "Sora Takahashi", 209, 6, true, true),
    ];

    let playlists = vec![
        Playlist {
            id: 1,
            title: "Late Night Synth".into(),
            creator: "Motlysuana".into(),
            creator_id: Some(777),
            is_album: false,
            artwork_url: Some(palettes[0].0.to_string()),
            track_count: 42,
            tracks: tracks.clone(),
        },
        Playlist {
            id: 2,
            title: "Deep Focus Coding".into(),
            creator: "Motlysuana".into(),
            creator_id: Some(777),
            is_album: true,
            artwork_url: Some(palettes[1].0.to_string()),
            track_count: 28,
            tracks: tracks.clone(),
        },
        Playlist {
            id: 3,
            title: "Electronic Go+ HQ".into(),
            creator: "Motlysuana".into(),
            creator_id: Some(777),
            is_album: false,
            artwork_url: Some(palettes[4].0.to_string()),
            track_count: 65,
            tracks: tracks.clone(),
        },
    ];

    let profile = (view == "profile").then(|| crate::models::UserProfile {
        id: 900,
        urn: "soundcloud:users:900".to_string(),
        username: "kaelen-solis".to_string(),
        full_name: "Kaelen & Solis".to_string(),
        description: Some(
            "Analog tape sessions, melodic dubs, and 256kbps AAC masters for late-night listening."
                .to_string(),
        ),
        city: Some("Berlin".to_string()),
        country_code: Some("DE".to_string()),
        avatar_url: Some(palettes[0].0.to_string()),
        banner_url: Some(palettes[1].0.to_string()),
        permalink_url: Some("https://soundcloud.com/kaelen-solis".to_string()),
        followers_count: 184_200,
        followings_count: 42,
        track_count: 47,
        playlist_count: 8,
        likes_count: 312,
        verified: true,
        is_following: true,
    });

    let (active_tab, settings_tab, now_playing_open) = match view.as_str() {
        "nowplaying" => (NavTab::Likes, SettingsTab::Audio, true),
        "equalizer" => (NavTab::Settings, SettingsTab::Equalizer, false),
        "settings" => (NavTab::Settings, SettingsTab::Audio, false),
        "profile" => (NavTab::Search, SettingsTab::Audio, false),
        _ => (NavTab::Likes, SettingsTab::Audio, false),
    };

    Some(DemoBundle {
        user: User {
            id: 777,
            urn: Some("soundcloud:users:777".to_string()),
            username: "Motlysuana".to_string(),
            avatar_url: None,
            permalink_url: Some("https://soundcloud.com/motlysuana".to_string()),
            subscription_plan: Some("SoundCloud Go+".to_string()),
            is_go_plus: true,
        },
        tracks,
        playlists,
        active_tab,
        settings_tab,
        now_playing_open,
        profile,
        quality: StreamQuality::Hq256,
        eq_enabled: true,
        eq_gains: [5.0, 4.0, 1.0, 0.0, -2.0, 0.0, 1.5, 2.5, 4.0, 5.0],
        output_devices: vec![
            "Speakers (Realtek High Definition Audio)".to_string(),
            "Headphones (Sony WH-1000XM5 Stereo)".to_string(),
            "USB DAC (Topping DX3 Pro+)".to_string(),
        ],
        cache_bytes: 148_500_000,
        cache_tracks: 29,
    })
}
