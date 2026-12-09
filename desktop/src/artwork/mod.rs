use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender};
use egui::{Color32, ColorImage, Context, TextureHandle, TextureOptions};
use image::imageops::FilterType;
use image::{ImageReader, Limits};
use tokio::sync::Semaphore;

use crate::api::catalog::compact_artwork_url;

pub const ARTWORK_LRU_CAPACITY: usize = 28;
const THUMB_SIZE_PX: u32 = 96;
const LOW_SPEC_THUMB_SIZE_PX: u32 = 72;
pub const HERO_SIZE_PX: u32 = 500;
const MAX_CONCURRENT_DOWNLOADS: usize = 3;
const MAX_FAILED_CACHE: usize = 96;
const FAILED_RETRY_TTL: Duration = Duration::from_secs(30);
const ARTWORK_FETCH_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_ARTWORK_DOWNLOAD_BYTES: usize = 8 * 1024 * 1024;
const MAX_IMAGE_DECODE_DIM: u32 = 4096;
const MAX_IMAGE_DECODE_ALLOC_BYTES: u64 = 32 * 1024 * 1024;
const MAX_ACCENT_CACHE: usize = 160;
const MAX_PALETTE_CACHE: usize = 160;

/// Three perceptually distinct cover-art colors extracted via k-means (ported from `soundcloud_mod`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArtworkPalette {
    pub dominant: Color32,
    pub secondary: Color32,
    pub tertiary: Color32,
}

impl ArtworkPalette {
    /// Rich SoundCloud ember + indigo + rose idle mesh palette shown when no track cover is loaded.
    pub const fn idle() -> Self {
        Self {
            dominant: Color32::from_rgb(255, 95, 22),
            secondary: Color32::from_rgb(99, 102, 241),
            tertiary: Color32::from_rgb(236, 72, 153),
        }
    }
}

struct LoadedArtwork {
    url: String,
    is_hero: bool,
    epoch: u64,
    image: Option<ColorImage>,
    accent: Option<Color32>,
    palette: Option<ArtworkPalette>,
}

/// Asynchronous cover-art loader backed by a strict 28-entry LRU texture cache
/// (`96×96` RGBA ≈ 1.03 MB total, `72×72` in Low-Spec) plus one active HD hero texture
/// and bounded 160-entry LRU color/palette caches for the moving Liquid Glass backdrop.
pub struct ArtworkCache {
    textures: lru::LruCache<String, TextureHandle>,
    thumb_size: u32,
    accents: lru::LruCache<String, Color32>,
    palettes: lru::LruCache<String, ArtworkPalette>,
    hero: Option<(String, TextureHandle)>,
    hero_inflight: Option<String>,
    inflight: HashSet<String>,
    failed: HashMap<String, Instant>,
    tx: Sender<LoadedArtwork>,
    rx: Receiver<LoadedArtwork>,
    http: reqwest::Client,
    sem: Arc<Semaphore>,
    rt: tokio::runtime::Handle,
    window_hidden: Arc<AtomicBool>,
    epoch: Arc<AtomicU64>,
}

impl ArtworkCache {
    pub fn set_low_spec(&mut self, low_spec: bool) {
        let size = if low_spec {
            LOW_SPEC_THUMB_SIZE_PX
        } else {
            THUMB_SIZE_PX
        };
        if self.thumb_size != size {
            self.thumb_size = size;
            self.release_gpu_textures();
        }
    }

    pub fn new(
        rt: tokio::runtime::Handle,
        shared_http: reqwest::Client,
        window_hidden: Arc<AtomicBool>,
    ) -> Self {
        let (tx, rx) = crossbeam_channel::unbounded();
        Self {
            textures: lru::LruCache::new(NonZeroUsize::new(ARTWORK_LRU_CAPACITY).unwrap()),
            thumb_size: THUMB_SIZE_PX,
            accents: lru::LruCache::new(NonZeroUsize::new(MAX_ACCENT_CACHE).unwrap()),
            palettes: lru::LruCache::new(NonZeroUsize::new(MAX_PALETTE_CACHE).unwrap()),
            hero: None,
            hero_inflight: None,
            inflight: HashSet::new(),
            failed: HashMap::new(),
            tx,
            rx,
            http: shared_http,
            sem: Arc::new(Semaphore::new(MAX_CONCURRENT_DOWNLOADS)),
            rt,
            window_hidden,
            epoch: Arc::new(AtomicU64::new(0)),
        }
    }

