//! 100% Pure-Rust lock-free Native Ad, Sponsored & Promo Shield (`0` WebView, `0` regex).
//!
//! Provides:
//! - Lock-free `AtomicBool` / `AtomicU64` global state synced with `AppConfig`.
//! - `O(N)` single-pass M3U8 HLS ad-pod & interstitial segment stripper returning
//!   `Cow::Borrowed(m3u8)` (`0` heap allocations) on clean SoundCloud playlists.
//! - Zero-alloc URL host & path guard rejecting ad/telemetry/beacon endpoints before I/O.
//! - SoundCloud JSON promoted / sponsored / `< 22s` jingle / buy-spam stub filter.

use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// Global lock-free toggle for native ad, HLS ad-pod, and promoted track blocking (default `true`).
pub static ADBLOCK_ENABLED: AtomicBool = AtomicBool::new(true);

/// Global lock-free toggle to hide 30-second Go+ preview-only tracks in search (default `false`).
pub static HIDE_PREVIEWS: AtomicBool = AtomicBool::new(false);

/// Cumulative count of blocked HLS ad segments, ad beacons, and promoted/spam tracks in this session.
pub static BLOCKED_ADS_COUNT: AtomicU64 = AtomicU64::new(0);

#[cfg(test)]
std::thread_local! {
    /// Isolates per-thread toggle mutations & counter assertions during parallel `cargo test`
    /// execution while still exercising the global lock-free atomics.
    static TEST_THREAD_FLAGS: std::cell::Cell<(bool, bool)> = const { std::cell::Cell::new((true, false)) };
    static TEST_BLOCKED_COUNT: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[inline]
pub fn is_enabled() -> bool {
    let global = ADBLOCK_ENABLED.load(Ordering::Relaxed);
    #[cfg(test)]
    {
        let _ = global;
        TEST_THREAD_FLAGS.with(|c| c.get().0)
    }
    #[cfg(not(test))]
    {
        global
    }
}

#[inline]
pub fn set_enabled(enabled: bool) {
    ADBLOCK_ENABLED.store(enabled, Ordering::Relaxed);
    #[cfg(test)]
    TEST_THREAD_FLAGS.with(|c| {
        let (_, hp) = c.get();
        c.set((enabled, hp));
    });
}

#[inline]
pub fn hide_previews_enabled() -> bool {
    let global = HIDE_PREVIEWS.load(Ordering::Relaxed);
    #[cfg(test)]
    {
        let _ = global;
        TEST_THREAD_FLAGS.with(|c| c.get().1)
    }
    #[cfg(not(test))]
    {
        global
    }
}

#[inline]
pub fn set_hide_previews(hide: bool) {
    HIDE_PREVIEWS.store(hide, Ordering::Relaxed);
    #[cfg(test)]
    TEST_THREAD_FLAGS.with(|c| {
        let (en, _) = c.get();
        c.set((en, hide));
    });
}

/// Synchronizes both lock-free atomic flags from persisted `AppConfig`.
#[inline]
pub fn apply_config(adblock_enabled: bool, hide_previews: bool) {
    set_enabled(adblock_enabled);
    set_hide_previews(hide_previews);
}

#[inline]
pub fn blocked_ads_count() -> u64 {
    let global = BLOCKED_ADS_COUNT.load(Ordering::Relaxed);
    #[cfg(test)]
    {
        let _ = global;
        TEST_BLOCKED_COUNT.with(|c| c.get())
    }
    #[cfg(not(test))]
    {
        global
    }
}

#[inline]
pub fn record_blocked_ads(count: u64) {
    if count > 0 {
        BLOCKED_ADS_COUNT.fetch_add(count, Ordering::Relaxed);
        #[cfg(test)]
        TEST_BLOCKED_COUNT.with(|c| c.set(c.get() + count));
    }
}

/// Zero-allocation `O(N)` ASCII case-insensitive substring search (`needle_lower` must be lowercase ASCII).
#[inline]
pub(crate) fn contains_ascii_case_insensitive(haystack: &str, needle_lower: &str) -> bool {
    let hb = haystack.as_bytes();
    let nb = needle_lower.as_bytes();
    if nb.is_empty() {
        return true;
    }
    if hb.len() < nb.len() {
        return false;
    }
    let first = nb[0];
    let first_upper = first.to_ascii_uppercase();
    let last_start = hb.len() - nb.len();
    let mut i = 0;
    while i <= last_start {
        let b = hb[i];
        if (b == first || b == first_upper) && hb[i + 1..i + nb.len()].eq_ignore_ascii_case(&nb[1..])
        {
            return true;
        }
        i += 1;
    }
    false
}

/// Zero-allocation ASCII case-insensitive word/token-bounded search (`needle_lower` must be lowercase ASCII).
/// Matches only when the characters immediately before and after the match are non-ASCII-alphanumeric.
#[inline]
fn contains_bounded_ascii_token(haystack: &str, needle_lower: &str) -> bool {
    let hb = haystack.as_bytes();
    let nb = needle_lower.as_bytes();
    if nb.is_empty() || hb.len() < nb.len() {
        return false;
    }
    let first = nb[0];
    let first_upper = first.to_ascii_uppercase();
    let last_start = hb.len() - nb.len();
    let mut i = 0;
    while i <= last_start {
        let b = hb[i];
        if (b == first || b == first_upper) && hb[i + 1..i + nb.len()].eq_ignore_ascii_case(&nb[1..])
        {
            let prev_ok = i == 0 || !hb[i - 1].is_ascii_alphanumeric();
            let end = i + nb.len();
            let next_ok = end == hb.len() || !hb[end].is_ascii_alphanumeric();
            if prev_ok && next_ok {
                return true;
            }
        }
        i += 1;
    }
    false
}

#[inline]
fn starts_with_ascii_ci(s: &str, prefix_lower: &str) -> bool {
    s.len() >= prefix_lower.len()
        && s.as_bytes()[..prefix_lower.len()].eq_ignore_ascii_case(prefix_lower.as_bytes())
}

#[inline]
fn strip_prefix_ascii_ci<'a>(s: &'a str, prefix_lower: &str) -> Option<&'a str> {
    starts_with_ascii_ci(s, prefix_lower).then(|| &s[prefix_lower.len()..])
}

