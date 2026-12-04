<div align="center">

<img src="desktop/assets/icon.png" alt="MotlySCL" width="84" height="84" />

# MotlySCL

**Ultra-lightweight pure Native Rust SoundCloud desktop client for Windows.**

[English](README.md) · [Tiếng Việt](README.vi.md) · [Security Policy](SECURITY.md) · [Roadmap](#roadmap-to-v20) · [Website](https://motlysuana.org) · [Download Release](https://github.com/motly-suana/MotlySCL/releases/latest) · [Auth API Source](https://github.com/motly-suana/motly-auth-api)

<p>
  <a href="https://motlysuana.org"><img src="https://img.shields.io/badge/Website-motlysuana.org-FF5C1A?style=for-the-badge&logo=googlechrome&logoColor=white" alt="Website" /></a>
  <a href="https://github.com/motly-suana/MotlySCL/releases/latest"><img src="https://img.shields.io/github/v/release/motly-suana/MotlySCL?style=for-the-badge&color=FF5C1A&label=Release" alt="Latest Release" /></a>
  <a href="desktop/Cargo.toml"><img src="https://img.shields.io/badge/Pure_Rust-OpenGL_%C2%B7_egui-18161F?style=for-the-badge&logo=rust&logoColor=FF5C1A" alt="Pure Rust OpenGL" /></a>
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
    <a href="https://github.com/topics/music-player"><code>#music-player</code></a> ·
    <a href="https://github.com/topics/egui"><code>#egui</code></a> ·
    <a href="https://github.com/topics/rodio"><code>#rodio</code></a> ·
    <a href="https://github.com/topics/windows"><code>#windows</code></a> ·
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

| | **MotlySCL (`v1.7.1`)** | SoundCloud Web (Browser Tab) | Electron / WebView2 Wrappers |
| :--- | :--- | :--- | :--- |
| **Memory (Minimized to Tray)** | **5.2 MB** (`0%` CPU) | Browser process stays resident | Embedded Chromium / WebView2 stays resident |
| **Memory (Open Window / Playback)** | **< 80 MB** (typically `35–78 MB`) | Full browser tab + JS VM + media stack | Embedded browser renderer + audio process |
| **Windows Download** | **10.07 MiB** (single `.exe`) | Browser required | Full runtime installer |
| **Installed Disk Size** | **~10.07 MiB** (Portable) | Browser installation + cache | Runtime + bundled web assets |
| **Runs a Web Browser Inside** | **No** (Native Rust OpenGL) | Yes | Yes |

| State | Windows Task Manager Capture |
| :--- | :--- |
| **Minimized to System Tray** (`5.2 MB` · `0%` CPU) | <img src="docs/ram-tray.png" alt="MotlySCL Task Manager RAM usage in system tray: 5.2 MB, 0% CPU" width="686" /> |
| **Active Song Playback** (`35.2 MB` steady · `< 80 MB` peak while browsing) | <img src="docs/ram-playing.png" alt="MotlySCL Task Manager RAM usage during playback: 35.2 MB (under 80 MB active window peak), 0% CPU" width="685" /> |

<sub><b>Note:</b> RAM and CPU captures above were measured directly via Windows Task Manager on a <b>Windows 11 Pro PC</b> (captured on <code>v1.6.0</code>); the <code>v1.7.1</code> native Windows MSVC release binary measures <code>10,563,072</code> bytes / <code>10.07 MiB</code> (<a href="https://www.virustotal.com/gui/file/9489b3900db418d0ab7fed99daea2def17c4676ba38845fea083bdc41bb9b7dc">VirusTotal scan</a>).</sub>

---

## Overview

MotlySCL is a standalone desktop SoundCloud player written entirely in native Rust using `winit`, `glutin`, `egui_glow`/`egui` (OpenGL), `rodio`/`symphonia`, and `rustls`. It contains no Electron runtime, no Chromium, no WebView2 process, and no `eframe` poll loop — delivering ultra-low memory overhead, zero UI redraw spin while minimized to the system tray, and direct high-bitrate streaming from SoundCloud. *(Currently shipped for Windows x64, with Linux & macOS targeted on the [Roadmap](#roadmap-to-v20).)*

- **Browser-Guided Authentication & Open-Source Auth API:** Supports **1-click Browser OAuth Allow sign-in** via Motly's open-source OAuth 2.1 + PKCE gateway ([`motlysuana.org`](https://motlysuana.org) · [Go source](https://github.com/motly-suana/motly-auth-api)), automatic **Firefox / Zen / LibreWolf cookie import**, smart Cookie/cURL/JSON token paste, or direct `oauth_token` entry talking straight to `api-v2.soundcloud.com` over TLS (`rustls`). Zero telemetry, zero analytics, and zero password collection.
- **Audio Quality & Partial Go+ Support (No Widevine/PlayReady CDM):** Plays all standard SoundCloud streams (MP3, pure-Rust Ogg Opus, AAC, **AES-128-CBC `encrypted-hls`**) plus **non-DRM Go+ HQ (`256kbps` / `160kbps AAC`)** streams when your signed-in account has Go+ and SoundCloud provides non-CENC transcodings. Major-label Go+ tracks encrypted with **Widevine / PlayReady CENC DRM** cannot be decrypted by a pure native Rust client (no Chromium/WebView2 CDM), so MotlySCL cleanly plays SoundCloud's **official 30-second preview** with a clear amber **`PREVIEW 30S`** badge instead of failing.
- **Zero-Deadlock Instant Seek & Resilient Audio Recovery:** Pre-append decoder seeking (`64 KB` disk cache buffers + non-blocking `#EXTINF` HLS segment jumps, HTTP `206` Range offsets, and Ogg page re-sync) completely eliminates audio deadlocks and permanent mute states across seeks and device switches.
- **Artist Profiles, User Search & Liquid Glass UI:** Click any artist name across track rows, bottom player bar, Now Playing, or playlists to inspect their full Creator Profile (`Popular`, `Tracks`, `Playlists & Albums`, `Likes`, `Follow`), toggle `Tracks | Artists & Users` search, and enjoy frameless floating glass islands (`20px`/`22px` radii) over an animated 3-color cover-extracted backdrop with Unicode NFC support.
- **Zero-Spin System Tray & Working-Set Trim:** Driven strictly by `ControlFlow::Wait`/`WaitUntil` with a dedicated headless background playback controller for auto-advance, global Windows Media Keys (SMTC), and tray controls. Minimizing to the tray parks the UI event loop completely, releases transient GPU artwork/backdrop/icon textures, and trims the Windows working set (`K32EmptyWorkingSet`).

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

## Features

| Category | Capabilities |
| :--- | :--- |
| **Audio Engine** | Streaming disk cache (`64 KB` I/O buffers), AAC 256kbps/160kbps (non-DRM tier streams; **partial Go+**: Widevine/PlayReady CENC tracks play 30s official preview with `PREVIEW 30S` badge), MP3, pure-Rust Ogg Opus, AES-128-CBC HLS & MPEG-TS PES audio extraction, lock-free pre-append async seek, bounded 28-entry LRU artwork cache, resilient WASAPI recovery |
| **DSP & Controls** | 10-band graphic equalizer (`31 Hz`–`16 kHz`) with Auto-Headroom anti-clip and 8 presets, live `cpal` output device switcher, playback speed (`0.50x`–`2.00x`), Shuffle, Repeat Off/All/One |
| **Library, Search & Profiles** | Track & **Artists / Users** search with pagination, full **Artist Profile** view (`Popular`, `Tracks`, `Playlists & Albums`, `Likes`, Follow toggle), Liked Tracks with instant filter and Like/Unlike sync, Playlists grid and shared detail hero, editable playback Queue |
| **Appearance & Language** | Bilingual interface (**English** default / **Tiếng Việt** live switcher), Liquid Glass floating islands (`20px`/`22px` radii, specular rims, smooth transitions), animated 3-color drifting cover backdrop (`Live Backdrop`), Static Cover Blur, Ambient Glow, Solid Dark, brightness slider, Dynamic cover-extracted or fixed accent colors, Compact/Cozy row density, frameless titlebar |
| **Windows Integration** | Zero-spin System Tray (`ControlFlow::Wait`, GPU texture release & working-set trim on hide) with minimize-on-close, global hardware Media Keys & Windows SMTC overlay, custom embedded `.exe` icon, portable `config.json` mode, automatic `crash.log` diagnostics |

---

## Quick Start

1. Download `motly-scl.exe` from the [Latest Release](https://github.com/motly-suana/MotlySCL/releases/latest) (single portable Windows x64 MSVC executable, no installer required — verify with `SHA256SUMS.txt` or inspect the [VirusTotal Report](https://www.virustotal.com/gui/file/9489b3900db418d0ab7fed99daea2def17c4676ba38845fea083bdc41bb9b7dc)).
2. Run `motly-scl.exe`. You can search and play public tracks immediately, or sign in to sync your Liked Tracks, Playlists, and non-DRM stream quality supported by your SoundCloud account (**partial Go+**: non-DRM Go+ HQ 256kbps streams play in full; Widevine/PlayReady CENC DRM tracks play their 30s official preview with a `PREVIEW 30S` badge).

### Signing In (Browser-Guided Login & Motly Auth API)

Open **Settings -> Account & General** (or click **Sign in with SoundCloud** from Liked Tracks / Playlists) and pick the tab matching your browser:

1. **Chrome / Edge / Brave & All Browsers (Recommended):** Click **Sign in with SoundCloud (Browser Allow)** to authorize via Motly's primary OAuth 2.1 + PKCE gateway (`https://motlysuana.org`, with automatic fallback — or click **Use Backup Auth Server** manually if needed).
2. **Firefox / Zen / LibreWolf / Floorp / Waterfox:** Click **Auto-Import Firefox / Zen Cookie** to safely copy and read your active `oauth_token` without locking the browser.
3. **Manual Token (`oauth_token` / Smart Paste via F12):** Log in at [soundcloud.com](https://soundcloud.com), press `F12` -> **Application** (Chrome/Edge) or **Storage** (Firefox) -> **Cookies**, copy `oauth_token` (or paste any Cookie header / cURL / JSON snippet), and click **Sign In**.

Your credentials are saved locally in `%APPDATA%\MotlySCL\MotlySCL\config\config.json` (or beside `motly-scl.exe` if you create an empty `config.json` next to the binary for portable mode).

---

## Privacy & Security

MotlySCL is built to be auditable end-to-end across both the desktop client and the optional OAuth gateway — see the full **[Security Policy (`SECURITY.md`)](SECURITY.md)** for our complete trust-boundary and outbound-network inventory and private vulnerability reporting:

- **How `motlysuana.org` (Motly Auth API) works — 100% Open Source:**
  - SoundCloud's OAuth 2.1 + PKCE `Authorization Code` flow requires an app `client_secret` during code exchange and token refresh, so a lightweight gateway handles that exchange without ever embedding app secrets in the desktop binary.
  - The gateway source is completely public under the GPL-3.0 license at [`motly-suana/motly-auth-api`](https://github.com/motly-suana/motly-auth-api) (pure Go standard library `net/http`, zero external frameworks).
  - **No token/query logging & strict headers:** Access/refresh tokens and URL query strings (OAuth `code`/`state`) are never written to access logs, responses enforce `Cache-Control: no-store` and `Referrer-Policy: no-referrer`, outbound requests enforce strict SoundCloud host allowlists (SSRF protection), and `GET /tracks/{urn}/stream` returns an HTTP `302` directly to SoundCloud's CDN so audio bytes never transit `motlysuana.org`.
  - **Encrypted sessions & instant revocation:** OAuth tokens needed for session refresh are sealed at rest with **AES-256-GCM**, bound to an opaque random `session_id` (and strictly host-pinned so `motlysuana.org` sessions are never sent to backup hosts), and deleted server-side immediately via `POST /auth/logout` when you sign out. You can also self-host `motly-auth-api` with Docker or Fly.io.
- **Zero-Intermediary Mode (Direct SoundCloud Only):** If you prefer not to touch any OAuth gateway at all, use **Firefox / Zen Auto-Import** or paste your `oauth_token` directly (`F12` / Smart Paste). In direct-token mode, MotlySCL connects directly to SoundCloud (`soundcloud.com`, `api-v2.soundcloud.com`, and SoundCloud CDN hosts) over `rustls` TLS and never calls `motlysuana.org`.
- **Outbound Network Transparency:** MotlySCL includes **zero telemetry, zero crash-reporting uploaders, zero background auto-updaters, and zero external audio downloaders**. Audio streaming connects strictly to official SoundCloud endpoints (plus your selected OAuth gateway when signed in via 1-click Browser Allow).
- **Local Token Encryption (`Windows DPAPI`):** On Windows, `oauth_token` and `oauth_session_id` persisted in `config.json` are automatically sealed at rest via **Windows DPAPI** (`CryptProtectData` with `CRYPTPROTECT_UI_FORBIDDEN`, `dpapi:v1:` format) bound to your current Windows user account, with transparent DPAPI sealing for any plaintext config fields.

---

## Roadmap to v2.0

Inspired by leading native desktop music players like [`ytm-rs`](https://github.com/grapedjuice/ytm-rs) and [`soundcloud_mod`](https://github.com/LazerProOk1/soundcloud_mod):

### `v1.7` — Security, Rich Presence & Compact Mode
- [x] **Windows DPAPI Token Encryption (`v1.7.0` / `v1.7.1`):** Encrypt stored `oauth_token` and `oauth_session_id` in `config.json` via **Windows DPAPI** (`CryptProtectData`) bound to the current Windows user (`Secret Service` / Keychain tracked alongside Unix builds in `v1.8`). Native Windows MSVC CI release builds + `PREVIEW 30S` handling for Widevine CENC Go+ previews shipped in `v1.7.1`.
- [ ] **Discord Rich Presence & Last.fm / ListenBrainz Scrobbling:** Live Discord track status (cover art, artist, elapsed/remaining timestamps) and opt-in playback scrobbling.
- [ ] **Compact Mini Player & Remappable Hotkeys:** Always-on-top mini bar / hover corner pill (`Ctrl+M`) and customizable global shortcuts in Settings.

### `v1.8` — Linux & macOS Cross-Platform Releases
- [ ] **Native Linux Builds (`AppImage`, `.deb`, `.rpm`):** X11 & Wayland support on the pure Rust `egui`/`winit`/`glutin`/`cpal` stack (zero WebKitGTK), **MPRIS D-Bus** media controls, and `StatusNotifierItem` tray integration.
- [ ] **Native macOS Builds (`.app` Universal):** Menu bar tray controls and native `MPNowPlayingInfoCenter` hardware media key support.
- [ ] **Opt-In Update Checker:** Non-intrusive release badge inside **About** checking GitHub Releases only when enabled.

### `v1.9` — Playback Depth, Offline Library & Lyrics
- [ ] **Gapless Playback, Crossfade & Loudness Normalization:** Next-track prefetch for zero-gap transitions, smooth track-end crossfade, ReplayGain / EBU R128 normalization, A-B loop repeat, and Sleep Timer.
- [ ] **Queue & Playlist Management + Offline Cache:** Drag-and-drop queue/playlist reordering, pinned sidebar playlists, custom playlist covers, and one-click offline caching for Liked Tracks & Playlists.
- [ ] **Synced Lyrics (`LRCLib`) & Audio Visualizer:** Time-synced / karaoke lyrics view and optional low-CPU GPU spectrum/waveform visualizer in Now Playing.

### `v2.0` — Discovery, Theme Engine & Ecosystem
- [ ] **Personalized Feed, Charts & Autoplay Radio:** Genre trending charts, personalized discovery mixes, and Track / Artist Radio endless autoplay.
- [ ] **Playlist Importer & Custom Theme Engine:** Background track/playlist matching (e.g. Spotify / CSV) plus custom color palettes / `theme.conf` presets and Windows 11 Mica/Acrylic glass modes.
- [ ] **Opt-In In-App Updater & Multi-Language Pack:** Optional one-click updates (Windows & Linux AppImage) and community translations alongside English & Tiếng Việt.

---

## Keyboard Shortcuts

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

MotlySCL uses pure-Rust crates (`rustls-tls`, zero OpenSSL/native-tls dependencies), commits `desktop/Cargo.lock` for reproducible dependency resolution (`--locked`), and supports both native Windows MSVC builds and Linux-to-Windows cross-compilation.

### Build Natively on Windows (MSVC — Official Release Target)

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

---

## Disclaimer

**MotlySCL** (and the optional OAuth gateway [`motly-auth-api`](https://github.com/motly-suana/motly-auth-api) / `motlysuana.org`) is an **independent, unofficial open-source project**. It is **not affiliated with, associated with, endorsed, sponsored, or certified by SoundCloud Global Limited & Co. KG** ("SoundCloud").

All product names, logos, and trademarks — including **SoundCloud** and **SoundCloud Go+** — remain the property of their respective owners and are used strictly to identify service compatibility. MotlySCL only accesses audio streams, official previews, and account endpoints permitted by SoundCloud for your active session; users are solely responsible for complying with SoundCloud's Terms of Use.

---

## License

MotlySCL (`Copyright (C) 2026 Motlysuana`) is released under the **[GNU General Public License v3.0 (GPLv3)](LICENSE)**.

Core SoundCloud API, authentication, and design foundations adapted from [`LazerProOk1/soundcloud_mod`](https://github.com/LazerProOk1/soundcloud_mod) as well as all bundled open-source Rust dependencies (`egui`, `winit`, `rodio`, `symphonia`, `rustls`, `reqwest`, `tokio`, etc.) are attributed with full copyright and license notices in **[`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md)** (generated via `cargo-about`). For security disclosures and threat-model details, see **[Security Policy (`SECURITY.md`)](SECURITY.md)**.