    /// Drops all decoded thumbnail & hero GPU textures AND drains any queued `ColorImage`s
    /// when hiding to System Tray, bumping `epoch` so in-flight decodes abort instead of
    /// accumulating 1 MB `ColorImage` buffers in RAM while hidden.
    /// Lightweight 12-byte palettes & accents stay in their 160-entry LRUs for instant restore.
    pub fn release_gpu_textures(&mut self) {
        self.epoch.fetch_add(1, Ordering::AcqRel);
        self.textures.clear();
        self.hero = None;
        self.hero_inflight = None;
        self.inflight.clear();
        self.failed.clear();
        while self.rx.try_recv().is_ok() {}
    }

    fn record_failure(&mut self, url: String) {
        if self.failed.len() >= MAX_FAILED_CACHE {
            self.failed.retain(|_, ts| ts.elapsed() < FAILED_RETRY_TTL);
            if self.failed.len() >= MAX_FAILED_CACHE {
                self.failed.clear();
            }
        }
        self.failed.insert(url, Instant::now());
    }

    fn is_recently_failed(&mut self, url: &str) -> bool {
        if let Some(&ts) = self.failed.get(url) {
            if ts.elapsed() < FAILED_RETRY_TTL {
                return true;
            }
            self.failed.remove(url);
        }
        false
    }

    /// Uploads newly decoded images onto GPU textures; evicted LRU entries drop immediately.
    pub fn drain_ready(&mut self, ctx: &Context) {
        let cur_epoch = self.epoch.load(Ordering::Acquire);
        while let Ok(item) = self.rx.try_recv() {
            if item.epoch != cur_epoch {
                continue;
            }
            if item.is_hero {
                let still_wanted = self.hero_inflight.as_deref() == Some(item.url.as_str());
                if still_wanted {
                    self.hero_inflight = None;
                }
                if let Some(color_img) = item.image {
                    self.failed.remove(&item.url);
                    self.record_color_meta(&item.url, item.accent, item.palette);
                    if still_wanted {
                        let handle = ctx.load_texture(
                            format!("hero:{}", item.url),
                            color_img,
                            TextureOptions::LINEAR,
                        );
                        self.hero = Some((item.url, handle));
                    }
                } else {
                    self.record_failure(item.url);
                }
                continue;
            }

            self.inflight.remove(&item.url);
            if let Some(color_img) = item.image {
                self.failed.remove(&item.url);
                let handle = ctx.load_texture(&item.url, color_img, TextureOptions::LINEAR);
                self.textures.put(item.url.clone(), handle);
                self.record_color_meta(&item.url, item.accent, item.palette);
            } else {
                self.record_failure(item.url);
            }
        }
    }

    fn record_color_meta(
        &mut self,
        url: &str,
        accent: Option<Color32>,
        palette: Option<ArtworkPalette>,
    ) {
        if let Some(acc) = accent {
            self.accents.put(url.to_string(), acc);
        }
        if let Some(pal) = palette {
            self.palettes.put(url.to_string(), pal);
        }
    }

    /// Returns a cached thumbnail (promoting it in the LRU) or schedules async download.
    pub fn get_or_request(&mut self, ctx: &Context, raw_url: &str) -> Option<&TextureHandle> {
        let url = compact_artwork_url(Some(raw_url))?;
        if self.textures.contains(&url) {
            return self.textures.get(&url);
        }
        if self.is_recently_failed(&url) || self.inflight.contains(&url) {
            return None;
        }

        self.inflight.insert(url.clone());
        self.spawn_fetch(ctx.clone(), url, self.thumb_size, false);
        None
    }

    /// Evicts any cached HD (`-t500x500`) hero texture that does not belong to `active_raw_url`,
    /// guaranteeing at most 1 HD texture lives in RAM/VRAM (and 0 when idle).
    pub fn sync_active_hero(&mut self, active_raw_url: Option<&str>) {
        let wanted = active_raw_url
            .map(hero_artwork_url)
            .filter(|u| !u.is_empty());
        if self
            .hero
            .as_ref()
            .is_some_and(|(u, _)| Some(u.as_str()) != wanted.as_deref())
        {
            self.hero = None;
        }
        if wanted.is_none() {
            self.hero_inflight = None;
        }
    }