#[inline]
fn host_matches_domain(host: &str, domain_lower: &str) -> bool {
    if host.eq_ignore_ascii_case(domain_lower) {
        return true;
    }
    if host.len() > domain_lower.len() {
        let split = host.len() - domain_lower.len();
        return host.as_bytes()[split - 1] == b'.'
            && host.as_bytes()[split..].eq_ignore_ascii_case(domain_lower.as_bytes());
    }
    false
}

#[inline]
fn extract_url_host_and_rest(url: &str) -> Option<(&str, &str)> {
    let after_scheme = strip_prefix_ascii_ci(url, "https://")
        .or_else(|| strip_prefix_ascii_ci(url, "http://"))
        .or_else(|| url.strip_prefix("//"))?;
    let end_auth = after_scheme
        .as_bytes()
        .iter()
        .position(|&b| matches!(b, b'/' | b'?' | b'#'))
        .unwrap_or(after_scheme.len());
    let authority = &after_scheme[..end_auth];
    let rest = &after_scheme[end_auth..];
    let after_userinfo = match authority.rfind('@') {
        Some(idx) => &authority[idx + 1..],
        None => authority,
    };
    let host = match after_userinfo.find(':') {
        Some(idx) => &after_userinfo[..idx],
        None => after_userinfo,
    };
    Some((host, rest))
}

const BLOCKED_AD_DOMAINS: &[&str] = &[
    "doubleclick.net",
    "googlesyndication.com",
    "googleadservices.com",
    "googletagservices.com",
    "googletagmanager.com",
    "google-analytics.com",
    "adswizz.com",
    "adsafeprotected.com",
    "moatads.com",
    "scorecardresearch.com",
    "2mdn.net",
    "imasdk.googleapis.com",
    "innovid.com",
    "spotxchange.com",
    "rubiconproject.com",
    "adnxs.com",
    "criteo.com",
    "demdex.net",
    "omtrdc.net",
    "krxd.net",
    "ads.soundcloud.com",
    "ad-delivery.soundcloud.com",
    "eventlogger.soundcloud.com",
    "telemetry.soundcloud.com",
    "sp-rcv.soundcloud.com",
    "promoted.soundcloud.com",
    "stats.soundcloud.com",
];

const BLOCKED_HOST_LABELS: &[&str] = &[
    "ads",
    "adserver",
    "adservice",
    "pubads",
    "securepubads",
    "adswizz",
    "googlesyndication",
    "imasdk",
    "telemetry",
    "eventlogger",
];

const BLOCKED_URL_SUBSTRINGS: &[&str] = &[
    "doubleclick.net",
    "googlesyndication",
    "adswizz",
    "imasdk",
    "audio-ad",
    "audio_ad",
    "/ad/",
    "/ads/",
    "/ad-pod",
    "/adpod",
    "/adbreak",
    "/ad_break",
    "/preroll/",
    "/midroll/",
];

