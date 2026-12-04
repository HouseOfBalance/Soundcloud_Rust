# Security Policy

[English README](README.md) · [Tiếng Việt README](README.vi.md) · [Auth API (`motly-auth-api`)](https://github.com/motly-suana/motly-auth-api) · [GPL-3.0 License](LICENSE) · [Bản tóm tắt Tiếng Việt](#b%E1%BA%A3n-t%C3%B3m-t%E1%BA%AFt-ti%E1%BA%BFng-vi%E1%BB%87t)

MotlySCL takes security, credential isolation, and network transparency seriously across both the native Rust desktop client (`MotlySCL`) and its optional open-source Go OAuth 2.1 gateway (`motlysuana.org` / `motly-auth-api`).

> **Disclaimer:** MotlySCL is an independent open-source project and is **not affiliated with, endorsed, sponsored, or certified by SoundCloud Global Limited & Co. KG**. "SoundCloud" is used solely to describe service compatibility (see [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md) for all bundled dependency notices).

---

## Supported Versions

Security fixes are backported to the latest release branch only. Always verify official Windows binaries against the `SHA256SUMS.txt` published on each GitHub Release.

| Version | Status | Notes |
| :--- | :--- | :--- |
| `1.7.x` | Supported | Current release (`Windows DPAPI` token encryption, `--locked` Cargo builds, `rustls-tls`, direct official SoundCloud playback) |
| `< 1.7.0` | Unsupported | Older releases without DPAPI encryption — please upgrade to the [Latest Release](https://github.com/motly-suana/MotlySCL/releases/latest) |

---

## Reporting a Vulnerability

Please **do not** open a public GitHub issue, discussion, or Reddit comment for an unpatched security vulnerability (especially anything impacting OAuth session handling, credential storage, SSRF boundaries, or remote execution).

- **Preferred Channel (Private):** Submit a confidential report via **[GitHub Private Security Advisories](https://github.com/motly-suana/MotlySCL/security/advisories/new)** (`Security` tab -> `Report a vulnerability`).
- **Scope Covered:**
  - `motly-suana/MotlySCL` (Windows Rust desktop client, HLS/media parsers, config/cookie handling, IPC/local artifacts)
  - `motly-suana/motly-auth-api` & live gateway `https://motlysuana.org` (PKCE OAuth flow, AES-256-GCM session storage, proxy/stream SSRF & rate-limit boundaries)
- **What to Include:**
  1. Target repository / version (`motly-scl.exe` version or commit SHA) and OS version.
  2. Clear reproduction steps or proof of concept.
  3. Expected vs. actual security boundary behavior and impact assessment.
- **Response Target:** Acknowledgement within **48 hours**, followed by severity triage, a coordinated patch, and release attribution (if desired) once the fix is shipped.

---

## Architecture & Trust Boundaries

Every external interaction in MotlySCL is inspectable in source code:

### 1. Zero Telemetry & Pure-Rust TLS Transport
- MotlySCL contains **no analytics SDKs, no telemetry beacons, no remote crash uploaders, and no silent background auto-updater**.
- Unhandled panic diagnostics are written locally only to `crash.log` inside the application configuration directory (`%APPDATA%\MotlySCL\MotlySCL\config\` or beside `motly-scl.exe` in portable mode).
- All HTTPS networking (`desktop/Cargo.toml`) uses `reqwest` with **`rustls-tls`** (pure-Rust TLS + system/WebPKI verification) — zero OpenSSL or `native-tls` C dependencies.
- `SoundCloudClient` (`desktop/src/api/mod.rs`) separates authenticated API requests (`http`) from media/CDN requests (`media_http`, `no_redirect_http`) so SoundCloud `Origin`/`Referer` headers and auth tokens are isolated from downstream CDN downloads.

### 2. Authentication Modes & `motlysuana.org` (`motly-auth-api`) Threat Model

You have **full control** over whether MotlySCL ever contacts an OAuth gateway:

| Sign-In Mode | Talks to `motlysuana.org`? | Credential Stored Locally | How It Works |
| :--- | :--- | :--- | :--- |
| **Manual Token (`F12` / Smart Paste)** | **No** | `oauth_token` | Connects directly from your PC to `api-v2.soundcloud.com` & SoundCloud CDNs over TLS |
| **Firefox / Zen / LibreWolf Import** | **No** | `oauth_token` | Copies `cookies.sqlite` to a temporary file (`motly_sc_cookies_<pid>.tmp`), extracts `oauth_token` read-only, deletes the temp copy immediately, and talks directly to SoundCloud |
| **1-Click Browser Allow (`motlysuana.org`)** | **Yes** (or self-hosted) | `oauth_session_id` + `oauth_api_host` | Uses OAuth 2.1 Authorization Code + PKCE (`motly-auth-api` GPL-3.0 open-source Go server) |

#### How `motlysuana.org` Handles Credentials
SoundCloud's OAuth 2.1 Authorization Code + PKCE grant requires `SC_CLIENT_SECRET` on the server during code exchange and single-use refresh token rotation so app secrets are never compiled into client binaries.

- **100% Open Source & Auditable:** Full Go source code (pure standard library `net/http`, zero external frameworks) is public at [`motly-suana/motly-auth-api`](https://github.com/motly-suana/motly-auth-api) under the GPL-3.0 License and can be self-hosted via Docker or Fly.io.
- **No Token or Query Logging (`internal/httpapi/middleware.go`):** Access tokens, refresh tokens, and URL query strings (which carry OAuth `code`/`state`) are never written to access logs. Only HTTP method, path, status code, and latency are logged.
- **Hardened HTTP Headers:** API endpoints enforce `Cache-Control: no-store`, `X-Content-Type-Options: nosniff`, `X-Frame-Options: DENY`, `Referrer-Policy: no-referrer`, and strict Content Security Policy (`default-src 'none'`).
- **Encrypted Token Storage & Instant Revocation (`internal/store/crypt.go`, `auth.go`):** OAuth access and single-use refresh tokens required to maintain sessions are sealed at rest with **AES-256-GCM** (random per-record nonce) and mapped to an opaque `session_id`. Signing out calls `POST /auth/logout` with `x-session-id` to delete the session server-side immediately.
- **Zero Audio Bandwidth Proxying & SSRF Guards (`internal/httpapi/stream.go`, `proxy.go`):** Track/user URNs are strictly regex-validated (`^soundcloud:(tracks|users):\d{1,20}$`), upstream hosts are locked to SoundCloud API endpoints, and `GET /tracks/{urn}/stream` responds with an HTTP `302 Found` directly to SoundCloud's signed CDN URL — audio bytes never transit `motlysuana.org`.
- **Host Pinning (`desktop/src/config.rs`, `desktop/src/api/mod.rs`):** `normalize_oauth_api_host` and `resolve_session_hosts` pin `motlysuana.org` sessions strictly to `https://motlysuana.org` so `x-session-id` headers can never be sent to fallback or untrusted hosts.

### 3. Complete Outbound Network Inventory

| Destination | When Used | Purpose |
| :--- | :--- | :--- |
| `soundcloud.com`, `api-v2.soundcloud.com`, `a-v2.sndcdn.com` | Always | Public track search, `client_id` resolution, account library, likes/playlists, artist profiles |
| SoundCloud media & artwork CDNs (`*.sndcdn.com`, `*.soundcloud.cloud`, etc.) | Always | Audio streaming and album/avatar artwork fetching |
| `motlysuana.org` | Only in **1-Click Browser Allow** / active OAuth session mode | OAuth 2.1 + PKCE session setup, refresh, library wrapper, `302` CDN resolution |
| Optional backup OAuth hosts (`api.scdinternal.site`, `api.scnative.space`) | Only if you manually click **Use Backup Auth Server** or `motlysuana.org` fails at initial login | Backup OAuth gateway (strictly isolated; `motlysuana.org` sessions never leak to backup hosts) |

> **Official Playback & Preview Policy:** Audio streaming connects strictly to SoundCloud's own official APIs and CDNs — with zero third-party audio sources or external media downloaders. Because native Rust intentionally includes no proprietary Widevine/PlayReady browser CDM, tracks encrypted with CENC DRM fall back solely to SoundCloud's own **official 30-second unencrypted preview** (`PREVIEW 30S` indicator, never cached permanently to disk).

---

## Security Controls & Architecture Guarantees

1. **Windows DPAPI Local Credential Encryption (`desktop/src/platform/secrets.rs`, `config.rs`):**
   - On Windows (`v1.7.0+`), `oauth_token` and `oauth_session_id` written to `config.json` are encrypted at rest using **Windows DPAPI** (`CryptProtectData` with `CRYPTPROTECT_UI_FORBIDDEN`, serialized as `dpapi:v1:<base64>`) bound to the current Windows user account.
   - Plaintext buffers decrypted into memory are explicitly zeroized via volatile writes before `LocalFree`, and any unencrypted token fields are automatically sealed into DPAPI format on startup. Non-sensitive UI preferences and public `client_id` remain readable JSON, and unreadable DPAPI blobs (e.g., if `config.json` is moved to a different Windows user/PC) clear cleanly rather than crashing.
2. **Reproducible Dependency Locking (`desktop/Cargo.lock`, `--locked`):**
   - `desktop/Cargo.lock` is committed in git and enforced in both CI (`ci.yml`) and release builds (`release.yml`) via `--locked`.
3. **Media Codec & Playlist Isolation:**
   - Standard SoundCloud `cbc-encrypted-hls` streams are decrypted in pure Rust (`desktop/src/api/hls_crypto.rs`). All audio decoding runs with `panic = "unwind"` wrapped in `PanicSafeSource` (`catch_unwind`) to isolate malformed media frames.

---

## Release Integrity Verification

Every Windows release publishes `SHA256SUMS.txt` alongside `motly-scl.exe`. Verify locally in PowerShell before running:

```powershell
Get-FileHash .\motly-scl.exe -Algorithm SHA256
Get-Content .\SHA256SUMS.txt
```

- **Latest `v1.7.1` MSVC Binary (`10,563,072` bytes):** `9489b3900db418d0ab7fed99daea2def17c4676ba38845fea083bdc41bb9b7dc` ([VirusTotal Report](https://www.virustotal.com/gui/file/9489b3900db418d0ab7fed99daea2def17c4676ba38845fea083bdc41bb9b7dc))

---

<a id="bản-tóm-tắt-tiếng-việt"></a>
## Bản tóm tắt Tiếng Việt

- **Báo cáo lỗ hổng bảo mật riêng tư:** Vui lòng không mở Issue công khai. Hãy gửi báo cáo mật qua **[GitHub Private Security Advisories](https://github.com/motly-suana/MotlySCL/security/advisories/new)** (tab **Security → Report a vulnerability**), phản hồi trong vòng **48 giờ**.
- **Không Telemetry & Thuần `rustls` TLS:** MotlySCL không chứa analytics, không gửi báo cáo lỗi ngầm (`crash.log` chỉ lưu cục bộ trên máy) và không tự cập nhật nền.
- **Minh bạch máy chủ `motlysuana.org` ([`motly-auth-api`](https://github.com/motly-suana/motly-auth-api) GPL-3.0 Open Source):**
  - Chỉ dùng khi đăng nhập 1-click **Browser Allow** (để giữ `SC_CLIENT_SECRET` phía server theo chuẩn OAuth 2.1 + PKCE). Gateway không ghi log token hay query string, trả header `Cache-Control: no-store` & `Referrer-Policy: no-referrer`, mã hóa token nghỉ bằng **AES-256-GCM**, chặn SSRF, xóa phiên ngay qua `POST /auth/logout` và trả HTTP `302` thẳng về CDN của SoundCloud.
  - Phiên của `motlysuana.org` được khóa cứng theo host (`resolve_session_hosts`) để không bao giờ gửi nhầm sang máy chủ dự phòng.
  - Muốn **không qua bất kỳ máy chủ trung gian nào**: dùng tab **Firefox / Zen Auto-Import** hoặc **Manual Token (F12)** — ứng dụng sẽ kết nối trực tiếp tới `api-v2.soundcloud.com`.
- **Kiểm soát bảo mật từ `v1.7.0` / `v1.7.1`:**
  - `oauth_token` và `oauth_session_id` trong `config.json` trên Windows được **mã hóa khi lưu trữ bằng Windows DPAPI** (`CryptProtectData`, gắn với tài khoản Windows hiện tại) và tự động chuyển đổi minh bạch từ cấu hình cũ.
  - **Phát trực tiếp từ nguồn SoundCloud chính thức:** Ứng dụng chỉ tải và phát âm thanh từ API và CDN chính thức của SoundCloud (các bài khóa Widevine/PlayReady CENC phát thử **bản 30s chính chủ** kèm nhãn `PREVIEW 30S` và không lưu vào cache vĩnh viễn).
  - `desktop/Cargo.lock` được commit trong repository và mọi pipeline CI / Release đều build với `--locked` (bản phát hành Windows biên dịch native bằng MSVC `windows-latest` từ `v1.7.1`, SHA-256 `9489b3900db418d0ab7fed99daea2def17c4676ba38845fea083bdc41bb9b7dc` · [VirusTotal](https://www.virustotal.com/gui/file/9489b3900db418d0ab7fed99daea2def17c4676ba38845fea083bdc41bb9b7dc)).