    /// Returns a crisp `500×500` HD texture for the active Now Playing track (evicting any
    /// previous track's HD texture immediately), falling back to the `200px` thumbnail while
    /// loading or on HTTP 404.
    pub fn get_or_request_hero(&mut self, ctx: &Context, raw_url: &str) -> Option<&TextureHandle> {
        let trimmed = raw_url.trim();
        let hero_url = hero_artwork_url(trimmed);
        if hero_url.is_empty() {
            return None;
        }
        if hero_url == trimmed {
            self.hero = None;
            self.hero_inflight = None;
            return self.get_or_request(ctx, raw_url);
        }
        if self.hero.as_ref().is_some_and(|(u, _)| u != &hero_url) {
            self.hero = None;
        }
        if self.hero.as_ref().is_some_and(|(u, _)| u == &hero_url) {
            return self.hero.as_ref().map(|(_, h)| h);
        }
        if self.hero_inflight.as_deref() != Some(hero_url.as_str())
            && !self.is_recently_failed(&hero_url)
        {
            self.hero_inflight = Some(hero_url.clone());
            self.spawn_fetch(ctx.clone(), hero_url, HERO_SIZE_PX, true);
        }
        self.get_or_request(ctx, raw_url)
    }

    /// Returns the extracted dominant accent color for a track's artwork if decoded.
    pub fn accent_for(&self, raw_url: Option<&str>) -> Option<Color32> {
        let raw = raw_url?;
        if let Some(compact) = compact_artwork_url(Some(raw)) {
            if let Some(&c) = self.accents.peek(&compact) {
                return Some(c);
            }
        }
        let hero = hero_artwork_url(raw);
        self.accents.peek(&hero).copied()
    }

    /// Returns the 3-color k-means palette for the moving cover-color backdrop if decoded.
    pub fn palette_for(&self, raw_url: Option<&str>) -> Option<ArtworkPalette> {
        let raw = raw_url?;
        if let Some(compact) = compact_artwork_url(Some(raw)) {
            if let Some(&p) = self.palettes.peek(&compact) {
                return Some(p);
            }
        }
        let hero = hero_artwork_url(raw);
        self.palettes.peek(&hero).copied()
    }

    fn spawn_fetch(&self, ctx: Context, url: String, size_px: u32, is_hero: bool) {
        let tx = self.tx.clone();
        let http = self.http.clone();
        let sem = self.sem.clone();
        let hidden = self.window_hidden.clone();
        let epoch = self.epoch.clone();
        let fetch_epoch = epoch.load(Ordering::Acquire);

        self.rt.spawn(async move {
            let Ok(_permit) = sem.acquire().await else {
                if epoch.load(Ordering::Acquire) == fetch_epoch {
                    let _ = tx.send(LoadedArtwork {
                        url,
                        is_hero,
                        epoch: fetch_epoch,
                        image: None,
                        accent: None,
                        palette: None,
                    });
                }
                return;
            };
            if epoch.load(Ordering::Acquire) != fetch_epoch {
                return;
            }
            let decoded = match http.get(&url).timeout(ARTWORK_FETCH_TIMEOUT).send().await {
                Ok(resp) if resp.status().is_success() => {
                    match crate::api::read_response_bytes_capped(resp, MAX_ARTWORK_DOWNLOAD_BYTES)
                        .await
                    {
                        Ok(bytes) => {
                            if epoch.load(Ordering::Acquire) != fetch_epoch {
                                return;
                            }
                            let epoch_decode = epoch.clone();
                            tokio::task::spawn_blocking(move || {
                                if epoch_decode.load(Ordering::Acquire) != fetch_epoch {
                                    return None;
                                }
                                let color = decode_bytes_low_ram(&bytes, size_px);
                                drop(bytes);
                                let color = color?;
                                if epoch_decode.load(Ordering::Acquire) != fetch_epoch {
                                    return None;
                                }
                                let accent = extract_accent_color(&color);
                                let palette = extract_artwork_palette(&color);
                                Some((color, accent, palette))
                            })
                            .await
                            .ok()
                            .flatten()
                        }
                        Err(_) => None,
                    }
                }
                _ => None,
            };
            if epoch.load(Ordering::Acquire) != fetch_epoch {
                return;
            }
            let (image, accent, palette) = match decoded {
                Some((img, acc, pal)) => (Some(img), acc, Some(pal)),
                None => (None, None, None),
            };
            let _ = tx.send(LoadedArtwork {
                url,
                is_hero,
                epoch: fetch_epoch,
                image,
                accent,
                palette,
            });
            if !hidden.load(Ordering::Acquire) {
                ctx.request_repaint();
            }
        });
    }