/// Rejects ad-serving, VAST/IMA, AdsWizz, and telemetry/beacon URLs before network I/O.
/// Zero heap allocations (`O(N)` byte slice checks).
pub fn is_blocked_ad_url(url: &str) -> bool {
    let u = url.trim();
    if u.is_empty() {
        return false;
    }

    if let Some((host, rest)) = extract_url_host_and_rest(u) {
        if !host.is_empty() {
            for &dom in BLOCKED_AD_DOMAINS {
                if host_matches_domain(host, dom) {
                    return true;
                }
            }
            for label in host.split('.') {
                if BLOCKED_HOST_LABELS
                    .iter()
                    .any(|&blocked| label.eq_ignore_ascii_case(blocked))
                {
                    return true;
                }
            }
        }
        return path_has_ad_marker(rest);
    }

    // Relative URI inside an HLS playlist (e.g. `ads.adswizz.com/seg0.ts`, `/ad/seg0.ts`, `sponsored/0.aac`).
    if starts_with_ascii_ci(u, "ads.")
        || starts_with_ascii_ci(u, "ad/")
        || starts_with_ascii_ci(u, "ads/")
    {
        return true;
    }
    path_has_ad_marker(u)
}

#[inline]
fn path_has_ad_marker(path_or_uri: &str) -> bool {
    if path_or_uri.is_empty() {
        return false;
    }
    for &pat in BLOCKED_URL_SUBSTRINGS {
        if contains_ascii_case_insensitive(path_or_uri, pat) {
            return true;
        }
    }
    contains_bounded_ascii_token(path_or_uri, "sponsored")
        || contains_bounded_ascii_token(path_or_uri, "vast")
}

#[inline]
fn parse_extinf_duration(trimmed_line: &str) -> Option<f64> {
    let rest = strip_prefix_ascii_ci(trimmed_line, "#extinf:")?;
    let num = rest.split(',').next()?.trim();
    let d = num.parse::<f64>().ok()?;
    (d.is_finite() && d >= 0.0).then_some(d)
}

/// Extracts a floating-point `DURATION=` or `PLANNED-DURATION=` attribute from an HLS tag line.
fn parse_hls_duration_attr(trimmed_line: &str) -> Option<f64> {
    for attr in ["planned-duration=", "duration="] {
        let hb = trimmed_line.as_bytes();
        let nb = attr.as_bytes();
        if hb.len() < nb.len() {
            continue;
        }
        let mut i = 0;
        while i + nb.len() <= hb.len() {
            if (i == 0 || matches!(hb[i - 1], b':' | b',' | b' '))
                && hb[i..i + nb.len()].eq_ignore_ascii_case(nb)
            {
                let val_str = &trimmed_line[i + nb.len()..];
                let end = val_str
                    .as_bytes()
                    .iter()
                    .position(|&b| matches!(b, b',' | b' ' | b'"'))
                    .unwrap_or(val_str.len());
                if let Some(d) = val_str[..end]
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|d| d.is_finite() && *d > 0.0)
                {
                    return Some(d);
                }
            }
            i += 1;
        }
    }
    None
}

#[inline]
fn extract_quoted_uri(trimmed_line: &str) -> Option<&str> {
    let hb = trimmed_line.as_bytes();
    let needle = b"uri=\"";
    if hb.len() < needle.len() + 1 {
        return None;
    }
    let mut i = 0;
    while i + needle.len() < hb.len() {
        if hb[i..i + needle.len()].eq_ignore_ascii_case(needle) {
            let rest = &trimmed_line[i + needle.len()..];
            let end = rest.find('"')?;
            return Some(&rest[..end]);
        }
        i += 1;
    }
    None
}

#[inline]
fn is_cue_out_tag(trimmed: &str) -> bool {
    starts_with_ascii_ci(trimmed, "#ext-x-cue-out")
        || starts_with_ascii_ci(trimmed, "#ext-x-scte35-out")
}

#[inline]
fn is_cue_in_tag(trimmed: &str) -> bool {
    starts_with_ascii_ci(trimmed, "#ext-x-cue-in")
        || starts_with_ascii_ci(trimmed, "#ext-x-scte35-in")
}

