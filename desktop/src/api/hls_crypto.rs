//! Pure-Rust HLS AES-128 CBC segment decryption, master M3U8 variant selection,
//! 188-byte MPEG-TS PES audio payload unwrapping, and fMP4/MP3 segment sanitization.

use url::Url;

/// Encryption directive parsed from an `#EXT-X-KEY` M3U8 line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HlsKeyDirective {
    None,
    Aes128 { uri: String, iv: Option<[u8; 16]> },
    UnsupportedDrm(String),
}

const SBOX: [u8; 256] = [
    0x63, 0x7c, 0x77, 0x7b, 0xf2, 0x6b, 0x6f, 0xc5, 0x30, 0x01, 0x67, 0x2b, 0xfe, 0xd7, 0xab, 0x76,
    0xca, 0x82, 0xc9, 0x7d, 0xfa, 0x59, 0x47, 0xf0, 0xad, 0xd4, 0xa2, 0xaf, 0x9c, 0xa4, 0x72, 0xc0,
    0xb7, 0xfd, 0x93, 0x26, 0x36, 0x3f, 0xf7, 0xcc, 0x34, 0xa5, 0xe5, 0xf1, 0x71, 0xd8, 0x31, 0x15,
    0x04, 0xc7, 0x23, 0xc3, 0x18, 0x96, 0x05, 0x9a, 0x07, 0x12, 0x80, 0xe2, 0xeb, 0x27, 0xb2, 0x75,
    0x09, 0x83, 0x2c, 0x1a, 0x1b, 0x6e, 0x5a, 0xa0, 0x52, 0x3b, 0xd6, 0xb3, 0x29, 0xe3, 0x2f, 0x84,
    0x53, 0xd1, 0x00, 0xed, 0x20, 0xfc, 0xb1, 0x5b, 0x6a, 0xcb, 0xbe, 0x39, 0x4a, 0x4c, 0x58, 0xcf,
    0xd0, 0xef, 0xaa, 0xfb, 0x43, 0x4d, 0x33, 0x85, 0x45, 0xf9, 0x02, 0x7f, 0x50, 0x3c, 0x9f, 0xa8,
    0x51, 0xa3, 0x40, 0x8f, 0x92, 0x9d, 0x38, 0xf5, 0xbc, 0xb6, 0xda, 0x21, 0x10, 0xff, 0xf3, 0xd2,
    0xcd, 0x0c, 0x13, 0xec, 0x5f, 0x97, 0x44, 0x17, 0xc4, 0xa7, 0x7e, 0x3d, 0x64, 0x5d, 0x19, 0x73,
    0x60, 0x81, 0x4f, 0xdc, 0x22, 0x2a, 0x90, 0x88, 0x46, 0xee, 0xb8, 0x14, 0xde, 0x5e, 0x0b, 0xdb,
    0xe0, 0x32, 0x3a, 0x0a, 0x49, 0x06, 0x24, 0x5c, 0xc2, 0xd3, 0xac, 0x62, 0x91, 0x95, 0xe4, 0x79,
    0xe7, 0xc8, 0x37, 0x6d, 0x8d, 0xd5, 0x4e, 0xa9, 0x6c, 0x56, 0xf4, 0xea, 0x65, 0x7a, 0xae, 0x08,
    0xba, 0x78, 0x25, 0x2e, 0x1c, 0xa6, 0xb4, 0xc6, 0xe8, 0xdd, 0x74, 0x1f, 0x4b, 0xbd, 0x8b, 0x8a,
    0x70, 0x3e, 0xb5, 0x66, 0x48, 0x03, 0xf6, 0x0e, 0x61, 0x35, 0x57, 0xb9, 0x86, 0xc1, 0x1d, 0x9e,
    0xe1, 0xf8, 0x98, 0x11, 0x69, 0xd9, 0x8e, 0x94, 0x9b, 0x1e, 0x87, 0xe9, 0xce, 0x55, 0x28, 0xdf,
    0x8c, 0xa1, 0x89, 0x0d, 0xbf, 0xe6, 0x42, 0x68, 0x41, 0x99, 0x2d, 0x0f, 0xb0, 0x54, 0xbb, 0x16,
];

const INV_SBOX: [u8; 256] = [
    0x52, 0x09, 0x6a, 0xd5, 0x30, 0x36, 0xa5, 0x38, 0xbf, 0x40, 0xa3, 0x9e, 0x81, 0xf3, 0xd7, 0xfb,
    0x7c, 0xe3, 0x39, 0x82, 0x9b, 0x2f, 0xff, 0x87, 0x34, 0x8e, 0x43, 0x44, 0xc4, 0xde, 0xe9, 0xcb,
    0x54, 0x7b, 0x94, 0x32, 0xa6, 0xc2, 0x23, 0x3d, 0xee, 0x4c, 0x95, 0x0b, 0x42, 0xfa, 0xc3, 0x4e,
    0x08, 0x2e, 0xa1, 0x66, 0x28, 0xd9, 0x24, 0xb2, 0x76, 0x5b, 0xa2, 0x49, 0x6d, 0x8b, 0xd1, 0x25,
    0x72, 0xf8, 0xf6, 0x64, 0x86, 0x68, 0x98, 0x16, 0xd4, 0xa4, 0x5c, 0xcc, 0x5d, 0x65, 0xb6, 0x92,
    0x6c, 0x70, 0x48, 0x50, 0xfd, 0xed, 0xb9, 0xda, 0x5e, 0x15, 0x46, 0x57, 0xa7, 0x8d, 0x9d, 0x84,
    0x90, 0xd8, 0xab, 0x00, 0x8c, 0xbc, 0xd3, 0x0a, 0xf7, 0xe4, 0x58, 0x05, 0xb8, 0xb3, 0x45, 0x06,
    0xd0, 0x2c, 0x1e, 0x8f, 0xca, 0x3f, 0x0f, 0x02, 0xc1, 0xaf, 0xbd, 0x03, 0x01, 0x13, 0x8a, 0x6b,
    0x3a, 0x91, 0x11, 0x41, 0x4f, 0x67, 0xdc, 0xea, 0x97, 0xf2, 0xcf, 0xce, 0xf0, 0xb4, 0xe6, 0x73,
    0x96, 0xac, 0x74, 0x22, 0xe7, 0xad, 0x35, 0x85, 0xe2, 0xf9, 0x37, 0xe8, 0x1c, 0x75, 0xdf, 0x6e,
    0x47, 0xf1, 0x1a, 0x71, 0x1d, 0x29, 0xc5, 0x89, 0x6f, 0xb7, 0x62, 0x0e, 0xaa, 0x18, 0xbe, 0x1b,
    0xfc, 0x56, 0x3e, 0x4b, 0xc6, 0xd2, 0x79, 0x20, 0x9a, 0xdb, 0xc0, 0xfe, 0x78, 0xcd, 0x5a, 0xf4,
    0x1f, 0xdd, 0xa8, 0x33, 0x88, 0x07, 0xc7, 0x31, 0xb1, 0x12, 0x10, 0x59, 0x27, 0x80, 0xec, 0x5f,
    0x60, 0x51, 0x7f, 0xa9, 0x19, 0xb5, 0x4a, 0x0d, 0x2d, 0xe5, 0x7a, 0x9f, 0x93, 0xc9, 0x9c, 0xef,
    0xa0, 0xe0, 0x3b, 0x4d, 0xae, 0x2a, 0xf5, 0xb0, 0xc8, 0xeb, 0xbb, 0x3c, 0x83, 0x53, 0x99, 0x61,
    0x17, 0x2b, 0x04, 0x7e, 0xba, 0x77, 0xd6, 0x26, 0xe1, 0x69, 0x14, 0x63, 0x55, 0x21, 0x0c, 0x7d,
];

const RCON: [u8; 10] = [0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80, 0x1b, 0x36];

#[inline]
const fn xtime(x: u8) -> u8 {
    (x << 1) ^ (if x & 0x80 != 0 { 0x1b } else { 0 })
}