    /// Injects a synthetic high-resolution demo cover directly into the GPU cache for
    /// offline screenshot verification (`--features demo-capture` only; never in release `.exe`).
    #[cfg(feature = "demo-capture")]
    pub fn insert_demo_cover(
        &mut self,
        ctx: &Context,
        raw_url: &str,
        color_img: ColorImage,
        hero_img: Option<ColorImage>,
        palette: ArtworkPalette,
        accent: Color32,
    ) {
        if let Some(compact) = compact_artwork_url(Some(raw_url)) {
            let handle = ctx.load_texture(&compact, color_img, TextureOptions::LINEAR);
            self.textures.put(compact.clone(), handle);
            self.accents.put(compact.clone(), accent);
            self.palettes.put(compact, palette);
        }
        if let Some(hero) = hero_img {
            let hero_url = hero_artwork_url(raw_url);
            let handle = ctx.load_texture(format!("hero:{hero_url}"), hero, TextureOptions::LINEAR);
            self.hero = Some((hero_url.clone(), handle));
            self.accents.put(hero_url.clone(), accent);
            self.palettes.put(hero_url, palette);
        }
    }
}

/// Rewrites SoundCloud thumbnail URLs (`-t200x200`, `-large`, etc.) to `-t500x500` and upgrades
/// YouTube Music `googleusercontent.com` thumbnails (`=w226-h226` / `=s226`, etc.) to `544px`
/// for the single active Now Playing hero texture.
pub fn hero_artwork_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.contains("googleusercontent.com/") {
        let slash = trimmed.rfind('/').unwrap_or(0);
        let tail = &trimmed[slash..];
        if let Some(eq_rel) = tail.rfind('=') {
            let eq_pos = slash + eq_rel;
            let param = &trimmed[eq_pos + 1..];
            if let Some(after_w) = param.strip_prefix('w') {
                let w_digits = after_w.chars().take_while(char::is_ascii_digit).count();
                if w_digits > 0 {
                    let rest_w = &after_w[w_digits..];
                    if let Some(after_h) = rest_w.strip_prefix("-h") {
                        let h_digits = after_h.chars().take_while(char::is_ascii_digit).count();
                        if h_digits > 0 {
                            let w_ok = after_w[..w_digits].parse::<u32>().is_ok_and(|w| w < 544);
                            let h_ok = after_h[..h_digits].parse::<u32>().is_ok_and(|h| h < 544);
                            if w_ok || h_ok {
                                let suffix = &after_h[h_digits..];
                                return format!("{}w544-h544{}", &trimmed[..=eq_pos], suffix);
                            }
                        }
                    }
                }
            }
            if let Some(after_s) = param.strip_prefix('s') {
                let s_digits = after_s.chars().take_while(char::is_ascii_digit).count();
                if s_digits > 0 && after_s[..s_digits].parse::<u32>().is_ok_and(|s| s < 544) {
                    let suffix = &after_s[s_digits..];
                    return format!("{}s544{}", &trimmed[..=eq_pos], suffix);
                }
            }
        }
        return trimmed.to_string();
    }
    for pat in [
        "-t200x200.",
        "-large.",
        "-t300x300.",
        "-crop.",
        "-original.",
        "-t120x120.",
        "-t67x67.",
        "-badge.",
        "-small.",
        "-tiny.",
        "-t50x50.",
    ] {
        if let Some(pos) = trimmed.find(pat) {
            let mut out = String::with_capacity(trimmed.len() + 8);
            out.push_str(&trimmed[..pos]);
            out.push_str("-t500x500.");
            out.push_str(&trimmed[pos + pat.len()..]);
            return out;
        }
    }
    trimmed.to_string()
}

/// Decodes and resizes cover bytes with strict `4096×4096` / `32 MiB` decode limits while dropping
/// intermediate `DynamicImage` buffers immediately before converting `RgbaImage::into_raw()` ->
/// `ColorImage`, preventing multi-hundred-MB RAM spikes on malformed or oversized images.
fn decode_bytes_low_ram(bytes: &[u8], size_px: u32) -> Option<ColorImage> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_DECODE_DIM);
    limits.max_image_height = Some(MAX_IMAGE_DECODE_DIM);
    limits.max_alloc = Some(MAX_IMAGE_DECODE_ALLOC_BYTES);
    reader.limits(limits);
    let dyn_img = reader.decode().ok()?;
    let rgba = if dyn_img.width() == size_px && dyn_img.height() == size_px {
        dyn_img.into_rgba8()
    } else {
        let scaled = dyn_img.resize_to_fill(size_px, size_px, FilterType::Triangle);
        drop(dyn_img);
        scaled.into_rgba8()
    };
    let size = [rgba.width() as usize, rgba.height() as usize];
    let raw = rgba.into_raw();
    Some(ColorImage::from_rgba_unmultiplied(size, &raw))
}

#[cfg(test)]
pub fn decode_and_resize_rgba(bytes: &[u8]) -> Option<ColorImage> {
    decode_and_resize_to(bytes, THUMB_SIZE_PX)
}

#[cfg(test)]
pub fn decode_and_resize_to(bytes: &[u8], size_px: u32) -> Option<ColorImage> {
    decode_bytes_low_ram(bytes, size_px)
}

