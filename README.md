<div align="center">

<img src="desktop/assets/icon.png" alt="MotlySCL" width="84" height="84" />

# MotlySCL (`v2.3`)

**Ultra-lightweight pure Native Rust music client for Windows & Android — SoundCloud streaming, YouTube Music official search & Automix radio, keyless Spotify/YouTube import, and zero WebView/Electron.**

[English](README.md) · [Tiếng Việt](README.vi.md) · [Security Policy](SECURITY.md) · [Roadmap](#roadmap) · [Website](https://motlysuana.org) · [Download Release](https://github.com/HouseOfBalance/Soundcloud_Rust/releases/latest) · [Auth API Source](https://github.com/motly-suana/motly-auth-api)

<p>
  <a href="https://motlysuana.org"><img src="https://img.shields.io/badge/Website-motlysuana.org-FF5C1A?style=for-the-badge&logo=googlechrome&logoColor=white" alt="Website" /></a>
  <a href="https://github.com/HouseOfBalance/Soundcloud_Rust/releases/latest"><img src="https://img.shields.io/github/v/release/HouseOfBalance/Soundcloud_Rust?style=for-the-badge&color=FF5C1A&label=Release" alt="Latest Release" /></a>
  <a href="desktop/Cargo.toml"><img src="https://img.shields.io/badge/Windows-Pure_Rust_%C2%B7_OpenGL-18161F?style=for-the-badge&logo=rust&logoColor=FF5C1A" alt="Windows Pure Rust OpenGL" /></a>
  <a href="https://github.com/HouseOfBalance/Soundcloud_Rust/releases/latest"><img src="https://img.shields.io/badge/Android_7.0%2B-Rust_JNI_%C2%B7_No_WebView-3DDC84?style=for-the-badge&logo=android&logoColor=18161F" alt="Android 7.0+ Native Rust JNI" /></a>
  <a href="#benchmarks--footprint"><img src="https://img.shields.io/badge/RAM-5.2_MB_Tray_%C2%B7_%3C80_MB_Open-10B981?style=for-the-badge" alt="5.2 MB Tray RAM · Under 80 MB Open" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-GPL--3.0-5B62E8?style=for-the-badge" alt="GPL-3.0 License" /></a>
</p>

<p>
  <a href="https://www.opensourcealternatives.to"><img src="https://www.opensourcealternatives.to/badge-osa.svg" alt="As seen on Open Source Alternatives" /></a>
</p>

<p>
  <sub>
    <a href="https://github.com/topics/rust"><code>#rust</code></a> ·
    <a href="https://github.com/topics/soundcloud"><code>#soundcloud</code></a> ·
    <a href="https://github.com/topics/soundcloud-client"><code>#soundcloud-client</code></a> ·
    <a href="https://github.com/topics/youtube-music"><code>#youtube-music</code></a> ·
    <a href="https://github.com/topics/music-player"><code>#music-player</code></a> ·
    <a href="https://github.com/topics/egui"><code>#egui</code></a> ·
    <a href="https://github.com/topics/rodio"><code>#rodio</code></a> ·
    <a href="https://github.com/topics/windows"><code>#windows</code></a> ·
    <a href="https://github.com/topics/android"><code>#android</code></a> ·
    <a href="https://github.com/topics/native-app"><code>#native-app</code></a> ·
    <a href="https://github.com/topics/no-electron"><code>#no-electron</code></a> ·
    <a href="https://github.com/topics/gplv3"><code>#gplv3</code></a>
  </sub>
</p>

</div>

---

<p align="center">
  <img src="docs/showcase-hero.png" alt="MotlySCL Showcase — Liked Tracks, Immersive Now Playing, Verified Artist Profile, and 10-Band Equalizer" width="100%" />
</p>

## Benchmarks & Footprint

| | **MotlySCL (`v2.3.3`)** | SoundCloud Web (Browser Tab) | Electron / WebView Wrappers |
| :--- | :--- | :--- | :--- |
| **Memory (Minimized to Tray, Windows)** | **5.2 MB** (`0%` CPU) | Browser process stays resident | Embedded Chromium / WebView2 stays resident |
| **Memory (Open Window / Playback)** | **< 80 MB** (typically `35–78 MB`) | Full browser tab + JS VM + media stack | Embedded browser renderer + audio process |
| **Windows Native Package** | **Single portable `motly-scl.exe`** (`~10 MiB`, OpenGL 3.3 / 2.1 fallback) | Browser required | Full runtime installer |
| **Android Native Packages (`API 24+`)** | **`motly-scl-android-universal.apk`** (`5.7 MB`), **`arm64-v8a`** (`3.9 MB`), & **`armeabi-v7a`** (`3.5 MB`, 32-bit phones) | Mobile browser tab | WebView / hybrid runtime |
| **Runs a Web Browser / WebView Inside** | **No** (Native Rust OpenGL on Windows · Native Android Views + Rust JNI on Android) | Yes | Yes |

| State | Windows Task Manager Capture |
| :--- | :--- |
| **Minimized to System Tray** (`5.2 MB` · `0%` CPU) | <img src="docs/ram-tray.png" alt="MotlySCL Task Manager RAM usage in system tray: 5.2 MB, 0% CPU" width="686" /> |
| **Active Song Playback** (`35.2 MB` steady · `< 80 MB` peak while browsing) | <img src="docs/ram-playing.png" alt="MotlySCL Task Manager RAM usage during playback: 35.2 MB (under 80 MB active window peak), 0% CPU" width="685" /> |

<sub><b>Note:</b> RAM and CPU captures above were measured directly via Windows Task Manager on a <b>Windows 11 Pro PC</b>. Official signed Windows (<code>motly-scl.exe</code>) and Android (<code>motly-scl-android-*.apk</code>) binaries are published with <code>SHA256SUMS.txt</code> on <a href="https://github.com/HouseOfBalance/Soundcloud_Rust/releases/latest">GitHub Releases</a>.</sub>

---

## Overview

MotlySCL (`v2.2`) is an ultra-lightweight native music player engineered around pure Rust — shipping as both a **single-file Windows desktop client** (`winit`, `glutin`, `egui_glow`/`egui`, `rodio`/`symphonia`, `rustls`) and a **native Android 7.0+ (`API 24+`) app** (`Rust JNI` core + lightweight Kotlin/Android Views UI + dual-`MediaPlayer` `MediaSessionCompat` background service, supporting both 64-bit `arm64-v8a` and weak 32-bit `armeabi-v7a` devices in a `3.5–3.9 MB` APK). Neither build embeds Electron, Chromium, or WebView.

- **YouTube Music Official Search, Automix Radio & Keyless Spotify/YouTube Importer:** Toggle **YouTube Music Official Search** alongside raw SoundCloud search to find official studio releases first, enjoy endless **YouTube Music Automix Radio** blended with a **Spotify-style local behavioral `TasteProfile`** (`<20s` early-skip penalty) and **Anti-Cover Canonical Song Deduplicator** (filtering duplicate covers, karaoke, sped-up/remix clones), and paste any public **Spotify or YouTube / YouTube Music** playlist, album, or track link to import directly with zero API keys.
- **Apple-Style Smart Crossfade, WSOLA Pitch-Lock & Pure-Rust DSP:** Features **Apple-style Smart Crossfade** (automatic Intro/Outro RMS silence trimming + per-player outgoing bass-swap so kicks never clash), **WSOLA Lock-Pitch Time-Stretch** (`0.50x`–`2.00x` with independent `Nightcore` / `Slowed` pitch/speed behavior), **10-band Graphic Equalizer** with **Custom EQ Presets** and Auto-Headroom anti-clip, **Loudness Normalization**, **Gapless Playback**, and **Sleep Timer**.
- **Pure-Rust Native Ad, Promo & Preview Shield:** Lock-free HLS manifest sanitizer strips `#EXT-X-CUE-OUT` / interstitial ad pods and promoted API entries before decoding, paired with an optional **30s Go+ Preview Filter**. Non-DRM SoundCloud streams (MP3, pure-Rust Ogg Opus, AAC `256kbps`/`160kbps`, AES-128-CBC `encrypted-hls`) play in full; Widevine/PlayReady CENC DRM tracks cleanly surface a **`PREVIEW 30S`** badge when previewed.
- **Synced Karaoke Lyrics, Waveform Seekbar & Offline Library:** Real-time **Synced Karaoke Lyrics (`LRCLib`)**, interactive **Waveform Seekbar**, **HD `500×500` Now Playing Art**, **Pinned Offline Downloads**, **Drag-and-Drop Queue**, **Playlist Editing**, **Listening History**, and instant **Session Restore**.
- **Potato-PC & Weak-Device Compatibility:** Auto-detects **`Low-Spec Mode`** on machines with `<3 GiB` RAM, `<=2` CPU cores, or legacy **OpenGL 2.1** GPUs; scales cleanly down to **`640×440` netbook** and **`720p`** displays; supports **`8kHz..192kHz`** Bluetooth HFP / studio DAC sample rates with unplug recovery, Tiny10/CJK fallback fonts, zero-spin Windows System Tray (`ControlFlow::Wait` + `K32EmptyWorkingSet`), and hardware-decoded Android `arm64-v8a` + 32-bit `armeabi-v7a` playback.

---

## Interface Showcase

One unified view of MotlySCL's Liquid Glass workspace — **Liked Tracks & Playlists**, **Verified Artist Profiles**, **10-Band Parametric Equalizer**, and **Browser Login & Tray Settings**:

<p align="center">
  <img src="docs/showcase-features.png" alt="MotlySCL Interface Showcase — Library, Artist Profile, 10-Band Equalizer, Account and Tray Settings" width="100%" />
</p>

<details>
<summary>Inspect individual full-resolution views</summary>

- **Library & Liked Tracks:** [docs/preview-library.png](docs/preview-library.png)
- **Immersive Now Playing & Up Next:** [docs/preview-nowplaying.png](docs/preview-nowplaying.png)
- **Artist & Creator Profiles:** [docs/preview-profile.png](docs/preview-profile.png)
- **10-Band Graphic Equalizer:** [docs/preview-equalizer.png](docs/preview-equalizer.png)

</details>

---

## Features (`v2.2`)

| Category | Capabilities |
| :--- | :--- |
| **Discovery, Radio & Importer** | **YouTube Music Official Search** & **Automix Radio**, **Spotify-style behavioral `TasteProfile`** (`<20s` skip penalty), **Anti-Cover Canonical Song Deduplicator**, keyless **Spotify & YouTube Playlist/Album/Track Link Importer**, Home Stream & Genre Trending Charts, full **Artist Profiles** (`Popular`, `Tracks`, `Playlists & Albums`, `Likes`, `Follow`) |
| **Native Ad & Preview Shield** | Pure-Rust lock-free **`#EXT-X-CUE-OUT` / interstitial HLS ad-pod stripper**, promoted feed item filter, optional **30s Go+ preview track filter**, and clear **`PREVIEW 30S`** badge for Widevine/PlayReady CENC DRM tracks |
| **Audio Engine & Smart Transitions** | **Apple-style Smart Crossfade** (Intro/Outro RMS Silence Trim + Per-Player Outgoing Bass-Swap), **Gapless** next-track prefetch, streaming disk cache (`64 KB` I/O buffers), AAC `256kbps`/`160kbps` (non-DRM Go+), MP3, pure-Rust Ogg Opus, AES-128-CBC `encrypted-hls` & MPEG-TS PES extraction, lock-free async seek, **`8kHz..192kHz`** Bluetooth HFP / studio DAC support & WASAPI hot-plug recovery |
| **DSP, Lyrics & Now Playing** | **WSOLA Lock-Pitch Time-Stretch** (`0.50x`–`2.00x`, `Nightcore` / `Slowed`), **10-band Graphic Equalizer** (`31 Hz`–`16 kHz`) with Auto-Headroom + **Custom EQ Presets**, **Loudness Normalization**, **Sleep Timer**, **Synced Karaoke Lyrics (`LRCLib`)**, interactive **Waveform Seekbar**, **HD `500×500` Now Playing Art** |
| **Library, Queue & Offline** | **Pinned Offline Downloads**, **Drag-and-Drop Queue** reordering, **Playlist Editing** (create/rename/reorder/add/remove), **Session Restore**, **Listening History**, Liked Tracks instant filter & Like/Unlike sync |
| **Potato-PC, Weak Devices & Platforms** | **Windows Native (`motly-scl.exe`)** + **Android Native (`Android 7.0+`, `universal` / `arm64-v8a` / 32-bit `armeabi-v7a`, zero WebView)**, auto-detected **`Low-Spec Mode`** (`<3 GiB` RAM / `<=2` cores / **OpenGL 2.1** fallback), **`640×440` netbook & `720p`** responsive UI, Tiny10/CJK fallback fonts, Bilingual **English / Tiếng Việt** live switcher, Zero-Spin System Tray & Windows SMTC media keys |

---

## Quick Start

Download the latest signed binaries from **[GitHub Releases (`HouseOfBalance/Soundcloud_Rust`)](https://github.com/HouseOfBalance/Soundcloud_Rust/releases/latest)** and verify checksums against `SHA256SUMS.txt`:

### Windows Desktop (`motly-scl.exe`)
1. Download **`motly-scl.exe`** (single portable Windows x64 MSVC executable — no installer or WebView2 runtime required).
2. Launch `motly-scl.exe`. Search via **YouTube Music** or **SoundCloud**, paste any **Spotify / YouTube** playlist or track URL to import, or sign in to sync your SoundCloud Likes, Playlists, and non-DRM account streams.

### Android (`Android 7.0+` / `API 24+`, Zero WebView)
1. Download the signed APK matching your phone from **[Latest Release](https://github.com/HouseOfBalance/Soundcloud_Rust/releases/latest)**:
   - **`motly-scl-android-arm64-v8a.apk`** (`~3.9 MB`) — Recommended slim build for modern 64-bit Android phones.
   - **`motly-scl-android-armeabi-v7a.apk`** (`~3.5 MB`) — Dedicated lightweight 32-bit build for older or low-RAM budget phones.
   - **`motly-scl-android-universal.apk`** (`~5.7 MB`) — Combined multi-ABI package that installs on any ARM device.
2. Open the `.apk` on your device to install and start streaming with native Rust JNI resolution + hardware dual-`MediaPlayer` background playback and `MediaSession` lock-screen/Bluetooth controls.

### Signing In (Browser-Guided Login & Motly Auth API)

Open **Settings -> Account & General** (or tap/click **Sign in with SoundCloud**) and choose your preferred method:

1. **1-Click Browser Allow (Recommended across Chrome / Edge / Brave / Mobile):** Authorize via Motly's open-source OAuth 2.1 + PKCE gateway (`https://motlysuana.org`, with automatic backup server failover).
2. **Firefox / Zen / LibreWolf / Floorp / Waterfox (Desktop):** Click **Auto-Import Firefox / Zen Cookie** to safely read a temporary copy of your active `oauth_token` without locking the browser.
3. **Manual Token (`oauth_token` / Smart Paste via F12):** Log in at [soundcloud.com](https://soundcloud.com), copy `oauth_token` from browser Cookies (or paste any Cookie header / cURL / JSON snippet), and click **Sign In**.

On Windows, credentials are stored in `%APPDATA%\MotlySCL\MotlySCL\config\config.json` (or beside `motly-scl.exe` when an empty `config.json` is placed next to the executable for portable mode).

---

## Privacy & Security

MotlySCL is built to be auditable end-to-end across the Windows desktop client, the Android client, and the optional OAuth gateway — see **[Security Policy (`SECURITY.md`)](SECURITY.md)** for our full trust-boundary inventory and private vulnerability reporting:

- **How `motlysuana.org` (Motly Auth API) works — 100% Open Source:**
  - SoundCloud's OAuth 2.1 + PKCE `Authorization Code` flow requires an app `client_secret` during code exchange and token refresh, so a lightweight stateless-stream gateway handles that exchange without embedding secrets inside client binaries.
  - Gateway source is public under GPL-3.0 at [`motly-suana/motly-auth-api`](https://github.com/motly-suana/motly-auth-api) (pure Go standard library `net/http`).
  - **No token/query logging & strict headers:** Access/refresh tokens and OAuth query strings are never logged, responses enforce `Cache-Control: no-store` and `Referrer-Policy: no-referrer`, outbound requests enforce strict SoundCloud host allowlists (SSRF protection), and `GET /tracks/{urn}/stream` returns an HTTP `302` directly to SoundCloud's CDN so audio bytes never transit `motlysuana.org`.
  - **Encrypted sessions & instant revocation:** Refresh tokens are sealed at rest with **AES-256-GCM**, bound to an opaque host-pinned `session_id`, and wiped immediately via `POST /auth/logout` on sign-out.
- **Zero-Intermediary Mode:** Using **Firefox / Zen Auto-Import** or direct `oauth_token` paste talks strictly to official endpoints over `rustls` TLS without ever contacting `motlysuana.org`.
- **Outbound Network Transparency:** Zero telemetry, zero analytics SDKs, zero silent crash uploaders, and zero background auto-updaters.
- **Local Token Encryption:** On Windows, `oauth_token` and `oauth_session_id` in `config.json` are sealed at rest via **Windows DPAPI** (`CryptProtectData`, `dpapi:v1:`) bound to the current Windows user; on Android, credentials reside inside the app-private sandboxed storage.

---

## Roadmap

### `v1.7` — Local Credential Security & Native MSVC Pipeline
- [x] **Windows DPAPI Token Encryption (`v1.7.0` / `v1.7.1`):** Automatic `CryptProtectData` (`dpapi:v1:`) encryption for stored `oauth_token` and `oauth_session_id` in `config.json`, reproducible Windows MSVC release builds, and `PREVIEW 30S` handling for Widevine CENC Go+ tracks.

### `v1.8`–`v1.9` — Smart Crossfade, DSP Depth, Offline Library & Synced Lyrics
- [x] **Gapless Playback, Apple-Style Smart Crossfade & Loudness Normalization:** Zero-gap next-track prefetch, Apple-style Smart Crossfade (Intro/Outro RMS Silence Trim + Per-Player Outgoing Bass-Swap), Loudness Normalization, WSOLA Lock-Pitch Time-Stretch (`Nightcore` / `Slowed`), Custom EQ Presets, and Sleep Timer.
- [x] **Offline Downloads, Queue Management, Playlist Editing & History:** Pinned Offline Downloads, drag-and-drop queue reordering, playlist creation/editing, instant Session Restore, and Listening History.
- [x] **Synced Karaoke Lyrics (`LRCLib`), Waveform Seekbar & HD `500×500` Art:** Time-synced karaoke lyrics in Now Playing, interactive waveform seekbar, and crisp `500×500` cover artwork.

### `v2.0`–`v2.1` — YouTube Music Search, Automix, Keyless Importer & Ad Shield
- [x] **YouTube Music Official Search, Automix Radio & Behavioral `TasteProfile`:** Official YouTube Music search resolver, endless Automix Radio, Spotify-style local behavioral `TasteProfile` (`<20s` skip penalty), Home Stream & Trending Charts, and Anti-Cover Canonical Song Deduplicator.
- [x] **Keyless Spotify & YouTube Importer:** Direct URL resolution and import for public Spotify and YouTube / YouTube Music playlists, albums, and tracks without API keys.
- [x] **Pure-Rust Native Ad, Promo & Preview Shield:** Lock-free `#EXT-X-CUE-OUT` / interstitial HLS ad-pod stripper, promoted API item filter, and optional 30s Go+ preview track filter.

### `v2.2` — Native Android Release & Potato-PC / Weak-Device Hardening
- [x] **Signed Native Android APKs (`universal`, `arm64-v8a`, `armeabi-v7a`):** Android 7.0+ (`API 24+`) native app powered by a shared Rust JNI core + dual-`MediaPlayer` `MediaSessionCompat` background playback (zero WebView), including a `3.5 MB` 32-bit `armeabi-v7a` build for older weak phones.
- [x] **Potato-PC & Legacy Hardware Compatibility:** Auto-detected `Low-Spec Mode` (`<3 GiB` RAM / `<=2` CPU cores / legacy OpenGL 2.1 GPUs), responsive `640×440` netbook & `720p` UI, `8kHz..192kHz` Bluetooth HFP / studio DAC support, and Tiny10 / CJK fallback fonts.

### `v2.3+` — Desktop Cross-Platform & Ecosystem Extensions
- [ ] **Native Linux (`AppImage`, `.deb`, `.rpm`) & macOS (`.app` Universal) Builds:** X11 & Wayland (`egui`/`winit`/`glutin`/`cpal`, zero WebKitGTK) with MPRIS D-Bus + `Secret Service`, and macOS menu bar + `MPNowPlayingInfoCenter` + Keychain.
- [ ] **Discord Rich Presence & Last.fm / ListenBrainz Scrobbling:** Live Discord Now Playing status and opt-in scrobbling.
- [ ] **Compact Mini Player, Remappable Hotkeys & Custom Theme Packs:** Always-on-top mini bar (`Ctrl+M`), customizable global shortcuts, `theme.conf` community palettes, and opt-in GitHub Releases update badge.

---

## Keyboard Shortcuts (Windows Desktop)

| Shortcut | Action |
| :--- | :--- |
| `Space` | Play / Pause |
| `Ctrl + Right` | Next track |
| `Ctrl + Left` | Previous track (or restart if past 3s) |
| `Ctrl + F` | Focus search bar |
| `Esc` | Close Now Playing overlay |
| Hardware Media Keys | Play, Pause, Next, Previous, Seek (works while minimized to tray) |

---

## Building from Source

MotlySCL uses pure-Rust networking and TLS (`rustls-tls`, zero OpenSSL/native-tls dependencies) across both Windows and Android targets.

### Build Natively on Windows (MSVC — Official Desktop Target)

Requires the Rust MSVC toolchain and Windows SDK (`rc.exe`, included with Visual Studio Build Tools C++):

```powershell
cd desktop
cargo test --locked
cargo build --release --locked
```

Output binary: `desktop/target/release/motly-scl.exe`

### Cross-Compile Windows `.exe` from Linux

```bash
sudo apt-get install -y mingw-w64
rustup target add x86_64-pc-windows-gnu

cd desktop
cargo test --locked
cargo build --release --locked --target x86_64-pc-windows-gnu
```

Output binary: `desktop/target/x86_64-pc-windows-gnu/release/motly-scl.exe`

### Build Native Android `.apk`s (Rust JNI + Gradle)

Requires JDK 17, Android SDK + NDK, Gradle 8.9+, and `cargo-ndk`:

```bash
rustup target add aarch64-linux-android armv7-linux-androideabi
cargo install cargo-ndk

cd android/rust-core
cargo test --locked -- --test-threads=1
cargo ndk -t arm64-v8a -t armeabi-v7a -o ../app/src/main/jniLibs build --release --locked

cd ..
gradle assembleRelease --no-daemon
```

Output APKs: `android/app/build/outputs/apk/release/`

---

## Disclaimer

**MotlySCL** (and the optional OAuth gateway [`motly-auth-api`](https://github.com/motly-suana/motly-auth-api) / `motlysuana.org`) is an **independent, unofficial open-source project**. It is **not affiliated with, associated with, endorsed, sponsored, or certified by SoundCloud Global Limited & Co. KG ("SoundCloud"), Google LLC ("YouTube" / "YouTube Music"), or Spotify AB ("Spotify")**.

All product names, logos, and trademarks — including **SoundCloud**, **SoundCloud Go+**, **YouTube Music**, and **Spotify** — remain the property of their respective owners and are used strictly to identify interoperability. Users are solely responsible for complying with the Terms of Use of each respective service.

---

## License

MotlySCL (`Copyright (C) 2026 Motlysuana`) is released under the **[GNU General Public License v3.0 (GPLv3)](LICENSE)**.

Core SoundCloud API, authentication, and design foundations adapted from [`LazerProOk1/soundcloud_mod`](https://github.com/LazerProOk1/soundcloud_mod) as well as all bundled open-source Rust dependencies (`egui`, `winit`, `rodio`, `symphonia`, `rustls`, `reqwest`, `tokio`, etc.) are attributed with full copyright and license notices in **[`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md)** (generated via `cargo-about`). For security disclosures and threat-model details, see **[Security Policy (`SECURITY.md`)](SECURITY.md)**.
