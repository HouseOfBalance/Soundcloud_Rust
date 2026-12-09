<div align="center">

<img src="desktop/assets/icon.png" alt="MotlySCL" width="84" height="84" />

# MotlySCL (`v2.3`)

**Trình nghe nhạc thuần Native Rust siêu nhẹ cho Windows & Android — phát trực tuyến SoundCloud, tìm kiếm chính thức & Automix Radio từ YouTube Music, nhập playlist Spotify/YouTube không cần API key, hoàn toàn không dùng WebView hay Electron.**

[English](README.md) · [Tiếng Việt](README.vi.md) · [Chính sách Bảo mật (`SECURITY.md`)](SECURITY.md) · [Lộ trình](#l%E1%BB%99-tr%C3%ACnh-ph%C3%A1t-tri%E1%BB%83n) · [Trang chủ](https://motlysuana.org) · [Tải bản phát hành mới nhất](https://github.com/HouseOfBalance/Soundcloud_Rust/releases/latest) · [Mã nguồn Auth API](https://github.com/motly-suana/motly-auth-api)

<p>
  <a href="https://motlysuana.org"><img src="https://img.shields.io/badge/Website-motlysuana.org-FF5C1A?style=for-the-badge&logo=googlechrome&logoColor=white" alt="Trang chủ" /></a>
  <a href="https://github.com/HouseOfBalance/Soundcloud_Rust/releases/latest"><img src="https://img.shields.io/github/v/release/HouseOfBalance/Soundcloud_Rust?style=for-the-badge&color=FF5C1A&label=Ph%C3%A1t%20h%C3%A0nh" alt="Bản phát hành mới nhất" /></a>
  <a href="desktop/Cargo.toml"><img src="https://img.shields.io/badge/Windows-Thu%E1%BA%A7n_Rust_%C2%B7_OpenGL-18161F?style=for-the-badge&logo=rust&logoColor=FF5C1A" alt="Windows Thuần Rust OpenGL" /></a>
  <a href="https://github.com/HouseOfBalance/Soundcloud_Rust/releases/latest"><img src="https://img.shields.io/badge/Android_7.0%2B-Rust_JNI_%C2%B7_Kh%C3%B4ng_WebView-3DDC84?style=for-the-badge&logo=android&logoColor=18161F" alt="Android 7.0+ Thuần Rust JNI" /></a>
  <a href="#%C4%91o-%C4%91%E1%BA%A1c-hi%E1%BB%87u-n%C4%83ng--m%E1%BB%A9c-chi%E1%BA%BFm-t%C3%A0i-nguy%C3%AAn"><img src="https://img.shields.io/badge/RAM-5.2_MB_%E1%BA%A8n_%C2%B7_%3C80_MB_M%E1%BB%9F-10B981?style=for-the-badge" alt="5.2 MB RAM khay hệ thống · Dưới 80 MB khi mở" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/Gi%E1%BA%A5y_ph%C3%A9p-GPL--3.0-5B62E8?style=for-the-badge" alt="Giấy phép GPL-3.0" /></a>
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
  <img src="docs/showcase-hero.png" alt="MotlySCL Showcase — Thư viện, Now Playing, Hồ sơ Nghệ sĩ và Equalizer 10 dải" width="100%" />
</p>

## Đo đạc hiệu năng & Mức chiếm tài nguyên

| | **MotlySCL (`v2.3.3`)** | SoundCloud Web (Tab trình duyệt) | Ứng dụng Electron / WebView |
| :--- | :--- | :--- | :--- |
| **RAM (Thu nhỏ xuống Khay hệ thống, Windows)** | **5.2 MB** (`0%` CPU) | Tiến trình trình duyệt vẫn chạy nền | Runtime Chromium / WebView2 vẫn thường trực |
| **RAM (Khi mở cửa sổ / Phát nhạc)** | **Dưới 80 MB** (thường `35–78 MB`) | Nguyên tab trình duyệt + JS VM + media stack | Tiến trình trình duyệt nhúng + âm thanh |
| **Bản Windows Native** | **1 tệp `motly-scl.exe` Portable duy nhất** (`~10 MiB`, OpenGL 3.3 / hạ cấp 2.1) | Cần có trình duyệt | Bộ cài kèm runtime đầy đủ |
| **Bản Android Native (`API 24+`)** | **`motly-scl-android-universal.apk`** (`5.7 MB`), **`arm64-v8a`** (`3.9 MB`) & **`armeabi-v7a`** (`3.5 MB`, máy 32-bit yếu) | Tab trình duyệt di động | Bọc WebView / hybrid runtime |
| **Chạy nhân trình duyệt / WebView bên trong** | **Không** (Thuần Rust OpenGL trên Windows · Native Android Views + Rust JNI trên Android) | Có | Có |

| Trạng thái | Ảnh chụp thực tế Windows Task Manager |
| :--- | :--- |
| **Ẩn xuống Khay hệ thống** (`5.2 MB` · `0%` CPU) | <img src="docs/ram-tray.png" alt="Mức RAM MotlySCL khi ẩn xuống khay hệ thống: 5.2 MB, 0% CPU" width="686" /> |
| **Đang phát nhạc** (`35.2 MB` tĩnh · `< 80 MB` đỉnh khi cuộn UI) | <img src="docs/ram-playing.png" alt="Mức RAM MotlySCL khi đang phát nhạc: 35.2 MB (dưới 80 MB khi mở cửa sổ), 0% CPU" width="685" /> |

<sub><b>Ghi chú:</b> Ảnh đo RAM & CPU trên được chụp trực tiếp qua Windows Task Manager trên <b>Windows 11 Pro PC</b>. Toàn bộ tệp phát hành Windows (<code>motly-scl.exe</code>) và Android đã ký số (<code>motly-scl-android-*.apk</code>) đi kèm bảng băm <code>SHA256SUMS.txt</code> tại <a href="https://github.com/HouseOfBalance/Soundcloud_Rust/releases/latest">GitHub Releases</a>.</sub>

---

## Tổng quan

MotlySCL (`v2.2`) là trình nghe nhạc siêu nhẹ xây dựng xoay quanh lõi thuần Rust — phát hành đồng thời cho **Windows Desktop** (1 tệp `.exe` độc lập dùng `winit` + `glutin` + `egui_glow`/`egui`, `rodio`/`symphonia`, `rustls`) và **Android Native 7.0+ (`API 24+`)** (nhân `Rust JNI` dùng chung + giao diện Kotlin/Android Views siêu nhẹ + dịch vụ phát nền phần cứng dual-`MediaPlayer` `MediaSessionCompat`, hỗ trợ cả `arm64-v8a` 64-bit lẫn `armeabi-v7a` 32-bit chỉ `3.5–3.9 MB`). Cả hai phiên bản đều loại bỏ hoàn toàn Electron, Chromium và WebView.

- **Tìm kiếm chính thức YouTube Music, Automix Radio & Nhập link Spotify/YouTube:** Chuyển đổi linh hoạt giữa **YouTube Music Official Search** (ưu tiên bản thu gốc chính thức) và tìm kiếm SoundCloud gốc; tự động nối bài vô tận bằng **YouTube Music Automix Radio** kết hợp hồ sơ hành vi cục bộ **`TasteProfile` kiểu Spotify** (phạt điểm khi chuyển bài sớm `<20s`) và **Bộ khử trùng bài Cover chuẩn hóa (Anti-Cover Canonical Song Deduplicator)** giúp lọc trùng các bản cover/karaoke/sped-up; đồng thời dán trực tiếp mọi link **Spotify hoặc YouTube / YouTube Music** (Playlist, Album, Track) để nhập ngay không cần API key.
- **Smart Crossfade kiểu Apple, Giữ cao độ WSOLA & Chuỗi DSP thuần Rust:** Trang bị **Apple-Style Smart Crossfade** (tự cắt khoảng lặng đầu/cuối bài bằng RMS Silence Trim + tự động cắt dải trầm bài cũ bằng Outgoing Bass-Swap để tiếng trống không dẫm nhau), **WSOLA Lock-Pitch Time-Stretch** (`0.50x`–`2.00x`, hỗ trợ cả khóa cao độ lẫn kiểu `Nightcore` / `Slowed`), **Equalizer 10 dải** kèm **Custom EQ Presets** và Auto-Headroom chống vỡ tiếng, **Chuẩn hóa âm lượng (Loudness Normalization)**, **Gapless Playback**, và **Hẹn giờ tắt (Sleep Timer)**.
- **Lá chắn chặn Quảng cáo, Bài tài trợ & Lọc Preview thuần Rust:** Bộ lọc luồng HLS không khóa (`#EXT-X-CUE-OUT` / interstitial HLS ad-pod stripper) tự bóc tách quảng cáo chèn giữa luồng và bài quảng bá API ngay trước tầng giải mã, đi kèm tùy chọn **Ẩn bài nghe thử Go+ 30 giây**. Các luồng không khóa DRM (MP3, Ogg Opus thuần Rust, AAC `256kbps`/`160kbps`, AES-128-CBC `encrypted-hls`) được phát trọn vẹn; bài khóa Widevine/PlayReady CENC DRM hiển thị nhãn vàng **`PREVIEW 30S`** rõ ràng.
- **Lời bài hát Karaoke đồng bộ, Thanh tua Waveform & Lưu Offline:** Hiển thị **Lời bài hát Karaoke chạy theo thời gian thực (`LRCLib`)**, **Thanh tua sóng âm (Waveform Seekbar)**, **Ảnh bìa Now Playing HD `500×500`**, **Ghim tải nhạc nghe Offline (Pinned Offline Downloads)**, **Kéo thả sắp xếp hàng đợi (Drag-and-Drop Queue)**, **Chỉnh sửa Playlist**, **Lịch sử nghe (History)** và **Khôi phục phiên nghe (Session Restore)**.
- **Tối ưu đặc biệt cho Máy yếu (Potato-PC) & Điện thoại đời cũ:** Tự động bật **`Low-Spec Mode`** trên máy `<3 GiB` RAM, `<=2` nhân CPU hoặc card đồ họa **OpenGL 2.1** đời cũ; giao diện co giãn mượt từ màn hình **netbook `640×440`** và **`720p`**; tương thích tần số lấy mẫu **`8kHz..192kHz`** (tai nghe Bluetooth HFP rảnh tay đến DAC phòng thu) kèm tự khôi phục khi rút/cắm thiết bị; nạp sẵn font dự phòng cho bản Windows rút gọn Tiny10 & chữ CJK; System Tray `0%` CPU (`ControlFlow::Wait` + `K32EmptyWorkingSet`) và bản Android `arm64-v8a` + `armeabi-v7a` 32-bit giải mã phần cứng.

---

## Hình ảnh giao diện tổng quan

Tổng hợp 4 khu vực chính trong cùng không gian **Liquid Glass** — **Thư viện & Playlists**, **Hồ sơ Nghệ sĩ xác minh**, **Equalizer 10 dải**, và **Cài đặt Tài khoản & Khay hệ thống**:

<p align="center">
  <img src="docs/showcase-features.png" alt="Tổng hợp giao diện MotlySCL — Thư viện, Hồ sơ Nghệ sĩ, Equalizer 10 dải, Tài khoản và Khay hệ thống" width="100%" />
</p>

<details>
<summary>Xem từng ảnh chi tiết ở độ phân giải gốc</summary>

- **Thư viện & Liked Tracks:** [docs/preview-library.png](docs/preview-library.png)
- **Màn hình Now Playing & Up Next:** [docs/preview-nowplaying.png](docs/preview-nowplaying.png)
- **Trang Hồ sơ Nghệ sĩ:** [docs/preview-profile.png](docs/preview-profile.png)
- **Bộ cân bằng Equalizer 10 dải:** [docs/preview-equalizer.png](docs/preview-equalizer.png)

</details>

---

## Tính năng chính (`v2.2`)

| Nhóm tính năng | Chi tiết |
| :--- | :--- |
| **Khám phá, Radio & Nhập Playlist** | **Tìm kiếm chính thức YouTube Music** & **Automix Radio**, hồ sơ gu nhạc hành vi **`TasteProfile` kiểu Spotify** (phạt điểm khi skip `<20s`), **Bộ lọc chống trùng bài Cover (`Anti-Cover Deduplicator`)**, **Nhập link Playlist/Album/Track từ Spotify & YouTube** không cần API key, trang Home Stream & Bảng xếp hạng Trending Charts, trang **Hồ sơ Nghệ sĩ** đầy đủ (`Popular`, `Tracks`, `Playlists & Albums`, `Likes`, `Follow`) |
| **Chặn Quảng cáo & Lọc Preview** | Lá chắn thuần Rust bóc tách đoạn quảng cáo **`#EXT-X-CUE-OUT` / interstitial HLS**, lọc mục tài trợ API, tùy chọn **ẩn bài nghe thử Go+ 30 giây**, và gắn nhãn **`PREVIEW 30S`** minh bạch cho bài khóa Widevine/PlayReady CENC DRM |
| **Bộ phát âm thanh & Chuyển bài thông minh** | **Apple-Style Smart Crossfade** (cắt lặng đầu/cuối RMS Silence Trim + cắt trầm bài cũ Per-Player Outgoing Bass-Swap), nạp trước **Gapless**, đệm đĩa streaming (`64 KB`), AAC `256kbps`/`160kbps` (Go+ không DRM), MP3, Ogg Opus thuần Rust, AES-128-CBC `encrypted-hls` & MPEG-TS PES, tua bất đồng bộ không khóa tiếng, hỗ trợ **`8kHz..192kHz`** cho Bluetooth HFP / studio DAC & tự nối lại WASAPI |
| **DSP, Karaoke Lyrics & Now Playing** | **WSOLA Lock-Pitch Time-Stretch** (`0.50x`–`2.00x`, giữ cao độ hoặc `Nightcore` / `Slowed`), **Equalizer 10 dải** (`31 Hz`–`16 kHz`) kèm Auto-Headroom + **Custom EQ Presets**, **Chuẩn hóa âm lượng (Loudness Normalization)**, **Hẹn giờ tắt (Sleep Timer)**, **Lời bài hát Karaoke đồng bộ (`LRCLib`)**, **Thanh tua Waveform**, **Ảnh bìa HD `500×500`** |
| **Thư viện, Hàng đợi & Nghe Offline** | **Ghim tải nhạc Offline (Pinned Offline Downloads)**, **Kéo thả sắp xếp Queue**, **Chỉnh sửa Playlist** (tạo/đổi tên/sắp xếp/thêm/xóa bài), **Khôi phục phiên nghe (Session Restore)**, **Lịch sử nghe (History)**, lọc nhanh & đồng bộ Liked Tracks |
| **Tương thích Máy yếu & Đa thiết bị** | **Windows Native (`motly-scl.exe`)** + **Android Native (`Android 7.0+`, `universal` / `arm64-v8a` / 32-bit `armeabi-v7a`, không WebView)**, tự nhận diện **`Low-Spec Mode`** (`<3 GiB` RAM / `<=2` nhân / hạ cấp **OpenGL 2.1**), giao diện co giãn **`640×440` netbook & `720p`**, font dự phòng Tiny10/CJK, song ngữ **English / Tiếng Việt** tức thì, System Tray `0%` CPU & phím Media SMTC |

---

## Hướng dẫn sử dụng nhanh

Tải bản dựng chính thức mới nhất tại **[GitHub Releases (`HouseOfBalance/Soundcloud_Rust`)](https://github.com/HouseOfBalance/Soundcloud_Rust/releases/latest)** và đối chiếu mã băm trong `SHA256SUMS.txt`:

### Windows Desktop (`motly-scl.exe`)
1. Tải **`motly-scl.exe`** (một tệp chạy Windows x64 MSVC Portable duy nhất — không cần cài đặt hay WebView2).
2. Mở `motly-scl.exe`. Bạn có thể tìm nhạc qua **YouTube Music** hoặc **SoundCloud**, dán link **Spotify / YouTube** bất kỳ để nhập playlist/bài hát, hoặc đăng nhập để đồng bộ Liked Tracks, Playlists và luồng chất lượng cao trên tài khoản SoundCloud.

### Android (`Android 7.0+` / `API 24+`, Không dùng WebView)
1. Tải tệp APK đã ký số phù hợp với điện thoại của bạn tại **[Bản phát hành mới nhất](https://github.com/HouseOfBalance/Soundcloud_Rust/releases/latest)**:
   - **`motly-scl-android-arm64-v8a.apk`** (`~3.9 MB`) — Bản gọn nhẹ khuyên dùng cho hầu hết điện thoại Android 64-bit hiện nay.
   - **`motly-scl-android-armeabi-v7a.apk`** (`~3.5 MB`) — Bản chuyên biệt tối ưu cho điện thoại 32-bit đời cũ hoặc máy RAM thấp.
   - **`motly-scl-android-universal.apk`** (`~5.7 MB`) — Bản gộp đa kiến trúc cài được trên mọi thiết bị ARM.
2. Mở tệp `.apk` trên máy để cài đặt và nghe nhạc trực tiếp với nhân phân giải Rust JNI + trình phát nền phần cứng dual-`MediaPlayer` cùng điều khiển `MediaSession` trên màn hình khóa/Bluetooth.

### Đăng nhập (Phân theo trình duyệt & Motly Auth API)

Vào **Settings -> Account & General** (hoặc bấm **Sign in with SoundCloud**) và chọn phương thức thuận tiện nhất:

1. **Đăng nhập 1-click qua trình duyệt (Khuyên dùng trên Chrome / Edge / Brave / Điện thoại):** Xác thực qua cổng OAuth 2.1 + PKCE mã nguồn mở `https://motlysuana.org` (tự động chuyển đổi sang máy chủ dự phòng khi cần).
2. **Firefox / Zen / LibreWolf / Floorp / Waterfox (Desktop):** Bấm **Auto-Import Firefox / Zen Cookie** để đọc bản sao tạm an toàn lấy `oauth_token` mà không khóa trình duyệt.
3. **Nhập Token thủ công (`oauth_token` / Smart Paste qua F12):** Đăng nhập [soundcloud.com](https://soundcloud.com), sao chép `oauth_token` trong Cookies (hoặc dán nguyên chuỗi Cookie / cURL / JSON) rồi bấm **Sign In**.

Trên Windows, cấu hình được lưu tại `%APPDATA%\MotlySCL\MotlySCL\config\config.json` (hoặc ngay cạnh `motly-scl.exe` nếu bạn tạo tệp `config.json` rỗng cùng thư mục để chạy chế độ Portable).

---

## Quyền riêng tư & Bảo mật

MotlySCL được thiết kế minh bạch để cộng đồng kiểm chứng toàn diện từ ứng dụng Windows, ứng dụng Android tới cổng xác thực OAuth — xem chi tiết tại **[Chính sách Bảo mật (`SECURITY.md`)](SECURITY.md)**:

- **Cơ chế hoạt động của `motlysuana.org` (Motly Auth API) — Mã nguồn mở 100%:**
  - Luồng SoundCloud OAuth 2.1 + PKCE yêu cầu `SC_CLIENT_SECRET` khi đổi mã xác thực và làm mới refresh token, nên gateway đảm nhiệm bước này để không bao giờ phải nhúng secret vào tệp `.exe` hay `.apk`.
  - Mã nguồn gateway công khai theo giấy phép GPL-3.0 tại [`motly-suana/motly-auth-api`](https://github.com/motly-suana/motly-auth-api) (viết thuần thư viện chuẩn Go `net/http`).
  - **Không ghi log token/query & chống SSRF:** Không bao giờ ghi access/refresh token hay query string OAuth vào log; áp dụng `Cache-Control: no-store` và `Referrer-Policy: no-referrer`; khóa allowlist tên miền SoundCloud; và `GET /tracks/{urn}/stream` trả HTTP `302` thẳng về CDN của SoundCloud nên dữ liệu âm thanh không đi qua `motlysuana.org`.
  - **Mã hóa phiên & thu hồi tức thì:** Token làm mới phiên được mã hóa bằng **AES-256-GCM**, khóa cứng theo host và xóa ngay lập tức qua `POST /auth/logout` khi đăng xuất.
- **Chế độ kết nối trực tiếp (Không qua trung gian):** Khi dùng **Auto-Import Firefox / Zen** hoặc dán trực tiếp `oauth_token`, ứng dụng kết nối thẳng tới máy chủ chính thức qua TLS (`rustls`), hoàn toàn không gọi `motlysuana.org`.
- **Minh bạch kết nối mạng:** Không chứa telemetry, không gắn SDK theo dõi, không gửi báo cáo lỗi ngầm và không tự cập nhật nền.
- **Bảo vệ Token cục bộ:** Trên Windows, `oauth_token` và `oauth_session_id` trong `config.json` được mã hóa bằng **Windows DPAPI** (`CryptProtectData`, định dạng `dpapi:v1:`) gắn chặt với tài khoản Windows hiện tại; trên Android, thông tin phiên nằm trong vùng lưu trữ riêng cô lập của ứng dụng.

---

## Lộ trình phát triển

### `v1.7` — Mã hóa Token cục bộ & Chuẩn hóa bản dựng MSVC
- [x] **Mã hóa token bằng Windows DPAPI (`v1.7.0` / `v1.7.1`):** Tự động mã hóa `oauth_token` và `oauth_session_id` bằng **Windows DPAPI** (`CryptProtectData`), hoàn thiện pipeline biên dịch Windows MSVC và gắn nhãn `PREVIEW 30S` cho bài Go+ khóa Widevine CENC.

### `v1.8`–`v1.9` — Smart Crossfade, Chuỗi DSP nâng cao, Nghe Offline & Karaoke Lyrics
- [x] **Gapless Playback, Apple-Style Smart Crossfade & Chuẩn hóa âm lượng:** Nạp trước bài kế tiếp không ngắt quãng, Smart Crossfade kiểu Apple (cắt khoảng lặng RMS đầu/cuối + Outgoing Bass-Swap), chuẩn hóa âm lượng Loudness Normalization, WSOLA Lock-Pitch Time-Stretch (`Nightcore` / `Slowed`), lưu Custom EQ Presets và hẹn giờ tắt Sleep Timer.
- [x] **Tải Offline, Quản lý Queue, Chỉnh sửa Playlist & Lịch sử nghe:** Ghim tải bài hát nghe ngoại tuyến (Pinned Offline Downloads), kéo thả sắp xếp hàng đợi, tạo/sửa playlist, tự khôi phục phiên nghe (Session Restore) và xem Lịch sử nghe (History).
- [x] **Lời bài hát Karaoke đồng bộ (`LRCLib`), Thanh tua Waveform & Ảnh bìa HD `500×500`:** Hiển thị lyric chạy theo từng câu ở màn hình Now Playing, thanh tua sóng âm trực quan và ảnh bìa chất lượng cao `500×500`.

### `v2.0`–`v2.1` — YouTube Music Search, Automix, Nhập link Spotify/YouTube & Chặn Quảng cáo
- [x] **Tìm kiếm chính thức YouTube Music, Automix Radio & Hồ sơ `TasteProfile`:** Bộ phân giải tìm kiếm bài gốc YouTube Music, đài phát tiếp vô tận Automix Radio, hồ sơ hành vi cục bộ `TasteProfile` kiểu Spotify (phạt điểm khi skip `<20s`), trang Home Stream & Trending Charts, cùng bộ lọc chống trùng bài Cover (`Anti-Cover Canonical Song Deduplicator`).
- [x] **Nhập Playlist/Album/Track từ Spotify & YouTube không cần API key:** Dán trực tiếp đường dẫn công khai từ Spotify hoặc YouTube / YouTube Music để đối khớp và nhập ngay trong ứng dụng.
- [x] **Lá chắn chặn Quảng cáo, Bài tài trợ & Lọc Preview thuần Rust:** Tự bóc tách đoạn quảng cáo `#EXT-X-CUE-OUT` / interstitial HLS, lọc mục quảng bá API và tùy chọn ẩn bài nghe thử Go+ 30 giây.

### `v2.2` — Phát hành Android Native & Tối ưu Máy yếu (Potato-PC / Điện thoại 32-bit)
- [x] **Bản cài Android Native đã ký số (`universal`, `arm64-v8a`, `armeabi-v7a`):** Hỗ trợ Android 7.0+ (`API 24+`) với nhân Rust JNI dùng chung + phát nền phần cứng dual-`MediaPlayer` `MediaSessionCompat` (không dùng WebView), có riêng gói `armeabi-v7a` 32-bit siêu nhẹ `3.5 MB` cho máy đời cũ.
- [x] **Tương thích sâu cho Potato-PC & Phần cứng cũ:** Tự động kích hoạt `Low-Spec Mode` (`<3 GiB` RAM / `<=2` nhân CPU / GPU OpenGL 2.1 cũ), giao diện co giãn tới `640×440` netbook & `720p`, hỗ trợ dải tần số `8kHz..192kHz` (Bluetooth HFP / studio DAC) và font dự phòng cho Tiny10 / CJK.

### `v2.3+` — Mở rộng Linux, macOS & Hệ sinh thái Desktop
- [ ] **Bản cài Linux (`AppImage`, `.deb`, `.rpm`) & macOS (`.app` Universal) chính thức:** Hỗ trợ X11 / Wayland thuần Rust (`egui`/`winit`/`glutin`/`cpal`, không WebKitGTK) kèm MPRIS D-Bus + `Secret Service`, và thanh menu macOS + `MPNowPlayingInfoCenter` + Keychain.
- [ ] **Discord Rich Presence & Last.fm / ListenBrainz Scrobbling:** Hiển thị bài đang phát lên Discord và đồng bộ lịch sử nghe tùy chọn.
- [ ] **Mini Player thu gọn, Đổi phím tắt toàn cục & Gói Theme cộng đồng:** Thanh phát nổi (`Ctrl+M`), tùy biến tổ hợp phím hệ thống, bộ màu `theme.conf` và kiểm tra bản mới tùy chọn từ GitHub Releases.

---

## Phím tắt (Windows Desktop)

| Phím tắt | Chức năng |
| :--- | :--- |
| `Space` | Phát / Tạm dừng |
| `Ctrl + Mũi tên phải` | Bài tiếp theo |
| `Ctrl + Mũi tên trái` | Bài trước (hoặc phát lại từ đầu nếu quá 3 giây) |
| `Ctrl + F` | Trỏ nhanh vào thanh tìm kiếm |
| `Esc` | Đóng màn hình Now Playing |
| Phím Media phần cứng | Phát, Tạm dừng, Bài sau, Bài trước, Tua (hoạt động cả khi ẩn xuống khay hệ thống) |

---

## Biên dịch từ mã nguồn

MotlySCL sử dụng hoàn toàn ngăn xếp mạng và TLS thuần Rust (`rustls-tls`, không phụ thuộc OpenSSL/native-tls) trên cả hai nền tảng Windows và Android.

### Biên dịch trực tiếp trên Windows (MSVC — Bản Desktop chính thức)

Yêu cầu cài sẵn toolchain Rust MSVC và Windows SDK (`rc.exe`, đi kèm Visual Studio Build Tools C++):

```powershell
cd desktop
cargo test --locked
cargo build --release --locked
```

Tệp thực thi đầu ra: `desktop/target/release/motly-scl.exe`

### Cross-compile tệp `.exe` cho Windows từ Linux

```bash
sudo apt-get install -y mingw-w64
rustup target add x86_64-pc-windows-gnu

cd desktop
cargo test --locked
cargo build --release --locked --target x86_64-pc-windows-gnu
```

Tệp thực thi đầu ra: `desktop/target/x86_64-pc-windows-gnu/release/motly-scl.exe`

### Biên dịch tệp `.apk` cho Android (Rust JNI + Gradle)

Yêu cầu JDK 17, Android SDK + NDK, Gradle 8.9+ và `cargo-ndk`:

```bash
rustup target add aarch64-linux-android armv7-linux-androideabi
cargo install cargo-ndk

cd android/rust-core
cargo test --locked -- --test-threads=1
cargo ndk -t arm64-v8a -t armeabi-v7a -o ../app/src/main/jniLibs build --release --locked

cd ..
gradle assembleRelease --no-daemon
```

Thư mục APK đầu ra: `android/app/build/outputs/apk/release/`

---

## Miễn trừ trách nhiệm & Nhãn hiệu

**MotlySCL** (cùng cổng xác thực tùy chọn [`motly-auth-api`](https://github.com/motly-suana/motly-auth-api) / `motlysuana.org`) là **dự án mã nguồn mở độc lập, không chính thức**. Dự án **không liên kết, không trực thuộc, không được tài trợ, chứng thực hay bảo trợ bởi SoundCloud Global Limited & Co. KG ("SoundCloud"), Google LLC ("YouTube" / "YouTube Music") hay Spotify AB ("Spotify")**.

Mọi nhãn hiệu, logo, tên thương mại và tên sản phẩm — bao gồm **SoundCloud**, **SoundCloud Go+**, **YouTube Music** và **Spotify** — đều thuộc quyền sở hữu của các chủ sở hữu tương ứng và chỉ được dùng để mô tả khả năng tương thích. Người dùng tự chịu trách nhiệm tuân thủ Điều khoản Sử dụng của từng dịch vụ.

---

## Giấy phép

MotlySCL (`Copyright (C) 2026 Motlysuana`) được phát hành theo **[Giấy phép Công cộng GNU phiên bản 3 (GPLv3)](LICENSE)**.

Phần logic API SoundCloud nền tảng, xác thực và thiết kế kế thừa từ [`LazerProOk1/soundcloud_mod`](https://github.com/LazerProOk1/soundcloud_mod) cùng toàn bộ thông báo bản quyền và giấy phép của các crate Rust mã nguồn mở đóng gói kèm (`egui`, `winit`, `rodio`, `symphonia`, `rustls`, `reqwest`, `tokio`, v.v.) được tổng hợp đầy đủ tại **[`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md)** (tạo qua `cargo-about`). Để xem chính sách bảo mật và kênh báo cáo lỗ hổng riêng tư, hãy xem **[Chính sách Bảo mật (`SECURITY.md`)](SECURITY.md)**.