const fn build_mul_table(c1: bool, c2: bool, c4: bool, c8: bool) -> [u8; 256] {
    let mut table = [0u8; 256];
    let mut i = 0usize;
    while i < 256 {
        let x = i as u8;
        let x2 = xtime(x);
        let x4 = xtime(x2);
        let x8 = xtime(x4);
        let mut acc = 0u8;
        if c1 {
            acc ^= x;
        }
        if c2 {
            acc ^= x2;
        }
        if c4 {
            acc ^= x4;
        }
        if c8 {
            acc ^= x8;
        }
        table[i] = acc;
        i += 1;
    }
    table
}

const MUL9: [u8; 256] = build_mul_table(true, false, false, true);
const MUL11: [u8; 256] = build_mul_table(true, true, false, true);
const MUL13: [u8; 256] = build_mul_table(true, false, true, true);
const MUL14: [u8; 256] = build_mul_table(false, true, true, true);

/// Pre-expanded AES-128 round key schedule (11 × 16-byte round keys) cached across HLS segments.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExpandedAes128Key([[u8; 16]; 11]);

impl ExpandedAes128Key {
    #[inline]
    pub fn new(key: &[u8; 16]) -> Self {
        Self(expand_aes128_key(key))
    }
}

fn expand_aes128_key(key: &[u8; 16]) -> [[u8; 16]; 11] {
    let mut w = [[0u8; 4]; 44];
    for i in 0..4 {
        w[i] = [key[4 * i], key[4 * i + 1], key[4 * i + 2], key[4 * i + 3]];
    }
    for i in 4..44 {
        let mut temp = w[i - 1];
        if i % 4 == 0 {
            temp = [
                SBOX[temp[1] as usize] ^ RCON[i / 4 - 1],
                SBOX[temp[2] as usize],
                SBOX[temp[3] as usize],
                SBOX[temp[0] as usize],
            ];
        }
        w[i] = [
            w[i - 4][0] ^ temp[0],
            w[i - 4][1] ^ temp[1],
            w[i - 4][2] ^ temp[2],
            w[i - 4][3] ^ temp[3],
        ];
    }
    let mut rounds = [[0u8; 16]; 11];
    for (r, round) in rounds.iter_mut().enumerate() {
        for c in 0..4 {
            round[c * 4..c * 4 + 4].copy_from_slice(&w[r * 4 + c]);
        }
    }
    rounds
}

#[inline]
fn xor_round_key(state: &mut [u8; 16], rk: &[u8; 16]) {
    for (s, &k) in state.iter_mut().zip(rk.iter()) {
        *s ^= k;
    }
}

#[inline]
fn decrypt_block(rounds: &[[u8; 16]; 11], block: &[u8; 16]) -> [u8; 16] {
    let mut s = *block;

    xor_round_key(&mut s, &rounds[10]);

    for r in (1..10).rev() {
        // InvShiftRows
        let t1 = s[13];
        s[13] = s[9];
        s[9] = s[5];
        s[5] = s[1];
        s[1] = t1;
        s.swap(2, 10);
        s.swap(6, 14);
        let t3 = s[3];
        s[3] = s[7];
        s[7] = s[11];
        s[11] = s[15];
        s[15] = t3;

        // InvSubBytes + AddRoundKey
        for b in &mut s {
            *b = INV_SBOX[*b as usize];
        }
        xor_round_key(&mut s, &rounds[r]);

        // InvMixColumns via branchless GF(2^8) lookup tables
        for col in 0..4 {
            let i = col * 4;
            let (s0, s1, s2, s3) = (
                s[i] as usize,
                s[i + 1] as usize,
                s[i + 2] as usize,
                s[i + 3] as usize,
            );
            s[i] = MUL14[s0] ^ MUL11[s1] ^ MUL13[s2] ^ MUL9[s3];
            s[i + 1] = MUL9[s0] ^ MUL14[s1] ^ MUL11[s2] ^ MUL13[s3];
            s[i + 2] = MUL13[s0] ^ MUL9[s1] ^ MUL14[s2] ^ MUL11[s3];
            s[i + 3] = MUL11[s0] ^ MUL13[s1] ^ MUL9[s2] ^ MUL14[s3];
        }
    }

    // Final round (without InvMixColumns)
    let t1 = s[13];
    s[13] = s[9];
    s[9] = s[5];
    s[5] = s[1];
    s[1] = t1;
    s.swap(2, 10);
    s.swap(6, 14);
    let t3 = s[3];
    s[3] = s[7];
    s[7] = s[11];
    s[11] = s[15];
    s[15] = t3;

    for b in &mut s {
        *b = INV_SBOX[*b as usize];
    }
    xor_round_key(&mut s, &rounds[0]);
    s
}

/// Decrypts an AES-128-CBC encrypted HLS segment in place and strips PKCS#7 padding.
pub fn decrypt_aes128_cbc_pkcs7_in_place(
    buf: &mut Vec<u8>,
    round_keys: &ExpandedAes128Key,
    iv: &[u8; 16],
) -> Result<(), String> {
    if buf.is_empty() || !buf.len().is_multiple_of(16) {
        return Err(format!(
            "AES-128-CBC ciphertext length {} is not a non-zero multiple of 16",
            buf.len()
        ));
    }

    let mut prev = *iv;
    for chunk in buf.as_chunks_mut::<16>().0 {
        let ct = *chunk;
        let mut plain = decrypt_block(&round_keys.0, &ct);
        for (p, &v) in plain.iter_mut().zip(prev.iter()) {
            *p ^= v;
        }
        *chunk = plain;
        prev = ct;
    }

    let pad = *buf.last().unwrap_or(&0) as usize;
    if pad == 0 || pad > 16 || pad > buf.len() {
        return Err("Invalid PKCS#7 padding in decrypted HLS segment".to_string());
    }
    if buf[buf.len() - pad..].iter().any(|&b| b as usize != pad) {
        return Err("Corrupt PKCS#7 padding bytes in decrypted HLS segment".to_string());
    }
    buf.truncate(buf.len() - pad);
    Ok(())
}

/// Decrypts an AES-128-CBC encrypted HLS segment and strips PKCS#7 padding.
#[allow(dead_code)]
pub fn decrypt_aes128_cbc_pkcs7(
    ciphertext: &[u8],
    key: &[u8; 16],
    iv: &[u8; 16],
) -> Result<Vec<u8>, String> {
    if ciphertext.is_empty() || !ciphertext.len().is_multiple_of(16) {
        return Err(format!(
            "AES-128-CBC ciphertext length {} is not a non-zero multiple of 16",
            ciphertext.len()
        ));
    }
    let round_keys = ExpandedAes128Key::new(key);
    let mut out = ciphertext.to_vec();
    decrypt_aes128_cbc_pkcs7_in_place(&mut out, &round_keys, iv)?;
    Ok(out)
}

/// Computes the 16-byte CBC IV for segment index `seg_index` (or uses explicit IV if given).
pub fn segment_iv(explicit_iv: Option<[u8; 16]>, media_sequence: u64, seg_index: usize) -> [u8; 16] {
    if let Some(iv) = explicit_iv {
        return iv;
    }
    let seq = media_sequence as u128 + seg_index as u128;
    seq.to_be_bytes()
}

fn parse_attr<'a>(attrs: &'a str, key: &str) -> Option<&'a str> {
    if key.is_empty() {
        return None;
    }
    let mut in_quotes = false;
    let mut prev_delim = true;

    for (idx, ch) in attrs.char_indices() {
        if ch == '"' {
            in_quotes = !in_quotes;
            prev_delim = false;
            continue;
        }
        let can_match = !in_quotes && prev_delim;
        prev_delim = ch == ',' || ch.is_ascii_whitespace();
        if !can_match {
            continue;
        }
        if let Some(rest) = attrs
            .get(idx..)
            .and_then(|s| s.strip_prefix(key))
            .and_then(|s| s.strip_prefix('='))
        {
            return if let Some(quoted) = rest.strip_prefix('"') {
                quoted.split_once('"').map(|(val, _)| val)
            } else {
                let val = rest.split_once(',').map_or(rest, |(v, _)| v);
                Some(val.trim())
            };
        }
    }
    None
}