#[inline]
fn is_ad_splice_comment_tag(trimmed: &str) -> bool {
    starts_with_ascii_ci(trimmed, "#ext-x-oatcls-scte35")
        || starts_with_ascii_ci(trimmed, "#ext-x-splicepoint-scte35")
        || starts_with_ascii_ci(trimmed, "#ext-x-cue:")
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum DaterangeAdAction {
    NotAd,
    /// Out-of-band Apple HLS Interstitial (`X-ASSET-URI` / `X-ASSET-LIST`): strip tag, count 1 blocked ad.
    ExternalInterstitial,
    /// Inline SCTE-35 / interstitial splice break: strip tag and inline segments for `Option<f64>` seconds (or until `SCTE35-IN` / `CUE-IN`).
    InlineBreak(Option<f64>),
    /// Closing `#EXT-X-DATERANGE` carrying `SCTE35-IN`.
    InlineBreakEnd,
}

fn classify_daterange_tag(trimmed: &str) -> DaterangeAdAction {
    if !starts_with_ascii_ci(trimmed, "#ext-x-daterange:") {
        return DaterangeAdAction::NotAd;
    }
    if contains_ascii_case_insensitive(trimmed, "scte35-in") {
        return DaterangeAdAction::InlineBreakEnd;
    }
    let is_apple_interstitial =
        contains_ascii_case_insensitive(trimmed, "com.apple.hls.interstitial");
    let is_scte35_out = contains_ascii_case_insensitive(trimmed, "scte35-out");
    if !is_apple_interstitial && !is_scte35_out {
        return DaterangeAdAction::NotAd;
    }
    let has_external_asset = contains_ascii_case_insensitive(trimmed, "x-asset-uri=")
        || contains_ascii_case_insensitive(trimmed, "x-asset-list=");
    if has_external_asset && !is_scte35_out {
        return DaterangeAdAction::ExternalInterstitial;
    }
    if is_scte35_out {
        return DaterangeAdAction::InlineBreak(parse_hls_duration_attr(trimmed));
    }
    // Standalone `CLASS="com.apple.hls.interstitial"` without `X-ASSET-URI`: strip the tag and count it.
    DaterangeAdAction::ExternalInterstitial
}

#[inline]
fn is_per_segment_meta_tag(trimmed: &str) -> bool {
    starts_with_ascii_ci(trimmed, "#extinf:")
        || starts_with_ascii_ci(trimmed, "#ext-x-byterange:")
        || starts_with_ascii_ci(trimmed, "#ext-x-program-date-time:")
        || starts_with_ascii_ci(trimmed, "#ext-x-discontinuity")
}

/// Strips HLS ad breaks (`#EXT-X-CUE-OUT`..`#EXT-X-CUE-IN`, `#EXT-X-SCTE35-OUT`,
/// `#EXT-X-DATERANGE` interstitials / `SCTE35-OUT`, and ad/tracking segment URLs) in a
/// single `O(N)` pass with `0` regexes and `0` heap allocations when clean (`Cow::Borrowed`).
///
/// Increments `BLOCKED_ADS_COUNT` for every stripped ad segment / out-of-band interstitial.
pub fn strip_hls_ad_segments(m3u8: &str) -> Cow<'_, str> {
    let (cleaned, blocked) = strip_hls_ad_segments_with_count(m3u8);
    record_blocked_ads(blocked);
    cleaned
}