fn perceived_luma(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

fn ensure_visible_color(mut c: [f32; 3]) -> Color32 {
    // Keep colors vivid & visible behind dark smoked glass panels.
    let luma = perceived_luma(c);
    if luma < 32.0 {
        let scale = (62.0 / luma.max(4.0)).min(4.0);
        c[0] = (c[0] * scale).min(255.0);
        c[1] = (c[1] * scale).min(255.0);
        c[2] = (c[2] * scale).min(255.0);
    }
    let avg = (c[0] + c[1] + c[2]) / 3.0;
    c[0] = (avg + (c[0] - avg) * 1.18).clamp(0.0, 255.0);
    c[1] = (avg + (c[1] - avg) * 1.18).clamp(0.0, 255.0);
    c[2] = (avg + (c[2] - avg) * 1.18).clamp(0.0, 255.0);
    Color32::from_rgb(c[0].round() as u8, c[1].round() as u8, c[2].round() as u8)
}

fn rgb_dist_sq(a: [f32; 3], b: [f32; 3]) -> f32 {
    let dr = a[0] - b[0];
    let dg = a[1] - b[1];
    let db = a[2] - b[2];
    dr * dr + dg * dg + db * db
}

/// Extracts 3 perceptually distinct vivid colors from a cover via lightweight 6-iteration
/// k-means clustering (`soundcloud_mod` parity), taking <0.1 ms on `96×96` thumbnails.
pub fn extract_artwork_palette(img: &ColorImage) -> ArtworkPalette {
    if img.pixels.is_empty() {
        return ArtworkPalette::idle();
    }
    let step = (img.pixels.len() / 900).max(1);
    let mut colorful: Vec<[f32; 3]> = Vec::with_capacity(900);
    let mut fallback: Vec<[f32; 3]> = Vec::with_capacity(900);

    for px in img.pixels.iter().step_by(step) {
        if px.a() < 128 {
            continue;
        }
        let rgb = [px.r() as f32, px.g() as f32, px.b() as f32];
        let max_c = rgb[0].max(rgb[1]).max(rgb[2]);
        let min_c = rgb[0].min(rgb[1]).min(rgb[2]);
        let luma = perceived_luma(rgb);
        if luma > 18.0 && luma < 240.0 {
            fallback.push(rgb);
            if max_c - min_c >= 22.0 {
                colorful.push(rgb);
            }
        }
    }

    let samples = if colorful.len() >= 18 {
        &colorful
    } else if fallback.len() >= 9 {
        &fallback
    } else {
        return ArtworkPalette::idle();
    };

    const K: usize = 3;
    let n = samples.len();
    let mut centroids = [
        samples[0],
        samples[n / 3],
        samples[(2 * n) / 3],
    ];
    let mut assignments = vec![0usize; n];

    for _ in 0..6 {
        let mut changed = false;
        let mut sums = [[0.0f32; 3]; K];
        let mut counts = [0usize; K];

        for (i, &p) in samples.iter().enumerate() {
            let mut best = 0usize;
            let mut best_d = f32::INFINITY;
            for (c, cent) in centroids.iter().enumerate() {
                let d = rgb_dist_sq(p, *cent);
                if d < best_d {
                    best_d = d;
                    best = c;
                }
            }
            if assignments[i] != best {
                assignments[i] = best;
                changed = true;
            }
            sums[best][0] += p[0];
            sums[best][1] += p[1];
            sums[best][2] += p[2];
            counts[best] += 1;
        }
        for c in 0..K {
            if counts[c] > 0 {
                let inv = 1.0 / counts[c] as f32;
                centroids[c] = [sums[c][0] * inv, sums[c][1] * inv, sums[c][2] * inv];
            }
        }
        if !changed {
            break;
        }
    }

    let mut counts = [0usize; K];
    for &a in &assignments {
        counts[a] += 1;
    }
    let mut order = [0usize, 1, 2];
    order.sort_by(|&a, &b| counts[b].cmp(&counts[a]));

    let c0 = centroids[order[0]];
    let mut c1 = centroids[order[1]];
    let mut c2 = centroids[order[2]];

    // Guarantee perceptual contrast across the 3 blobs even on monochrome artwork.
    if rgb_dist_sq(c0, c1) < 900.0 {
        c1 = [
            (c0[1] * 0.65 + 48.0).min(255.0),
            (c0[2] * 0.72 + 54.0).min(255.0),
            (c0[0] * 0.55 + 95.0).min(255.0),
        ];
    }
    if rgb_dist_sq(c0, c2) < 900.0 || rgb_dist_sq(c1, c2) < 700.0 {
        c2 = [
            (c0[2] * 0.68 + 64.0).min(255.0),
            (c0[0] * 0.52 + 40.0).min(255.0),
            (c0[1] * 0.78 + 86.0).min(255.0),
        ];
    }

    ArtworkPalette {
        dominant: ensure_visible_color(c0),
        secondary: ensure_visible_color(c1),
        tertiary: ensure_visible_color(c2),
    }
}

/// Extracts a vibrant, dark-mode-readable ambient accent color from a decoded cover image.
pub fn extract_accent_color(img: &ColorImage) -> Option<Color32> {
    if img.pixels.is_empty() {
        return None;
    }
    let step = (img.pixels.len() / 1024).max(1);
    let mut sum_r = 0.0f32;
    let mut sum_g = 0.0f32;
    let mut sum_b = 0.0f32;
    let mut weight_total = 0.0f32;

    for px in img.pixels.iter().step_by(step) {
        if px.a() < 128 {
            continue;
        }
        let r = px.r() as f32 / 255.0;
        let g = px.g() as f32 / 255.0;
        let b = px.b() as f32 / 255.0;
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let chroma = max - min;
        let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;

        if luma < 0.08 || luma > 0.92 || chroma < 0.14 {
            continue;
        }
        let sat = chroma / max.max(0.001);
        let mid_luma = 1.0 - (luma - 0.52).abs() * 1.6;
        let w = sat * sat * mid_luma.max(0.15);
        sum_r += r * w;
        sum_g += g * w;
        sum_b += b * w;
        weight_total += w;
    }

    if weight_total < 0.5 {
        return None;
    }

    let mut r = sum_r / weight_total;
    let mut g = sum_g / weight_total;
    let mut b = sum_b / weight_total;

    let max_c = r.max(g).max(b);
    if max_c > 0.01 && max_c < 0.72 {
        let boost = 0.78 / max_c;
        r = (r * boost).min(1.0);
        g = (g * boost).min(1.0);
        b = (b * boost).min(1.0);
    }

    Some(Color32::from_rgb(
        (r * 255.0).round() as u8,
        (g * 255.0).round() as u8,
        (b * 255.0).round() as u8,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgba};

    #[test]
    fn decode_and_resize_produces_96x96_rgba_image() {
        let src: ImageBuffer<Rgba<u8>, Vec<u8>> =
            ImageBuffer::from_pixel(300, 300, Rgba([255, 85, 0, 255]));
        let mut encoded = std::io::Cursor::new(Vec::new());
        src.write_to(&mut encoded, image::ImageFormat::Png).unwrap();

        let color = decode_and_resize_rgba(encoded.get_ref()).expect("must decode PNG");
        assert_eq!(color.size, [96, 96]);
        assert_eq!(color.pixels.len(), 96 * 96);
    }

    #[test]
    fn extract_accent_picks_vibrant_color() {
        let img = ColorImage::new([32, 32], vec![Color32::from_rgb(48, 130, 246); 32 * 32]);
        let accent = extract_accent_color(&img).expect("vibrant blue cover yields accent");
        assert!(accent.b() > accent.r() && accent.b() >= 180);

        let gray = ColorImage::new([32, 32], vec![Color32::from_rgb(40, 40, 40); 32 * 32]);
        assert!(extract_accent_color(&gray).is_none());
    }

    #[test]
    fn extract_palette_finds_three_distinct_colors_and_lifts_dark_covers() {
        let mut pixels = Vec::with_capacity(48 * 48);
        for y in 0..48 {
            for _x in 0..48 {
                if y < 20 {
                    pixels.push(Color32::from_rgb(255, 85, 16));
                } else if y < 36 {
                    pixels.push(Color32::from_rgb(56, 189, 248));
                } else {
                    pixels.push(Color32::from_rgb(168, 85, 247));
                }
            }
        }
        let img = ColorImage::new([48, 48], pixels);
        let pal = extract_artwork_palette(&img);
        assert_ne!(pal.dominant, pal.secondary);
        assert_ne!(pal.dominant, pal.tertiary);
        assert_ne!(pal.secondary, pal.tertiary);

        let near_black = ColorImage::new([24, 24], vec![Color32::from_rgb(4, 4, 6); 24 * 24]);
        let idle = extract_artwork_palette(&near_black);
        assert_eq!(idle, ArtworkPalette::idle());
    }

    #[test]
    fn lru_eviction_caps_entries_strictly() {
        let mut cache: lru::LruCache<String, usize> =
            lru::LruCache::new(NonZeroUsize::new(ARTWORK_LRU_CAPACITY).unwrap());
        for i in 0..64 {
            cache.put(format!("url-{i}"), i);
        }
        assert_eq!(cache.len(), ARTWORK_LRU_CAPACITY);
        assert!(cache.get("url-0").is_none());
        assert!(cache.get("url-63").is_some());
    }

    #[test]
    fn hero_artwork_url_upgrades_200px_and_soundcoud_sizes_to_500px() {
        assert_eq!(
            hero_artwork_url("https://i1.sndcdn.com/artworks-abc-t200x200.jpg"),
            "https://i1.sndcdn.com/artworks-abc-t500x500.jpg"
        );
        assert_eq!(
            hero_artwork_url("https://i1.sndcdn.com/artworks-abc-large.png?v=1"),
            "https://i1.sndcdn.com/artworks-abc-t500x500.png?v=1"
        );
        assert_eq!(
            hero_artwork_url("https://i1.sndcdn.com/artworks-abc-t500x500.jpg"),
            "https://i1.sndcdn.com/artworks-abc-t500x500.jpg"
        );
        assert_eq!(
            hero_artwork_url("https://lh3.googleusercontent.com/abcDEF=w226-h226-l90-rj"),
            "https://lh3.googleusercontent.com/abcDEF=w544-h544-l90-rj"
        );
        assert_eq!(
            hero_artwork_url("https://lh3.googleusercontent.com/abcDEF=w120-h120-s-l90-rj"),
            "https://lh3.googleusercontent.com/abcDEF=w544-h544-s-l90-rj"
        );
        assert_eq!(
            hero_artwork_url("https://yt3.googleusercontent.com/xyz=w60-h60"),
            "https://yt3.googleusercontent.com/xyz=w544-h544"
        );
        assert_eq!(
            hero_artwork_url("https://yt3.googleusercontent.com/collage=s226"),
            "https://yt3.googleusercontent.com/collage=s544"
        );
        assert_eq!(
            hero_artwork_url("https://lh3.googleusercontent.com/hd=w800-h800-l90-rj"),
            "https://lh3.googleusercontent.com/hd=w800-h800-l90-rj"
        );
        assert_eq!(hero_artwork_url("   "), "");
    }

    #[test]
    fn decode_rejects_oversized_image_exceeding_4096_dim_limit() {
        let oversized: ImageBuffer<Rgba<u8>, Vec<u8>> =
            ImageBuffer::from_pixel(4100, 16, Rgba([20, 80, 160, 255]));
        let mut encoded = std::io::Cursor::new(Vec::new());
        oversized
            .write_to(&mut encoded, image::ImageFormat::Png)
            .unwrap();
        assert!(decode_and_resize_rgba(encoded.get_ref()).is_none());
    }

    #[test]
    fn hero_decode_preserves_500x500_hd_resolution_and_evicts_previous_hero() {
        let src: ImageBuffer<Rgba<u8>, Vec<u8>> =
            ImageBuffer::from_pixel(500, 500, Rgba([24, 160, 240, 255]));
        let mut encoded = std::io::Cursor::new(Vec::new());
        src.write_to(&mut encoded, image::ImageFormat::Png).unwrap();

        let hd = decode_and_resize_to(encoded.get_ref(), HERO_SIZE_PX).expect("must decode 500x500");
        assert_eq!(hd.size, [500, 500]);

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let ctx = egui::Context::default();
        let mut cache = ArtworkCache::new(
            rt.handle().clone(),
            reqwest::Client::new(),
            Arc::new(AtomicBool::new(false)),
        );

        let url_a = "https://i1.sndcdn.com/artworks-trackA-t200x200.jpg";
        let url_b = "https://i1.sndcdn.com/artworks-trackB-t200x200.jpg";
        let hero_a = hero_artwork_url(url_a);
        let hero_b = hero_artwork_url(url_b);

        // Simulate hero A loaded
        cache.hero_inflight = Some(hero_a.clone());
        cache
            .tx
            .send(LoadedArtwork {
                url: hero_a.clone(),
                is_hero: true,
                epoch: 0,
                image: Some(hd.clone()),
                accent: None,
                palette: None,
            })
            .unwrap();
        cache.drain_ready(&ctx);
        assert_eq!(cache.hero.as_ref().map(|(u, _)| u.as_str()), Some(hero_a.as_str()));

        // Switching active track to B immediately evicts A's HD texture (at most 1 HD texture in RAM)
        cache.sync_active_hero(Some(url_b));
        assert!(cache.hero.is_none());

        // Simulate 404 on hero B -> recorded in `failed` so it never loops infinitely
        cache.hero_inflight = Some(hero_b.clone());
        cache
            .tx
            .send(LoadedArtwork {
                url: hero_b.clone(),
                is_hero: true,
                epoch: 0,
                image: None,
                accent: None,
                palette: None,
            })
            .unwrap();
        cache.drain_ready(&ctx);
        assert!(cache.failed.contains_key(&hero_b));
        assert!(cache.hero.is_none());

        // Expired failed entry (> 30s TTL) is cleared automatically so transient Wi-Fi drops recover
        cache
            .failed
            .insert(hero_b.clone(), Instant::now() - Duration::from_secs(31));
        assert!(!cache.is_recently_failed(&hero_b));
        assert!(!cache.failed.contains_key(&hero_b));

        // Identical hero_url == raw_url (e.g., Spotify CDN URL) reuses thumbnail cache without
        // spawning a duplicate 500x500 hero download.
        let spotify_url = "https://i.scdn.co/image/ab67616d00001e02abcdef";
        let thumb = ColorImage::new([96, 96], vec![Color32::from_rgb(80, 200, 120); 96 * 96]);
        let tex = ctx.load_texture(spotify_url, thumb, TextureOptions::LINEAR);
        cache.textures.put(spotify_url.to_string(), tex);
        assert!(cache.get_or_request_hero(&ctx, spotify_url).is_some());
        assert!(cache.hero_inflight.is_none());
    }

    #[test]
    fn accents_and_palettes_lru_evict_strictly_at_160_entries() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let mut cache = ArtworkCache::new(
            rt.handle().clone(),
            reqwest::Client::new(),
            Arc::new(AtomicBool::new(false)),
        );

        let pal = ArtworkPalette::idle();
        for i in 0..220usize {
            let raw = format!("https://i1.sndcdn.com/artworks-item{i}-t200x200.jpg");
            let compact = compact_artwork_url(Some(&raw)).unwrap();
            cache.record_color_meta(
                &compact,
                Some(Color32::from_rgb((i & 0xFF) as u8, 90, 200)),
                Some(pal),
            );
        }

        assert_eq!(cache.accents.len(), MAX_ACCENT_CACHE);
        assert_eq!(cache.palettes.len(), MAX_PALETTE_CACHE);
        assert!(cache
            .accent_for(Some("https://i1.sndcdn.com/artworks-item0-t200x200.jpg"))
            .is_none());
        assert!(cache
            .accent_for(Some("https://i1.sndcdn.com/artworks-item59-t200x200.jpg"))
            .is_none());
        assert!(cache
            .accent_for(Some("https://i1.sndcdn.com/artworks-item60-t200x200.jpg"))
            .is_some());
        assert!(cache
            .accent_for(Some("https://i1.sndcdn.com/artworks-item219-t200x200.jpg"))
            .is_some());
    }

    #[test]
    fn release_gpu_textures_bumps_epoch_drains_channel_and_drops_stale_items() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let ctx = egui::Context::default();
        let mut cache = ArtworkCache::new(
            rt.handle().clone(),
            reqwest::Client::new(),
            Arc::new(AtomicBool::new(false)),
        );

        let hero_url = "https://i1.sndcdn.com/artworks-tray-t500x500.jpg".to_string();
        let big_img = ColorImage::new([500, 500], vec![Color32::from_rgb(20, 40, 80); 500 * 500]);
        cache.hero_inflight = Some(hero_url.clone());
        cache
            .tx
            .send(LoadedArtwork {
                url: hero_url.clone(),
                is_hero: true,
                epoch: 0,
                image: Some(big_img.clone()),
                accent: Some(Color32::from_rgb(20, 40, 80)),
                palette: Some(ArtworkPalette::idle()),
            })
            .unwrap();
        assert!(!cache.rx.is_empty());

        // Hiding to System Tray immediately drains queued 1 MB ColorImages & bumps epoch.
        cache.record_failure("https://i1.sndcdn.com/artworks-temp-fail-t200x200.jpg".into());
        cache.release_gpu_textures();
        assert_eq!(cache.epoch.load(Ordering::Acquire), 1);
        assert!(cache.rx.is_empty());
        assert!(cache.hero_inflight.is_none());
        assert!(cache.inflight.is_empty());
        assert!(cache.failed.is_empty());

        // Even if a pre-hide message with stale epoch 0 arrived late, drain_ready ignores it.
        cache.hero_inflight = Some(hero_url.clone());
        cache
            .tx
            .send(LoadedArtwork {
                url: hero_url,
                is_hero: true,
                epoch: 0,
                image: Some(big_img),
                accent: None,
                palette: None,
            })
            .unwrap();
        cache.drain_ready(&ctx);
        assert!(cache.hero.is_none());
    }
}