fn parse_hex_iv(raw: &str) -> Option<[u8; 16]> {
    let hex = raw.trim().strip_prefix("0x").or_else(|| raw.trim().strip_prefix("0X"))?;
    if hex.is_empty() || hex.len() > 32 {
        return None;
    }
    let padded = format!("{hex:0>32}");
    let mut out = [0u8; 16];
    for i in 0..16 {
        out[i] = u8::from_str_radix(&padded[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

/// Parses an `#EXT-X-KEY:...` line into a key directive.
pub fn parse_ext_x_key(line: &str, base_url: &Url) -> Option<HlsKeyDirective> {
    let attrs = line.trim().strip_prefix("#EXT-X-KEY:")?;
    let method = parse_attr(attrs, "METHOD")?.to_ascii_uppercase();
    if method == "NONE" {
        return Some(HlsKeyDirective::None);
    }
    if method != "AES-128" {
        return Some(HlsKeyDirective::UnsupportedDrm(method));
    }
    let uri_raw = parse_attr(attrs, "URI")?;
    if uri_raw.starts_with("skd://") {
        return Some(HlsKeyDirective::UnsupportedDrm("FairPlay".to_string()));
    }
    let resolved = if uri_raw.starts_with("http://") || uri_raw.starts_with("https://") {
        uri_raw.to_string()
    } else {
        base_url
            .join(uri_raw)
            .map(|u| u.to_string())
            .unwrap_or_else(|_| uri_raw.to_string())
    };
    let iv = parse_attr(attrs, "IV").and_then(parse_hex_iv);
    Some(HlsKeyDirective::Aes128 { uri: resolved, iv })
}

/// If `content` is a Master HLS playlist (`#EXT-X-STREAM-INF`), selects the highest-bandwidth
/// variant media playlist URL. Returns `None` for standard media playlists.
pub fn resolve_master_m3u8_variant(content: &str, base_url: &str) -> Option<String> {
    if !content.contains("#EXT-X-STREAM-INF") {
        return None;
    }
    let base = Url::parse(base_url).ok()?;
    let mut pending_bw: Option<u64> = None;
    let mut best: Option<(u64, String)> = None;

    for raw in content.lines() {
        let line = raw.trim();
        if let Some(attrs) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            let bw = parse_attr(attrs, "BANDWIDTH")
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(0);
            pending_bw = Some(bw);
            continue;
        }
        if line.starts_with('#') || line.is_empty() {
            continue;
        }
        if let Some(bw) = pending_bw.take() {
            let resolved = if line.starts_with("http://") || line.starts_with("https://") {
                line.to_string()
            } else {
                base.join(line).map(|u| u.to_string()).unwrap_or_else(|_| line.to_string())
            };
            if best.as_ref().is_none_or(|(b, _)| bw >= *b) {
                best = Some((bw, resolved));
            }
        }
    }
    best.map(|(_, url)| url)
}

/// Strips 188-byte MPEG-TS containers in place into raw elementary audio packets (ADTS AAC / MP3)
/// so Symphonia can decode `.ts` HLS audio segments with zero extra heap allocations.
/// Leaves `buf` unchanged if it is not an MPEG-TS segment or contains no audio payload.
pub fn unwrap_mpeg_ts_audio_in_place(buf: &mut Vec<u8>) {
    if buf.len() < 188 || buf[0] != 0x47 || (buf.len() >= 376 && buf[188] != 0x47) {
        return;
    }

    let num_pkts = buf.len() / 188;
    let mut pmt_pid: Option<u16> = None;
    let mut audio_pid: Option<u16> = None;
    let mut active_audio_stream = false;
    let mut write_pos = 0usize;

    for pkt_idx in 0..num_pkts {
        let pkt_start = pkt_idx * 188;
        let pkt = &buf[pkt_start..pkt_start + 188];
        if pkt[0] != 0x47 {
            continue;
        }
        let pusi = pkt[1] & 0x40 != 0;
        let pid = (((pkt[1] & 0x1F) as u16) << 8) | pkt[2] as u16;
        let afc = (pkt[3] >> 4) & 0x03;
        if afc == 0 || afc == 2 {
            continue;
        }
        let mut offset = 4usize;
        if afc == 3 {
            let adapt_len = pkt[4] as usize;
            offset = 5 + adapt_len;
        }
        if offset >= 188 {
            continue;
        }
        let payload = &pkt[offset..];

        // Parse PAT (PID 0) to locate PMT PID
        if pid == 0 && pmt_pid.is_none() && pusi {
            let Some(&ptr_field) = payload.first() else {
                if write_pos == 0 {
                    return;
                }
                continue;
            };
            let Some(table) = payload.get(1 + ptr_field as usize..) else {
                if write_pos == 0 {
                    return;
                }
                continue;
            };
            if table.len() >= 12 && table[0] == 0x00 {
                let sec_len =
                    ((((table[1] & 0x0F) as usize) << 8) | table[2] as usize).min(table.len() - 3);
                let mut pos = 8;
                let end = 3 + sec_len.saturating_sub(4);
                while pos + 4 <= end && pos + 4 <= table.len() {
                    let prog = u16::from_be_bytes([table[pos], table[pos + 1]]);
                    let candidate_pid =
                        (((table[pos + 2] & 0x1F) as u16) << 8) | table[pos + 3] as u16;
                    if prog != 0 {
                        pmt_pid = Some(candidate_pid);
                        break;
                    }
                    pos += 4;
                }
            }
            continue;
        }

        // Parse PMT to find audio elementary PID (MP3/MPEG audio or ADTS AAC)
        if pmt_pid == Some(pid) && audio_pid.is_none() && pusi {
            if let Some(&ptr_field) = payload.first() {
                if let Some(table) = payload.get(1 + ptr_field as usize..) {
                    if table.len() >= 12 && table[0] == 0x02 {
                        let sec_len = ((((table[1] & 0x0F) as usize) << 8) | table[2] as usize)
                            .min(table.len() - 3);
                        let prog_info_len =
                            (((table[10] & 0x0F) as usize) << 8) | table[11] as usize;
                        let mut pos = 12 + prog_info_len;
                        let end = 3 + sec_len.saturating_sub(4);
                        while pos + 5 <= end && pos + 5 <= table.len() {
                            let stream_type = table[pos];
                            let es_pid =
                                (((table[pos + 1] & 0x1F) as u16) << 8) | table[pos + 2] as u16;
                            let es_info_len =
                                (((table[pos + 3] & 0x0F) as usize) << 8) | table[pos + 4] as usize;
                            if matches!(stream_type, 0x03 | 0x04 | 0x0F | 0x11) {
                                audio_pid = Some(es_pid);
                                break;
                            }
                            pos += 5 + es_info_len;
                        }
                    }
                }
            }
            continue;
        }

        if pid == 0x1FFF || pmt_pid == Some(pid) || pid == 0 {
            continue;
        }
        if audio_pid.is_some_and(|a| a != pid) {
            continue;
        }

        let mut copy_range: Option<(usize, usize)> = None;
        if pusi {
            if payload.len() >= 9
                && payload[0] == 0x00
                && payload[1] == 0x00
                && payload[2] == 0x01
                && (0xC0..=0xDF).contains(&payload[3])
            {
                active_audio_stream = true;
                if audio_pid.is_none() {
                    audio_pid = Some(pid);
                }
                let hdr_len = 9 + payload[8] as usize;
                if hdr_len < payload.len() {
                    copy_range = Some((pkt_start + offset + hdr_len, pkt_start + 188));
                }
            } else {
                active_audio_stream = false;
            }
        } else if active_audio_stream {
            copy_range = Some((pkt_start + offset, pkt_start + 188));
        }

        if let Some((src_start, src_end)) = copy_range {
            let count = src_end - src_start;
            buf.copy_within(src_start..src_end, write_pos);
            write_pos += count;
        }
    }

    if write_pos > 0 {
        buf.truncate(write_pos);
    }
}

/// Strips 188-byte MPEG-TS containers into raw elementary audio packets (ADTS AAC / MP3)
/// so Symphonia can decode `.ts` HLS audio segments seamlessly.
#[allow(dead_code)]
pub fn unwrap_mpeg_ts_audio(data: &[u8]) -> Option<Vec<u8>> {
    if data.len() < 188 || data[0] != 0x47 || (data.len() >= 376 && data[188] != 0x47) {
        return None;
    }
    let orig_len = data.len();
    let mut buf = data.to_vec();
    unwrap_mpeg_ts_audio_in_place(&mut buf);
    (buf.len() < orig_len).then_some(buf)
}

#[inline]
pub(crate) fn parse_bmff_box_header(buf: &[u8], pos: usize) -> Option<(usize, usize, [u8; 4])> {
    if pos.checked_add(8)? > buf.len() {
        return None;
    }
    let raw_size = u32::from_be_bytes([buf[pos], buf[pos + 1], buf[pos + 2], buf[pos + 3]]);
    let typ = [buf[pos + 4], buf[pos + 5], buf[pos + 6], buf[pos + 7]];
    let (box_len, hdr_len) = match raw_size {
        0 => (buf.len() - pos, 8usize),
        1 => {
            if pos.checked_add(16)? > buf.len() {
                return None;
            }
            let large = u64::from_be_bytes([
                buf[pos + 8],
                buf[pos + 9],
                buf[pos + 10],
                buf[pos + 11],
                buf[pos + 12],
                buf[pos + 13],
                buf[pos + 14],
                buf[pos + 15],
            ]);
            let len = usize::try_from(large).ok()?;
            if len < 16 {
                return None;
            }
            (len, 16usize)
        }
        n => {
            let len = n as usize;
            if len < 8 {
                return None;
            }
            (len, 8usize)
        }
    };
    if pos.checked_add(box_len)? > buf.len() {
        return None;
    }
    Some((box_len, hdr_len, typ))
}

fn moof_uses_explicit_base_data_offset(moof_body: &[u8]) -> bool {
    let mut pos = 0usize;
    while pos < moof_body.len() {
        let Some((box_len, hdr_len, typ)) = parse_bmff_box_header(moof_body, pos) else {
            return true;
        };
        if &typ == b"traf" {
            let traf_body = &moof_body[pos + hdr_len..pos + box_len];
            let mut tpos = 0usize;
            while tpos < traf_body.len() {
                let Some((tlen, thdr, ttyp)) = parse_bmff_box_header(traf_body, tpos) else {
                    return true;
                };
                if &ttyp == b"tfhd" && tlen >= thdr + 4 {
                    let flags = u32::from_be_bytes([
                        0,
                        traf_body[tpos + thdr + 1],
                        traf_body[tpos + thdr + 2],
                        traf_body[tpos + thdr + 3],
                    ]);
                    if flags & 0x000001 != 0 {
                        return true;
                    }
                }
                tpos += tlen;
            }
        }
        pos += box_len;
    }
    false
}

#[inline]
fn is_fmp4_segment_index_box(typ: &[u8; 4]) -> bool {
    matches!(typ, b"styp" | b"sidx" | b"ssix" | b"emsg" | b"prft")
}

// Per-segment styp/sidx boxes declare 1 subsegment (~8–10s), making Stagefright stop after seg 0.
pub fn sanitize_fmp4_media_segment_in_place(buf: &mut Vec<u8>) {
    let Some((_, _, first_typ)) = parse_bmff_box_header(buf, 0) else {
        return;
    };
    if !is_fmp4_segment_index_box(&first_typ) && !matches!(&first_typ, b"moof" | b"free" | b"skip")
    {
        return;
    }

    let mut pos = 0usize;
    let mut saw_moof = false;
    let mut saw_strip = false;
    while pos < buf.len() {
        let Some((box_len, hdr_len, typ)) = parse_bmff_box_header(buf, pos) else {
            return;
        };
        if matches!(&typ, b"ftyp" | b"moov") {
            return;
        }
        if &typ == b"moof" {
            if moof_uses_explicit_base_data_offset(&buf[pos + hdr_len..pos + box_len]) {
                return;
            }
            saw_moof = true;
        } else if is_fmp4_segment_index_box(&typ) {
            saw_strip = true;
        }
        pos += box_len;
    }

    if !saw_moof || !saw_strip {
        return;
    }

    let mut read_pos = 0usize;
    let mut write_pos = 0usize;
    while read_pos < buf.len() {
        let Some((box_len, _, typ)) = parse_bmff_box_header(buf, read_pos) else {
            break;
        };
        if !is_fmp4_segment_index_box(&typ) {
            if write_pos != read_pos {
                buf.copy_within(read_pos..read_pos + box_len, write_pos);
            }
            write_pos += box_len;
        }
        read_pos += box_len;
    }
    if write_pos > 0 {
        buf.truncate(write_pos);
    }
}

#[inline]
fn scaled_ticks_u64(duration_secs: f64, timescale: u32) -> u64 {
    ((duration_secs * f64::from(timescale)).round() as u64).max(1)
}

#[inline]
fn scaled_ticks_u32(duration_secs: f64, timescale: u32) -> u32 {
    scaled_ticks_u64(duration_secs, timescale).min(u64::from(u32::MAX - 1)) as u32
}

#[inline]
fn read_be_u32(buf: &[u8], off: usize) -> u32 {
    u32::from_be_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

#[inline]
fn read_be_u64(buf: &[u8], off: usize) -> u64 {
    u64::from_be_bytes([
        buf[off],
        buf[off + 1],
        buf[off + 2],
        buf[off + 3],
        buf[off + 4],
        buf[off + 5],
        buf[off + 6],
        buf[off + 7],
    ])
}

#[inline]
fn patch_u32_if_zero(buf: &mut [u8], off: usize, val: u32) {
    if read_be_u32(buf, off) == 0 {
        buf[off..off + 4].copy_from_slice(&val.to_be_bytes());
    }
}

#[inline]
fn patch_u64_if_zero(buf: &mut [u8], off: usize, val: u64) {
    if read_be_u64(buf, off) == 0 {
        buf[off..off + 8].copy_from_slice(&val.to_be_bytes());
    }
}

// SoundCloud init.mp4 sets mvhd/tkhd/elst/mdhd duration=0; patching enables full duration & seeking.
pub fn patch_fmp4_init_duration_in_place(buf: &mut [u8], duration_secs: f64) {
    if !duration_secs.is_finite() || duration_secs <= 1.0 {
        return;
    }

    let mut pos = 0usize;
    while pos < buf.len() {
        let Some((box_len, hdr_len, typ)) = parse_bmff_box_header(buf, pos) else {
            return;
        };
        if &typ == b"moov" {
            let moov_start = pos + hdr_len;
            let moov_end = pos + box_len;
            let mut movie_ts = 0u32;

            let mut mpos = moov_start;
            while mpos < moov_end {
                let Some((mlen, mhdr, mtyp)) = parse_bmff_box_header(&buf[..moov_end], mpos) else {
                    break;
                };
                if &mtyp == b"mvhd" && mlen >= mhdr + 20 {
                    let ver = buf[mpos + mhdr];
                    if ver == 0 {
                        movie_ts = read_be_u32(buf, mpos + mhdr + 12);
                        if movie_ts > 0 {
                            patch_u32_if_zero(
                                buf,
                                mpos + mhdr + 16,
                                scaled_ticks_u32(duration_secs, movie_ts),
                            );
                        }
                    } else if ver == 1 && mlen >= mhdr + 32 {
                        movie_ts = read_be_u32(buf, mpos + mhdr + 20);
                        if movie_ts > 0 {
                            patch_u64_if_zero(
                                buf,
                                mpos + mhdr + 24,
                                scaled_ticks_u64(duration_secs, movie_ts),
                            );
                        }
                    }
                    break;
                }
                mpos += mlen;
            }

            let movie_dur_u32 = (movie_ts > 0).then(|| scaled_ticks_u32(duration_secs, movie_ts));
            let movie_dur_u64 = (movie_ts > 0).then(|| scaled_ticks_u64(duration_secs, movie_ts));

            let mut cpos = moov_start;
            while cpos < moov_end {
                let Some((clen, chdr, ctyp)) = parse_bmff_box_header(&buf[..moov_end], cpos) else {
                    break;
                };
                if &ctyp == b"mvex" && movie_ts > 0 {
                    let mvex_end = cpos + clen;
                    let mut xpos = cpos + chdr;
                    while xpos < mvex_end {
                        let Some((xlen, xhdr, xtyp)) =
                            parse_bmff_box_header(&buf[..mvex_end], xpos)
                        else {
                            break;
                        };
                        if &xtyp == b"mehd" && xlen >= xhdr + 8 {
                            let ver = buf[xpos + xhdr];
                            if ver == 0 {
                                patch_u32_if_zero(buf, xpos + xhdr + 4, movie_dur_u32.unwrap());
                            } else if ver == 1 && xlen >= xhdr + 12 {
                                patch_u64_if_zero(buf, xpos + xhdr + 4, movie_dur_u64.unwrap());
                            }
                        }
                        xpos += xlen;
                    }
                } else if &ctyp == b"trak" {
                    let trak_end = cpos + clen;
                    let mut kpos = cpos + chdr;
                    while kpos < trak_end {
                        let Some((klen, khdr, ktyp)) =
                            parse_bmff_box_header(&buf[..trak_end], kpos)
                        else {
                            break;
                        };
                        if &ktyp == b"tkhd" && movie_ts > 0 && klen >= khdr + 24 {
                            let ver = buf[kpos + khdr];
                            if ver == 0 {
                                patch_u32_if_zero(buf, kpos + khdr + 20, movie_dur_u32.unwrap());
                            } else if ver == 1 && klen >= khdr + 36 {
                                patch_u64_if_zero(buf, kpos + khdr + 28, movie_dur_u64.unwrap());
                            }
                        } else if &ktyp == b"edts" && movie_ts > 0 {
                            let edts_end = kpos + klen;
                            let mut epos = kpos + khdr;
                            while epos < edts_end {
                                let Some((elen, ehdr, etyp)) =
                                    parse_bmff_box_header(&buf[..edts_end], epos)
                                else {
                                    break;
                                };
                                if &etyp == b"elst" && elen >= ehdr + 20 {
                                    let ver = buf[epos + ehdr];
                                    let cnt = read_be_u32(buf, epos + ehdr + 4);
                                    if cnt == 1 && ver == 0 {
                                        let mtime = read_be_u32(buf, epos + ehdr + 12) as i32;
                                        if mtime >= 0 {
                                            patch_u32_if_zero(
                                                buf,
                                                epos + ehdr + 8,
                                                movie_dur_u32.unwrap(),
                                            );
                                        }
                                    } else if cnt == 1 && ver == 1 && elen >= ehdr + 28 {
                                        let mtime = read_be_u64(buf, epos + ehdr + 16) as i64;
                                        if mtime >= 0 {
                                            patch_u64_if_zero(
                                                buf,
                                                epos + ehdr + 8,
                                                movie_dur_u64.unwrap(),
                                            );
                                        }
                                    }
                                }
                                epos += elen;
                            }
                        } else if &ktyp == b"mdia" {
                            let mdia_end = kpos + klen;
                            let mut dpos = kpos + khdr;
                            while dpos < mdia_end {
                                let Some((dlen, dhdr, dtyp)) =
                                    parse_bmff_box_header(&buf[..mdia_end], dpos)
                                else {
                                    break;
                                };
                                if &dtyp == b"mdhd" && dlen >= dhdr + 20 {
                                    let ver = buf[dpos + dhdr];
                                    if ver == 0 {
                                        let ts = read_be_u32(buf, dpos + dhdr + 12);
                                        if ts > 0 {
                                            patch_u32_if_zero(
                                                buf,
                                                dpos + dhdr + 16,
                                                scaled_ticks_u32(duration_secs, ts),
                                            );
                                        }
                                    } else if ver == 1 && dlen >= dhdr + 32 {
                                        let ts = read_be_u32(buf, dpos + dhdr + 20);
                                        if ts > 0 {
                                            patch_u64_if_zero(
                                                buf,
                                                dpos + dhdr + 24,
                                                scaled_ticks_u64(duration_secs, ts),
                                            );
                                        }
                                    }
                                }
                                dpos += dlen;
                            }
                        }
                        kpos += klen;
                    }
                }
                cpos += clen;
            }
            return;
        }
        pos += box_len;
    }
}

fn mp3_layer3_frame_len(hdr: [u8; 4]) -> Option<usize> {
    if hdr[0] != 0xFF || (hdr[1] & 0xE0) != 0xE0 {
        return None;
    }
    let ver_bits = (hdr[1] >> 3) & 0x03;
    let layer_bits = (hdr[1] >> 1) & 0x03;
    if ver_bits == 0x01 || layer_bits != 0x01 {
        return None;
    }
    let br_idx = (hdr[2] >> 4) as usize;
    let sr_idx = ((hdr[2] >> 2) & 0x03) as usize;
    if br_idx == 0 || br_idx == 15 || sr_idx == 3 {
        return None;
    }
    let pad = ((hdr[2] >> 1) & 0x01) as usize;
    let sr = match ver_bits {
        3 => [44_100usize, 48_000, 32_000][sr_idx],
        2 => [22_050usize, 24_000, 16_000][sr_idx],
        _ => [11_025usize, 12_000, 8_000][sr_idx],
    };
    let br_kbps = if ver_bits == 3 {
        [0usize, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320][br_idx]
    } else {
        [0usize, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160][br_idx]
    };
    let coeff = if ver_bits == 3 { 144_000 } else { 72_000 };
    Some((coeff * br_kbps) / sr + pad)
}

// Strips per-segment Xing/Info/VBRI VBR headers and trailing-segment ID3v2 tags on MP3 HLS.
pub fn sanitize_hls_mp3_segment_in_place(buf: &mut Vec<u8>, strip_id3: bool, strip_xing: bool) {
    if !strip_id3 && !strip_xing {
        return;
    }
    let mut id3_end = 0usize;
    if buf.len() >= 10
        && &buf[0..3] == b"ID3"
        && ((buf[6] | buf[7] | buf[8] | buf[9]) & 0x80) == 0
    {
        let body = ((buf[6] as usize) << 21)
            | ((buf[7] as usize) << 14)
            | ((buf[8] as usize) << 7)
            | (buf[9] as usize);
        let footer = if buf[5] & 0x10 != 0 { 10 } else { 0 };
        let candidate = 10 + body + footer;
        if candidate < buf.len() {
            id3_end = candidate;
        }
    }

    let frame_start = id3_end;
    let mut frame_end = frame_start;
    if strip_xing && frame_start + 4 <= buf.len() {
        let hdr = [
            buf[frame_start],
            buf[frame_start + 1],
            buf[frame_start + 2],
            buf[frame_start + 3],
        ];
        if let Some(flen) = mp3_layer3_frame_len(hdr) {
            if frame_start + flen < buf.len() {
                let frame_payload = &buf[frame_start + 4..frame_start + flen];
                if frame_payload
                    .windows(4)
                    .any(|w| matches!(w, b"Xing" | b"Info" | b"VBRI"))
                {
                    frame_end = frame_start + flen;
                }
            }
        }
    }

    let keep_id3 = !strip_id3 && id3_end > 0;
    let drop_id3 = strip_id3 && id3_end > 0;
    let drop_xing = frame_end > frame_start;
    if !drop_id3 && !drop_xing {
        return;
    }

    let mut write_pos = if keep_id3 { id3_end } else { 0 };
    let tail_start = frame_end;
    let tail_len = buf.len() - tail_start;
    if tail_len == 0 {
        return;
    }
    if tail_start != write_pos {
        buf.copy_within(tail_start.., write_pos);
    }
    write_pos += tail_len;
    buf.truncate(write_pos);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gf_mul(mut a: u8, mut b: u8) -> u8 {
        let mut p = 0u8;
        for _ in 0..8 {
            if b & 1 != 0 {
                p ^= a;
            }
            a = xtime(a);
            b >>= 1;
        }
        p
    }

    fn encrypt_block_for_test(rounds: &[[u8; 16]; 11], block: &[u8; 16]) -> [u8; 16] {
        let mut s = *block;
        xor_round_key(&mut s, &rounds[0]);

        for round in &rounds[1..10] {
            for b in &mut s {
                *b = SBOX[*b as usize];
            }
            let t1 = s[1];
            s[1] = s[5];
            s[5] = s[9];
            s[9] = s[13];
            s[13] = t1;
            s.swap(2, 10);
            s.swap(6, 14);
            let t3 = s[15];
            s[15] = s[11];
            s[11] = s[7];
            s[7] = s[3];
            s[3] = t3;

            for col in 0..4 {
                let i = col * 4;
                let (s0, s1, s2, s3) = (s[i], s[i + 1], s[i + 2], s[i + 3]);
                let t = s0 ^ s1 ^ s2 ^ s3;
                s[i] = s0 ^ t ^ xtime(s0 ^ s1);
                s[i + 1] = s1 ^ t ^ xtime(s1 ^ s2);
                s[i + 2] = s2 ^ t ^ xtime(s2 ^ s3);
                s[i + 3] = s3 ^ t ^ xtime(s3 ^ s0);
            }
            xor_round_key(&mut s, round);
        }

        for b in &mut s {
            *b = SBOX[*b as usize];
        }
        let t1 = s[1];
        s[1] = s[5];
        s[5] = s[9];
        s[9] = s[13];
        s[13] = t1;
        s.swap(2, 10);
        s.swap(6, 14);
        let t3 = s[15];
        s[15] = s[11];
        s[11] = s[7];
        s[7] = s[3];
        s[3] = t3;
        xor_round_key(&mut s, &rounds[10]);
        s
    }

    fn encrypt_aes128_cbc_pkcs7_for_test(
        plaintext: &[u8],
        key: &[u8; 16],
        iv: &[u8; 16],
    ) -> Vec<u8> {
        let rounds = expand_aes128_key(key);
        let pad = 16 - (plaintext.len() % 16);
        let mut padded = Vec::with_capacity(plaintext.len() + pad);
        padded.extend_from_slice(plaintext);
        padded.resize(plaintext.len() + pad, pad as u8);

        let mut prev = *iv;
        for chunk in padded.as_chunks_mut::<16>().0 {
            for (b, &v) in chunk.iter_mut().zip(prev.iter()) {
                *b ^= v;
            }
            let ct = encrypt_block_for_test(&rounds, chunk);
            *chunk = ct;
            prev = ct;
        }
        padded
    }

    fn inv_sbox_matches_sbox() {
        for (i, &s) in SBOX.iter().enumerate() {
            assert_eq!(INV_SBOX[s as usize] as usize, i);
        }
    }

    #[test]
    fn gf_mul_const_tables_match_bitwise_gf_mul_for_all_256_inputs() {
        for x in 0u8..=255u8 {
            let idx = x as usize;
            assert_eq!(MUL9[idx], gf_mul(x, 0x09), "MUL9 mismatch at {x:#04x}");
            assert_eq!(MUL11[idx], gf_mul(x, 0x0b), "MUL11 mismatch at {x:#04x}");
            assert_eq!(MUL13[idx], gf_mul(x, 0x0d), "MUL13 mismatch at {x:#04x}");
            assert_eq!(MUL14[idx], gf_mul(x, 0x0e), "MUL14 mismatch at {x:#04x}");
        }
    }

    #[test]
    fn aes128_cbc_decrypts_rfc3602_case1_plus_pkcs7() {
        inv_sbox_matches_sbox();
        // AES-128-CBC test: encrypt known 16-byte plaintext with RFC 3602 key & IV, verify round-trip
        // Using NIST FIPS-197 Appendix B block vector:
        // Key: 2b7e151628aed2a6abf7158809cf4f3c
        // Pt : 3243f6a8885a308d313198a2e0370734
        // Ct : 3925841d02dc09fbdc118597196a0b32
        let key: [u8; 16] = [
            0x2b, 0x7e, 0x15, 0x16, 0x28, 0xae, 0xd2, 0xa6, 0xab, 0xf7, 0x15, 0x88, 0x09, 0xcf,
            0x4f, 0x3c,
        ];
        let rounds = expand_aes128_key(&key);
        let ct: [u8; 16] = [
            0x39, 0x25, 0x84, 0x1d, 0x02, 0xdc, 0x09, 0xfb, 0xdc, 0x11, 0x85, 0x97, 0x19, 0x6a,
            0x0b, 0x32,
        ];
        let pt: [u8; 16] = [
            0x32, 0x43, 0xf6, 0xa8, 0x88, 0x5a, 0x30, 0x8d, 0x31, 0x31, 0x98, 0xa2, 0xe0, 0x37,
            0x07, 0x34,
        ];
        assert_eq!(encrypt_block_for_test(&rounds, &pt), ct);
        assert_eq!(decrypt_block(&rounds, &ct), pt);

        // RFC 3602 Case #1 (key = 06a92140..., iv = 3dafba42..., pt = "Single block msg" [16 bytes])
        let rfc_key: [u8; 16] = [
            0x06, 0xa9, 0x21, 0x40, 0x36, 0xb8, 0xa1, 0x5b, 0x51, 0x2e, 0x03, 0xd5, 0x34, 0x12,
            0x00, 0x06,
        ];
        let rfc_iv: [u8; 16] = [
            0x3d, 0xaf, 0xba, 0x42, 0x9d, 0x9e, 0xb4, 0x30, 0xb4, 0x22, 0xda, 0x80, 0x2c, 0x9f,
            0xac, 0x41,
        ];
        let rfc_ct: [u8; 16] = [
            0xe3, 0x53, 0x77, 0x9c, 0x10, 0x79, 0xae, 0xb8, 0x27, 0x08, 0x94, 0x2d, 0xbe, 0x77,
            0x18, 0x1a,
        ];
        let rfc_rounds = expand_aes128_key(&rfc_key);
        let mut block = decrypt_block(&rfc_rounds, &rfc_ct);
        xor_round_key(&mut block, &rfc_iv);
        assert_eq!(&block, b"Single block msg");
    }

    #[test]
    fn aes128_cbc_pkcs7_in_place_decrypts_multi_block_without_reallocation() {
        let key: [u8; 16] = [
            0xc2, 0x86, 0x69, 0x6d, 0x88, 0x7c, 0x9a, 0xa0, 0x61, 0x1b, 0xbb, 0x3e, 0x20, 0x25,
            0xa4, 0x5a,
        ];
        let iv: [u8; 16] = [
            0x56, 0x2e, 0x17, 0x99, 0x6d, 0x09, 0x3d, 0x28, 0xdd, 0xb3, 0xba, 0x69, 0x5a, 0x2e,
            0x6f, 0x58,
        ];
        let expanded = ExpandedAes128Key::new(&key);

        for len in [1usize, 15, 16, 31, 32, 100, 512] {
            let expected: Vec<u8> = (0..len).map(|i| (i.wrapping_mul(37) ^ 0xA5) as u8).collect();
            let ct = encrypt_aes128_cbc_pkcs7_for_test(&expected, &key, &iv);
            let via_wrapper = decrypt_aes128_cbc_pkcs7(&ct, &key, &iv).unwrap();
            assert_eq!(via_wrapper, expected);

            let mut in_place = ct;
            let orig_ptr = in_place.as_ptr();
            decrypt_aes128_cbc_pkcs7_in_place(&mut in_place, &expanded, &iv).unwrap();
            assert_eq!(in_place.as_ptr(), orig_ptr, "must decrypt in place without reallocating");
            assert_eq!(in_place, expected);
        }

        let mut bad_len = vec![0u8; 17];
        assert!(decrypt_aes128_cbc_pkcs7_in_place(&mut bad_len, &expanded, &iv).is_err());

        let mut corrupt_pad = encrypt_aes128_cbc_pkcs7_for_test(b"hello world", &key, &iv);
        *corrupt_pad.last_mut().unwrap() ^= 0x01;
        assert!(decrypt_aes128_cbc_pkcs7_in_place(&mut corrupt_pad, &expanded, &iv).is_err());
    }

    #[test]
    fn parses_ext_x_key_and_computes_implicit_iv() {
        let base = Url::parse("https://cdn.example.com/hls/playlist.m3u8").unwrap();
        let line = r#"#EXT-X-KEY:METHOD=AES-128,URI="key.bin",IV=0x0000000000000000000000000000002A"#;
        let dir = parse_ext_x_key(line, &base).unwrap();
        let mut expected_iv = [0u8; 16];
        expected_iv[15] = 0x2A;
        assert_eq!(
            dir,
            HlsKeyDirective::Aes128 {
                uri: "https://cdn.example.com/hls/key.bin".to_string(),
                iv: Some(expected_iv),
            }
        );

        let auto_iv = segment_iv(None, 10, 5);
        assert_eq!(u128::from_be_bytes(auto_iv), 15);
    }

    #[test]
    fn resolves_highest_bandwidth_master_variant() {
        let master = "\
#EXTM3U
#EXT-X-STREAM-INF:BANDWIDTH=64000,CODECS=\"mp4a.40.2\"
low/playlist.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=256000,CODECS=\"mp4a.40.2\"
high/playlist.m3u8
";
        let picked = resolve_master_m3u8_variant(master, "https://sc.example/abr/master.m3u8");
        assert_eq!(picked.as_deref(), Some("https://sc.example/abr/high/playlist.m3u8"));
    }

    #[test]
    fn parse_attr_respects_rfc8216_delimiters_and_quoted_strings() {
        let master = "\
#EXTM3U
#EXT-X-STREAM-INF:AVERAGE-BANDWIDTH=64000,BANDWIDTH=256000,CODECS=\"mp4a.40.2\"
high/playlist.m3u8
#EXT-X-STREAM-INF:AVERAGE-BANDWIDTH=220000,BANDWIDTH=128000,CODECS=\"mp4a.40.2\"
mid/playlist.m3u8
";
        let picked = resolve_master_m3u8_variant(master, "https://sc.example/abr/master.m3u8");
        assert_eq!(
            picked.as_deref(),
            Some("https://sc.example/abr/high/playlist.m3u8")
        );

        let base = Url::parse("https://cdn.example.com/hls/playlist.m3u8").unwrap();
        let key_line = r#"#EXT-X-KEY:METHOD=AES-128,URI="https://keys.example.com/k?IV=1&METHOD=NONE,IV=0x99",IV=0x0000000000000000000000000000007B"#;
        let dir = parse_ext_x_key(key_line, &base).unwrap();
        let mut expected_iv = [0u8; 16];
        expected_iv[15] = 0x7B;
        assert_eq!(
            dir,
            HlsKeyDirective::Aes128 {
                uri: "https://keys.example.com/k?IV=1&METHOD=NONE,IV=0x99".to_string(),
                iv: Some(expected_iv),
            }
        );

        assert_eq!(
            parse_attr("AVERAGE-BANDWIDTH=64000, BANDWIDTH=256000", "BANDWIDTH"),
            Some("256000")
        );
        assert_eq!(parse_attr("AVERAGE-BANDWIDTH=64000", "BANDWIDTH"), None);
    }

    #[test]
    fn unwraps_synthetic_mpeg_ts_pes_audio() {
        let mut ts = vec![0u8; 188];
        ts[0] = 0x47;
        ts[1] = 0x41; // PUSI + PID 0x0100
        ts[2] = 0x00;
        ts[3] = 0x10; // payload only
        // PES header: 00 00 01 C0 + 2 len + 2 flags + 1 hdr_len(0) = 9 bytes
        ts[4..13].copy_from_slice(&[0x00, 0x00, 0x01, 0xC0, 0x00, 0x00, 0x80, 0x00, 0x00]);
        ts[13..19].copy_from_slice(b"ADTS99");
        let extracted = unwrap_mpeg_ts_audio(&ts).expect("audio extracted");
        assert!(extracted.starts_with(b"ADTS99"));
    }

    #[test]
    fn unwrap_mpeg_ts_audio_in_place_extracts_pat_pmt_pes_without_reallocation() {
        let mut ts = vec![0u8; 188 * 5];

        // Packet 0: PAT (PID 0x0000 -> Program 1 PMT at PID 0x1000)
        ts[0] = 0x47;
        ts[1] = 0x40;
        ts[2] = 0x00;
        ts[3] = 0x10;
        ts[4] = 0x00; // pointer_field = 0
        // table_id=0x00, section_length=13 (0x000D), tsid=1, ver/cur=0xC1, sec=0, last=0, prog=1, pmt_pid=0x1000, crc=0
        ts[5..21].copy_from_slice(&[
            0x00, 0xB0, 0x0D, 0x00, 0x01, 0xC1, 0x00, 0x00, 0x00, 0x01, 0xF0, 0x00, 0x00, 0x00,
            0x00, 0x00,
        ]);

        // Packet 1: PMT (PID 0x1000 -> ADTS AAC stream_type=0x0F at PID 0x0101)
        let p1 = 188;
        ts[p1] = 0x47;
        ts[p1 + 1] = 0x50; // PUSI + PID 0x1000
        ts[p1 + 2] = 0x00;
        ts[p1 + 3] = 0x10;
        ts[p1 + 4] = 0x00; // pointer_field = 0
        // table_id=0x02, section_length=18 (0x0012), prog=1, ver=0xC1, sec=0, last=0, pcr=0xE101, prog_info_len=0,
        // stream_type=0x0F, es_pid=0xE101 (0x0101), es_info_len=0, crc=0
        ts[p1 + 5..p1 + 26].copy_from_slice(&[
            0x02, 0xB0, 0x12, 0x00, 0x01, 0xC1, 0x00, 0x00, 0xE1, 0x01, 0xF0, 0x00, 0x0F, 0xE1,
            0x01, 0xF0, 0x00, 0x00, 0x00, 0x00, 0x00,
        ]);

        // Packet 2: Non-audio PID 0x0102 (must be skipped)
        let p2 = 188 * 2;
        ts[p2] = 0x47;
        ts[p2 + 1] = 0x41;
        ts[p2 + 2] = 0x02;
        ts[p2 + 3] = 0x10;
        ts[p2 + 4..p2 + 16].copy_from_slice(b"VIDEO_IGNORE");

        // Packet 3: Audio PID 0x0101 PUSI with 4-byte adaptation field + PES header + payload1
        let p3 = 188 * 3;
        ts[p3] = 0x47;
        ts[p3 + 1] = 0x41; // PUSI + PID 0x0101
        ts[p3 + 2] = 0x01;
        ts[p3 + 3] = 0x30; // adaptation + payload (afc = 3)
        ts[p3 + 4] = 3; // adaptation_field_length = 3 -> payload starts at offset 8
        ts[p3 + 8..p3 + 17].copy_from_slice(&[0x00, 0x00, 0x01, 0xC0, 0x00, 0x00, 0x80, 0x00, 0x00]);
        let chunk1: Vec<u8> = (0..(188 - 17)).map(|i| (i as u8) ^ 0x5A).collect();
        ts[p3 + 17..p3 + 188].copy_from_slice(&chunk1);

        // Packet 4: Audio PID 0x0101 continuation packet (PUSI = 0)
        let p4 = 188 * 4;
        ts[p4] = 0x47;
        ts[p4 + 1] = 0x01; // PID 0x0101, PUSI = 0
        ts[p4 + 2] = 0x01;
        ts[p4 + 3] = 0x10; // payload only
        let chunk2: Vec<u8> = (0..184).map(|i| (i as u8).wrapping_add(11)).collect();
        ts[p4 + 4..p4 + 188].copy_from_slice(&chunk2);

        let mut expected = chunk1;
        expected.extend_from_slice(&chunk2);

        let wrapped_res = unwrap_mpeg_ts_audio(&ts).expect("allocating wrapper extracts audio");
        assert_eq!(wrapped_res, expected);

        let orig_ptr = ts.as_ptr();
        unwrap_mpeg_ts_audio_in_place(&mut ts);
        assert_eq!(ts.as_ptr(), orig_ptr, "must unwrap TS in place without reallocating");
        assert_eq!(ts, expected);

        // Non-TS buffers (e.g. fMP4 / Ogg) must remain completely untouched.
        let mut fmp4 = b"\x00\x00\x00\x18ftypiso5\x00\x00\x00\x00iso5mp41".to_vec();
        let before = fmp4.clone();
        unwrap_mpeg_ts_audio_in_place(&mut fmp4);
        assert_eq!(fmp4, before);
        assert!(unwrap_mpeg_ts_audio(&fmp4).is_none());
    }

    fn bmff_box(typ: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let total = (8 + payload.len()) as u32;
        let mut out = Vec::with_capacity(total as usize);
        out.extend_from_slice(&total.to_be_bytes());
        out.extend_from_slice(typ);
        out.extend_from_slice(payload);
        out
    }

    #[test]
    fn sanitize_fmp4_media_segment_strips_styp_and_sidx_in_place() {
        let styp = bmff_box(b"styp", b"msdh\x00\x00\x00\x00msdhmsix");
        let sidx = bmff_box(b"sidx", &[0u8; 44]);
        let mfhd = bmff_box(b"mfhd", &[0, 0, 0, 0, 0, 0, 0, 1]);
        // tfhd flags = 0x020038 (default-base-is-moof, no explicit base-data-offset)
        let tfhd = bmff_box(
            b"tfhd",
            &[0x00, 0x02, 0x00, 0x38, 0, 0, 0, 1, 0, 0, 4, 0, 0, 0, 1, 0, 0, 0, 0, 0],
        );
        let traf = bmff_box(b"traf", &tfhd);
        let mut moof_body = mfhd.clone();
        moof_body.extend_from_slice(&traf);
        let moof = bmff_box(b"moof", &moof_body);
        let mdat = bmff_box(b"mdat", &[0xA5; 256]);

        let mut seg = Vec::new();
        seg.extend_from_slice(&styp);
        seg.extend_from_slice(&sidx);
        seg.extend_from_slice(&moof);
        seg.extend_from_slice(&mdat);

        let mut expected = moof;
        expected.extend_from_slice(&mdat);

        let orig_ptr = seg.as_ptr();
        sanitize_fmp4_media_segment_in_place(&mut seg);
        assert_eq!(seg.as_ptr(), orig_ptr, "must compact fMP4 segment in place");
        assert_eq!(seg, expected);

        // Init segments (ftyp + moov) must never be modified.
        let mut init = bmff_box(b"ftyp", b"iso5\x00\x00\x00\x00iso5mp41");
        init.extend_from_slice(&bmff_box(b"moov", &[0u8; 24]));
        let init_before = init.clone();
        sanitize_fmp4_media_segment_in_place(&mut init);
        assert_eq!(init, init_before);

        // Segments with explicit base-data-offset (flag 0x000001) must remain untouched.
        let tfhd_abs = bmff_box(
            b"tfhd",
            &[0x00, 0x00, 0x00, 0x01, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 76],
        );
        let traf_abs = bmff_box(b"traf", &tfhd_abs);
        let mut moof_abs_body = mfhd;
        moof_abs_body.extend_from_slice(&traf_abs);
        let mut seg_abs = styp;
        seg_abs.extend_from_slice(&bmff_box(b"moof", &moof_abs_body));
        seg_abs.extend_from_slice(&bmff_box(b"mdat", &[1, 2, 3, 4]));
        let seg_abs_before = seg_abs.clone();
        sanitize_fmp4_media_segment_in_place(&mut seg_abs);
        assert_eq!(seg_abs, seg_abs_before);
    }

    #[test]
    fn patch_fmp4_init_duration_updates_zero_duration_headers() {
        let ftyp = bmff_box(b"ftyp", b"iso5\x00\x00\x00\x00iso5mp41");

        let mut mvhd_body = vec![0u8; 100];
        mvhd_body[12..16].copy_from_slice(&1_000u32.to_be_bytes()); // timescale = 1000
        let mvhd = bmff_box(b"mvhd", &mvhd_body);

        let mut tkhd_body = vec![0u8; 84];
        tkhd_body[0..4].copy_from_slice(&[0, 0, 0, 3]);
        tkhd_body[12..16].copy_from_slice(&1u32.to_be_bytes());
        let tkhd = bmff_box(b"tkhd", &tkhd_body);

        let mut elst_body = vec![0u8; 20];
        elst_body[4..8].copy_from_slice(&1u32.to_be_bytes()); // entry_count = 1
        elst_body[16..20].copy_from_slice(&[0, 1, 0, 0]); // rate = 1.0
        let elst = bmff_box(b"elst", &elst_body);
        let edts = bmff_box(b"edts", &elst);

        let mut mdhd_body = vec![0u8; 24];
        mdhd_body[12..16].copy_from_slice(&44_100u32.to_be_bytes()); // timescale = 44100
        let mdhd = bmff_box(b"mdhd", &mdhd_body);
        let mdia = bmff_box(b"mdia", &mdhd);

        let mut trak_body = Vec::new();
        trak_body.extend_from_slice(&tkhd);
        trak_body.extend_from_slice(&edts);
        trak_body.extend_from_slice(&mdia);
        let trak = bmff_box(b"trak", &trak_body);

        let mehd = bmff_box(b"mehd", &[0u8; 8]);
        let mvex = bmff_box(b"mvex", &mehd);

        let mut moov_body = Vec::new();
        moov_body.extend_from_slice(&mvhd);
        moov_body.extend_from_slice(&trak);
        moov_body.extend_from_slice(&mvex);
        let moov = bmff_box(b"moov", &moov_body);

        let mut init = ftyp;
        init.extend_from_slice(&moov);

        patch_fmp4_init_duration_in_place(&mut init, 298.077);

        let find_tag = |buf: &[u8], tag: &[u8; 4]| -> usize {
            buf.windows(4).position(|w| w == tag).unwrap() - 4
        };
        let mvhd_off = find_tag(&init, b"mvhd");
        let tkhd_off = find_tag(&init, b"tkhd");
        let elst_off = find_tag(&init, b"elst");
        let mdhd_off = find_tag(&init, b"mdhd");
        let mehd_off = find_tag(&init, b"mehd");

        assert_eq!(
            u32::from_be_bytes(init[mvhd_off + 24..mvhd_off + 28].try_into().unwrap()),
            298_077
        );
        assert_eq!(
            u32::from_be_bytes(init[tkhd_off + 28..tkhd_off + 32].try_into().unwrap()),
            298_077
        );
        assert_eq!(
            u32::from_be_bytes(init[elst_off + 16..elst_off + 20].try_into().unwrap()),
            298_077
        );
        assert_eq!(
            u32::from_be_bytes(init[mdhd_off + 24..mdhd_off + 28].try_into().unwrap()),
            13_145_196
        );
        assert_eq!(
            u32::from_be_bytes(init[mehd_off + 12..mehd_off + 16].try_into().unwrap()),
            298_077
        );

        // Existing non-zero durations must not be clobbered on a subsequent call.
        patch_fmp4_init_duration_in_place(&mut init, 42.0);
        assert_eq!(
            u32::from_be_bytes(init[mvhd_off + 24..mvhd_off + 28].try_into().unwrap()),
            298_077
        );
    }

    #[test]
    fn sanitize_hls_mp3_segment_strips_xing_and_trailing_id3() {
        let mut id3 = b"ID3\x04\x00\x00\x00\x00\x00\x0A".to_vec();
        id3.extend_from_slice(&[0u8; 10]); // 20-byte ID3v2 tag

        // MPEG-1 Layer III, 128 kbps, 44.1 kHz, pad=0 => 417 bytes/frame
        let mut xing_frame = vec![0u8; 417];
        xing_frame[..4].copy_from_slice(&[0xFF, 0xFB, 0x90, 0xC0]);
        xing_frame[36..40].copy_from_slice(b"Xing");

        let mut audio_frame = vec![0x55u8; 417];
        audio_frame[..4].copy_from_slice(&[0xFF, 0xFB, 0x90, 0xC0]);

        let mut seg0 = id3.clone();
        seg0.extend_from_slice(&xing_frame);
        seg0.extend_from_slice(&audio_frame);
        sanitize_hls_mp3_segment_in_place(&mut seg0, false, true);
        let mut expected_seg0 = id3.clone();
        expected_seg0.extend_from_slice(&audio_frame);
        assert_eq!(seg0, expected_seg0);

        let mut seg1 = id3;
        seg1.extend_from_slice(&xing_frame);
        seg1.extend_from_slice(&audio_frame);
        sanitize_hls_mp3_segment_in_place(&mut seg1, true, true);
        assert_eq!(seg1, audio_frame);

        // ADTS AAC frame (layer bits == 00) must not be touched.
        let mut adts = vec![0xFF, 0xF1, 0x50, 0x80, 0x02, 0x1F, 0xFC, 0x11, 0x22, 0x33];
        let adts_before = adts.clone();
        sanitize_hls_mp3_segment_in_place(&mut adts, true, true);
        assert_eq!(adts, adts_before);
    }
}