/// Inner pure `O(N)` single-pass stripper returning `(cleaned_m3u8, stripped_ad_count)`.
fn strip_hls_ad_segments_with_count(m3u8: &str) -> (Cow<'_, str>, u64) {
    let bytes = m3u8.as_bytes();
    let mut out: Option<String> = None;
    let mut flushed_end: usize = 0;
    let mut seg_meta_start: Option<usize> = None;
    let mut next_extinf_secs: Option<f64> = None;

    let mut in_cue_break = false;
    let mut daterange_remaining_secs: Option<Option<f64>> = None;
    let mut skip_post_ad_discontinuity = false;
    let mut blocked_count: u64 = 0;

    let ensure_owned = |out: &mut Option<String>, flushed_end: usize| {
        if out.is_none() {
            let mut buf = String::with_capacity(m3u8.len());
            buf.push_str(&m3u8[..flushed_end]);
            *out = Some(buf);
        }
    };

    let mut pos = 0usize;
    while pos < bytes.len() {
        let line_start = pos;
        let line_end = match bytes[pos..].iter().position(|&b| b == b'\n') {
            Some(off) => pos + off + 1,
            None => bytes.len(),
        };
        pos = line_end;

        let trimmed = m3u8[line_start..line_end].trim();

        // 1. Closing CUE-IN / SCTE35-IN tags end an active ad break and are stripped themselves.
        if is_cue_in_tag(trimmed) {
            ensure_owned(&mut out, flushed_end);
            seg_meta_start = None;
            next_extinf_secs = None;
            in_cue_break = false;
            daterange_remaining_secs = None;
            skip_post_ad_discontinuity = true;
            continue;
        }

        // 2. Opening CUE-OUT / SCTE35-OUT tags start an ad pod and drop any buffered `#EXT-X-DISCONTINUITY`.
        if is_cue_out_tag(trimmed) {
            ensure_owned(&mut out, flushed_end);
            seg_meta_start = None;
            next_extinf_secs = None;
            in_cue_break = true;
            continue;
        }

        // 3. SCTE-35 splice comment directives preceding CUE-OUT.
        if is_ad_splice_comment_tag(trimmed) {
            ensure_owned(&mut out, flushed_end);
            seg_meta_start = None;
            next_extinf_secs = None;
            continue;
        }

        // 4. `#EXT-X-DATERANGE` interstitials & SCTE-35 splice markers.
        match classify_daterange_tag(trimmed) {
            DaterangeAdAction::NotAd => {}
            DaterangeAdAction::ExternalInterstitial => {
                ensure_owned(&mut out, flushed_end);
                // Flush any unrelated prior segment meta? None exists before a standalone DATERANGE,
                // unless a discontinuity preceded the interstitial, which should also be dropped.
                seg_meta_start = None;
                next_extinf_secs = None;
                blocked_count += 1;
                skip_post_ad_discontinuity = true;
                continue;
            }
            DaterangeAdAction::InlineBreak(dur_opt) => {
                ensure_owned(&mut out, flushed_end);
                seg_meta_start = None;
                next_extinf_secs = None;
                daterange_remaining_secs = Some(dur_opt);
                continue;
            }
            DaterangeAdAction::InlineBreakEnd => {
                ensure_owned(&mut out, flushed_end);
                seg_meta_start = None;
                next_extinf_secs = None;
                daterange_remaining_secs = None;
                skip_post_ad_discontinuity = true;
                continue;
            }
        }

        // 5. While inside an active CUE-OUT or inline DATERANGE `SCTE35-OUT` break, strip all pod lines.
        if in_cue_break || daterange_remaining_secs.is_some() {
            ensure_owned(&mut out, flushed_end);
            if let Some(d) = parse_extinf_duration(trimmed) {
                next_extinf_secs = Some(d);
            } else if !trimmed.is_empty() && !trimmed.starts_with('#') {
                blocked_count += 1;
                let seg_dur = next_extinf_secs.take().unwrap_or(10.0);
                if let (false, Some(Some(rem))) = (in_cue_break, daterange_remaining_secs.as_mut())
                {
                    *rem -= seg_dur;
                    if *rem <= 0.05 {
                        daterange_remaining_secs = None;
                        skip_post_ad_discontinuity = true;
                    }
                }
            }
            seg_meta_start = None;
            continue;
        }

        // 6. Drop a redundant `#EXT-X-DISCONTINUITY` immediately trailing a stripped ad pod.
        if skip_post_ad_discontinuity && starts_with_ascii_ci(trimmed, "#ext-x-discontinuity") {
            ensure_owned(&mut out, flushed_end);
            skip_post_ad_discontinuity = false;
            seg_meta_start = None;
            continue;
        }

        // 7. Buffer per-segment metadata (`#EXTINF`, `#EXT-X-BYTERANGE`, `#EXT-X-PROGRAM-DATE-TIME`,
        //    `#EXT-X-DISCONTINUITY`) until we inspect the segment URI that follows.
        if is_per_segment_meta_tag(trimmed) {
            if let Some(d) = parse_extinf_duration(trimmed) {
                next_extinf_secs = Some(d);
            }
            if seg_meta_start.is_none() {
                seg_meta_start = Some(line_start);
            }
            continue;
        }

        // 8. Check `#EXT-X-MAP` / `#EXT-X-KEY` URI attributes against ad/tracker hosts.
        if (starts_with_ascii_ci(trimmed, "#ext-x-map:")
            || starts_with_ascii_ci(trimmed, "#ext-x-key:"))
            && extract_quoted_uri(trimmed).is_some_and(is_blocked_ad_url)
        {
            ensure_owned(&mut out, flushed_end);
            seg_meta_start = None;
            next_extinf_secs = None;
            continue;
        }

        // 9. Media segment URI line: inspect against ad/tracker CDN host & path rules.
        if !trimmed.is_empty() && !trimmed.starts_with('#') {
            skip_post_ad_discontinuity = false;
            next_extinf_secs = None;
            if is_blocked_ad_url(trimmed) {
                ensure_owned(&mut out, flushed_end);
                seg_meta_start = None;
                blocked_count += 1;
                continue;
            }
        }

        // 10. Clean line (plus any contiguous buffered per-segment metadata): emit or advance cursor!
        match out.as_mut() {
            None => {
                seg_meta_start = None;
                flushed_end = line_end;
            }
            Some(buf) => {
                let start = seg_meta_start.take().unwrap_or(line_start);
                buf.push_str(&m3u8[start..line_end]);
            }
        }
    }

    match out {
        None => (Cow::Borrowed(m3u8), 0),
        Some(mut buf) => {
            if let Some(ms) = seg_meta_start {
                buf.push_str(&m3u8[ms..]);
            }
            (Cow::Owned(buf), blocked_count)
        }
    }
}

/// Lightweight borrowed metadata descriptor for SoundCloud ad/promo/spam item detection.
#[derive(Debug, Clone, Copy, Default)]
pub struct TrackAdCheck<'a> {
    pub title: &'a str,
    pub artist: &'a str,
    pub permalink_url: Option<&'a str>,
    pub urn: Option<&'a str>,
    pub kind: Option<&'a str>,
    pub duration_ms: u64,
    pub has_promoted_by: bool,
    pub is_search_result: bool,
}

const PROMO_TITLE_MARKERS: &[&str] = &[
    "[ad]",
    "(ad)",
    "[sponsored]",
    "(sponsored)",
    "[promoted]",
    "(promoted)",
    "[advertisement]",
    "sponsored by ",
    "buy full track",
    "buy full beat",
    "buy full version",
    "full track at ",
    "full track on ",
    "get full track at",
    "download full track at",
    "purchase full track",
    "full version on patreon",
    "audiojungle",
];

const SHORT_JINGLE_KEYWORDS: &[&str] = &[
    "promo",
    "jingle",
    "sponsored",
    "teaser",
    "bumper",
    "out now",
    "snippet",
    "commercial",
    "advertisement",
    "subscribe",
    "follow us",
    "link in bio",
];

/// Detects SoundCloud promoted tracks, ad entries, `[AD]` / `Sponsored` / `Buy Full Track at ...`
/// promo stubs, and ultra-short `< 22s` promo/jingle spam tracks, incrementing `BLOCKED_ADS_COUNT`.
pub fn is_promoted_or_spam_track(check: TrackAdCheck<'_>) -> bool {
    let matched = is_promoted_or_spam_track_pure(check);
    if matched {
        record_blocked_ads(1);
    }
    matched
}

fn is_promoted_or_spam_track_pure(check: TrackAdCheck<'_>) -> bool {
    if check.has_promoted_by {
        return true;
    }

    if check.kind.map(str::trim).is_some_and(|k| {
        k.eq_ignore_ascii_case("ad")
            || k.eq_ignore_ascii_case("audio_ad")
            || k.eq_ignore_ascii_case("promoted")
            || k.eq_ignore_ascii_case("promoted_track")
            || k.eq_ignore_ascii_case("sponsored")
            || k.eq_ignore_ascii_case("select_ad")
    }) {
        return true;
    }

    if check.urn.is_some_and(|urn| {
        contains_ascii_case_insensitive(urn, "soundcloud:ads:")
            || contains_ascii_case_insensitive(urn, ":ad:")
            || contains_ascii_case_insensitive(urn, ":promoted:")
    }) {
        return true;
    }

    if check.permalink_url.is_some_and(is_blocked_ad_url) {
        return true;
    }

    let t = check.title.trim();
    if starts_with_ascii_ci(t, "ad: ")
        || starts_with_ascii_ci(t, "ad - ")
        || starts_with_ascii_ci(t, "sponsored: ")
        || starts_with_ascii_ci(t, "sponsored - ")
        || t.eq_ignore_ascii_case("sponsored")
        || t.eq_ignore_ascii_case("advertisement")
    {
        return true;
    }

    for &marker in PROMO_TITLE_MARKERS {
        if contains_ascii_case_insensitive(t, marker)
            || contains_ascii_case_insensitive(check.artist, marker)
        {
            return true;
        }
    }

    // Ultra-short `< 22s` (`1..22_000` ms) search-result promo/jingle spam filter.
    // Note: `duration_ms == 0` represents unhydrated catalog stubs and is never dropped here.
    (1..22_000).contains(&check.duration_ms)
        && check.is_search_result
        && SHORT_JINGLE_KEYWORDS.iter().any(|&kw| {
            contains_ascii_case_insensitive(t, kw)
                || contains_ascii_case_insensitive(check.artist, kw)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_m3u8_returns_cow_borrowed_with_zero_allocation_and_zero_blocked() {
        let clean = "\
#EXTM3U
#EXT-X-VERSION:7
#EXT-X-TARGETDURATION:10
#EXT-X-MEDIA-SEQUENCE:0
#EXT-X-KEY:METHOD=AES-128,URI=\"https://api-v2.soundcloud.com/key/1\",IV=0x01
#EXT-X-MAP:URI=\"https://cf-hls-media.sndcdn.com/init.mp4\"
#EXTINF:9.500,
https://cf-hls-media.sndcdn.com/media/0/9500/seg0.m4s
#EXTINF:10.000,
https://playback.media-streaming.soundcloud.cloud/xyz/aac_256k/seg1.m4s
#EXT-X-ENDLIST
";
        let before = blocked_ads_count();
        let out = strip_hls_ad_segments(clean);
        assert!(
            matches!(out, Cow::Borrowed(_)),
            "clean M3U8 must take Cow::Borrowed zero-alloc fast path"
        );
        assert!(
            std::ptr::eq(out.as_ref().as_ptr(), clean.as_ptr()),
            "Cow::Borrowed slice must point directly to input buffer"
        );
        assert_eq!(out.as_ref(), clean);
        assert_eq!(blocked_ads_count(), before);
    }

    #[test]
    fn strips_cue_out_cue_in_scte35_daterange_and_ad_host_segments_preserving_audio() {
        let dirty = "\
#EXTM3U
#EXT-X-VERSION:7
#EXT-X-TARGETDURATION:15
#EXT-X-MAP:URI=\"https://cf-hls-media.sndcdn.com/init.mp4\"
#EXT-X-DISCONTINUITY
#EXT-X-CUE-OUT:30.0
#EXT-X-KEY:METHOD=NONE
#EXTINF:15.0,
https://delivery-cdn.adswizz.com/preroll_0.m4s
#EXT-X-CUE-OUT-CONT:15.0/30.0
#EXTINF:15.0,
https://pubads.g.doubleclick.net/gampad/ads/preroll_1.m4s
#EXT-X-CUE-IN
#EXT-X-DISCONTINUITY
#EXTINF:10.0,
https://cf-hls-media.sndcdn.com/seg0.m4s
#EXT-X-DATERANGE:ID=\"ad-interstitial\",CLASS=\"com.apple.hls.interstitial\",START-DATE=\"2026-01-01T00:00:10Z\",DURATION=15.0,X-ASSET-URI=\"https://ads.soundcloud.com/interstitial.m3u8\"
#EXTINF:10.0,
https://cf-hls-media.sndcdn.com/seg1.m4s
#EXT-X-DATERANGE:ID=\"splice-9\",START-DATE=\"2026-01-01T00:00:20Z\",PLANNED-DURATION=12.0,SCTE35-OUT=0xFC3011
#EXTINF:6.0,
https://cf-hls-media.sndcdn.com/splice_ad_a.m4s
#EXTINF:6.0,
https://cf-hls-media.sndcdn.com/splice_ad_b.m4s
#EXT-X-DATERANGE:ID=\"splice-9\",END-DATE=\"2026-01-01T00:00:32Z\",SCTE35-IN=0xFC3011
#EXTINF:5.0,
https://cdn.example.com/audio-ad/midroll_spot.m4s
#EXTINF:10.0,
https://cf-hls-media.sndcdn.com/seg2.m4s
#EXT-X-ENDLIST
";
        let before = blocked_ads_count();
        let (cleaned, count) = strip_hls_ad_segments_with_count(dirty);
        record_blocked_ads(count);

        assert!(matches!(cleaned, Cow::Owned(_)));
        // 2 CUE-OUT segments + 1 Apple HLS Interstitial + 2 SCTE35-OUT splice segments + 1 audio-ad segment = 6
        assert_eq!(count, 6);
        assert!(blocked_ads_count() >= before + 6);

        let text = cleaned.as_ref();
        assert!(!text.contains("adswizz"));
        assert!(!text.contains("doubleclick"));
        assert!(!text.contains("CUE-OUT"));
        assert!(!text.contains("CUE-IN"));
        assert!(!text.contains("com.apple.hls.interstitial"));
        assert!(!text.contains("SCTE35-OUT"));
        assert!(!text.contains("splice_ad_"));
        assert!(!text.contains("midroll_spot"));

        // Real music init & segments remain 100% intact in order.
        assert!(text.contains("https://cf-hls-media.sndcdn.com/init.mp4"));
        assert!(text.contains("https://cf-hls-media.sndcdn.com/seg0.m4s"));
        assert!(text.contains("https://cf-hls-media.sndcdn.com/seg1.m4s"));
        assert!(text.contains("https://cf-hls-media.sndcdn.com/seg2.m4s"));
        assert!(text.contains("#EXT-X-ENDLIST"));
    }

    #[test]
    fn strips_scte35_out_blocks_without_harming_following_segments() {
        let m3u8 = "\
#EXTM3U
#EXT-X-SCTE35-OUT
#EXTINF:8.0,
https://cdn.example.com/seg_ad.ts
#EXT-X-SCTE35-IN
#EXTINF:10.0,
https://cf-hls-media.sndcdn.com/real_audio.ts
";
        let (cleaned, count) = strip_hls_ad_segments_with_count(m3u8);
        assert_eq!(count, 1);
        assert!(!cleaned.contains("seg_ad.ts"));
        assert!(cleaned.contains("real_audio.ts"));
    }

    #[test]
    fn url_ad_guard_blocks_ad_cdns_and_allows_legitimate_soundcloud_streams() {
        for bad in [
            "https://pubads.g.doubleclick.net/gampad/ads?iu=/123",
            "https://tpc.googlesyndication.com/simgad/123",
            "https://ads.soundcloud.com/v1/vast",
            "https://delivery-cdn-cf.adswizz.com/ad/spot1.aac",
            "https://imasdk.googleapis.com/js/sdkloader/ima3.js",
            "https://eventlogger.soundcloud.com/events",
            "https://cf-hls-media.sndcdn.com/audio-ad/spot.m4s",
            "https://cdn.example.net/ad/preroll.ts",
            "https://cdn.example.net/sponsored/clip.m4s",
            "https://cdn.example.net/vast/creative.mp4",
        ] {
            assert!(is_blocked_ad_url(bad), "expected blocked ad URL: {bad}");
        }

        for good in [
            "https://cf-hls-media.sndcdn.com/playlist/xyz/aac_160k/playlist.m3u8",
            "https://playback.media-streaming.soundcloud.cloud/abc/aac_256k/seg0.m4s",
            "https://uploads.sndcdn.com/artworks-0001-t200x200.jpg",
            "https://downloads.soundcloud.com/tracks/999",
            "https://api-v2.soundcloud.com/tracks/12345?client_id=abc",
            "https://soundcloud.com/deadmau5/devastated-original-mix",
            "https://motlysuana.org/auth/login",
        ] {
            assert!(!is_blocked_ad_url(good), "false positive on clean URL: {good}");
        }
    }

    #[test]
    fn promoted_and_spam_track_filter_catches_ads_promos_and_short_jingles() {
        let before = blocked_ads_count();

        assert!(is_promoted_or_spam_track(TrackAdCheck {
            title: "Normal Looking Title",
            artist: "Brand Partner",
            duration_ms: 180_000,
            has_promoted_by: true,
            is_search_result: true,
            ..Default::default()
        }));
        assert!(is_promoted_or_spam_track(TrackAdCheck {
            title: "[AD] Try SoundCloud Go+ Free",
            artist: "SoundCloud",
            duration_ms: 30_000,
            is_search_result: false,
            ..Default::default()
        }));
        assert!(is_promoted_or_spam_track(TrackAdCheck {
            title: "Type Beat (Buy Full Track at beatstars.com/prod)",
            artist: "Producer",
            duration_ms: 140_000,
            is_search_result: true,
            ..Default::default()
        }));
        assert!(is_promoted_or_spam_track(TrackAdCheck {
            title: "Channel Intro Jingle",
            artist: "DJ",
            duration_ms: 14_500,
            is_search_result: true,
            ..Default::default()
        }));
        assert!(is_promoted_or_spam_track(TrackAdCheck {
            title: "Buy Beats Promo Out Now",
            artist: "Producer",
            duration_ms: 15_000,
            is_search_result: true,
            ..Default::default()
        }));
        assert!(blocked_ads_count() >= before + 5);

        // Legitimate tracks (including clean <22s songs, non-search tracks, words like "Bad", or unhydrated 0ms stubs) must pass.
        assert!(!is_promoted_or_spam_track(TrackAdCheck {
            title: "Album Intro",
            artist: "Indie Band",
            duration_ms: 15_000,
            is_search_result: true,
            ..Default::default()
        }));
        assert!(!is_promoted_or_spam_track(TrackAdCheck {
            title: "Interlude (Out Now)",
            artist: "Indie Band",
            duration_ms: 15_000,
            is_search_result: false,
            ..Default::default()
        }));
        assert!(!is_promoted_or_spam_track(TrackAdCheck {
            title: "Bad Guy",
            artist: "Billie Eilish",
            duration_ms: 194_000,
            is_search_result: true,
            ..Default::default()
        }));
        assert!(!is_promoted_or_spam_track(TrackAdCheck {
            title: "Unhydrated Liked Track",
            artist: "Indie Artist",
            duration_ms: 0,
            is_search_result: true,
            ..Default::default()
        }));
    }
}
