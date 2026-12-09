use std::collections::VecDeque;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::num::NonZero;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Arc;
use std::time::Duration;

use opus_decoder::OpusDecoder;
use rodio::mixer::Mixer;
use rodio::source::SeekError;
use rodio::{Decoder, Player, Source};

use crate::audio::dsp::OutputStage;
use crate::audio::eq::{EqParams, EqSource};
use crate::audio::smart_crossfade::{BassDuckControl, BassSwapSource};
use crate::audio::timestretch::TimeStretchSource;

const READ_BUF_CAPACITY: usize = 64 * 1024;
const OPUS_SAMPLE_RATE: u32 = 48_000;
const OPUS_MAX_FRAME_SAMPLES: usize = 5760;
const PANIC_SAFE_CHUNK_LEN: usize = 512;

type DspStage<S> = BassSwapSource<OutputStage<EqSource<TimeStretchSource<S>>>>;

/// Full per-track DSP chain: `source → TimeStretch (keep-pitch tempo) → 10-band EQ →
/// OutputStage (loudness leveller + limiter + sleep-timer master fade) →
/// BassSwapSource (per-player outgoing crossfade low-shelf ducking)`.
fn wrap_dsp<S: Source>(
    source: S,
    eq_params: Arc<EqParams>,
    bass_duck: Arc<BassDuckControl>,
) -> DspStage<S> {
    let dsp = eq_params.dsp().clone();
    BassSwapSource::new(
        OutputStage::new(
            EqSource::new(TimeStretchSource::new(source, dsp.clone()), eq_params),
            dsp.clone(),
        ),
        bass_duck,
        dsp,
    )
}

pub type AudioFormat = (u16, u32);
type DspChain<S> = DspStage<PanicSafeSource<S>>;
type OpusFileChain = DspChain<OpusSource<BufReader<std::fs::File>>>;
type StandardFileChain = DspChain<Decoder<BufReader<std::fs::File>>>;

/// Raw decoded cached file source (without EQ/TimeStretch/Normalizer) for fast energy scanning.
pub enum RawCachedSource {
    Opus(Box<PanicSafeSource<OpusSource<BufReader<std::fs::File>>>>),
    Standard(Box<PanicSafeSource<Decoder<BufReader<std::fs::File>>>>),
}

impl Iterator for RawCachedSource {
    type Item = f32;

    #[inline]
    fn next(&mut self) -> Option<f32> {
        match self {
            Self::Opus(s) => s.next(),
            Self::Standard(s) => s.next(),
        }
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        match self {
            Self::Opus(s) => s.size_hint(),
            Self::Standard(s) => s.size_hint(),
        }
    }
}

impl Source for RawCachedSource {
    fn current_span_len(&self) -> Option<usize> {
        match self {
            Self::Opus(s) => s.current_span_len(),
            Self::Standard(s) => s.current_span_len(),
        }
    }

    fn channels(&self) -> NonZero<u16> {
        match self {
            Self::Opus(s) => s.channels(),
            Self::Standard(s) => s.channels(),
        }
    }

    fn sample_rate(&self) -> NonZero<u32> {
        match self {
            Self::Opus(s) => s.sample_rate(),
            Self::Standard(s) => s.sample_rate(),
        }
    }

    fn total_duration(&self) -> Option<Duration> {
        match self {
            Self::Opus(s) => s.total_duration(),
            Self::Standard(s) => s.total_duration(),
        }
    }

    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        match self {
            Self::Opus(s) => s.try_seek(pos),
            Self::Standard(s) => s.try_seek(pos),
        }
    }
}

/// Opens a cached file on disk as a raw panic-safe PCM `Source` (bypassing user DSP stages).
pub fn open_raw_cached_source(path: &std::path::Path) -> Result<RawCachedSource, String> {
    let mut file = std::fs::File::open(path)
        .map_err(|e| format!("Failed to open {}: {e}", path.display()))?;
    let byte_len = file.metadata().map(|m| m.len()).unwrap_or(0);
    let mut head = [0u8; 64];
    let n = file.read(&mut head).unwrap_or(0);
    file.seek(SeekFrom::Start(0))
        .map_err(|e| format!("Failed to rewind {}: {e}", path.display()))?;
    let buffered = BufReader::with_capacity(READ_BUF_CAPACITY, file);

    if is_ogg_opus(&head[..n]) {
        let source = catch_unwind(AssertUnwindSafe(|| OpusSource::from_reader(buffered)))
            .map_err(|_| "Opus decoder init panicked".to_string())??;
        let safe = PanicSafeSource::try_new(source)?;
        Ok(RawCachedSource::Opus(Box::new(safe)))
    } else {
        let mut builder = Decoder::builder()
            .with_data(buffered)
            .with_seekable(byte_len > 0);
        if byte_len > 0 {
            builder = builder.with_byte_len(byte_len);
        }
        let source = catch_unwind(AssertUnwindSafe(|| builder.build()))
            .map_err(|_| "Decoder probe panicked".to_string())?
            .map_err(|e| format!("Failed to decode cached track: {e}"))?;
        let safe = PanicSafeSource::try_new(source)?;
        Ok(RawCachedSource::Standard(Box::new(safe)))
    }
}

/// Concrete DSP-wrapped cached file source (heap-boxed once at track open, zero per-sample vtable).
pub enum CachedSource {
    Opus(Box<OpusFileChain>),
    Standard(Box<StandardFileChain>),
}

pub struct BuiltCachedSource {
    pub source: CachedSource,
    pub duration_secs: Option<f64>,
    pub applied_seek_secs: f64,
    pub format: AudioFormat,
    pub bass_duck: Arc<BassDuckControl>,
}

pub struct BuiltPlayer {
    pub player: Player,
    pub duration_secs: Option<f64>,
    pub applied_seek_secs: f64,
    pub format: AudioFormat,
    pub bass_duck: Arc<BassDuckControl>,
}

impl Iterator for CachedSource {
    type Item = f32;

    #[inline]
    fn next(&mut self) -> Option<f32> {
        match self {
            Self::Opus(s) => s.next(),
            Self::Standard(s) => s.next(),
        }
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        match self {
            Self::Opus(s) => s.size_hint(),
            Self::Standard(s) => s.size_hint(),
        }
    }
}

impl Source for CachedSource {
    fn current_span_len(&self) -> Option<usize> {
        match self {
            Self::Opus(s) => s.current_span_len(),
            Self::Standard(s) => s.current_span_len(),
        }
    }

    fn channels(&self) -> NonZero<u16> {
        match self {
            Self::Opus(s) => s.channels(),
            Self::Standard(s) => s.channels(),
        }
    }

    fn sample_rate(&self) -> NonZero<u32> {
        match self {
            Self::Opus(s) => s.sample_rate(),
            Self::Standard(s) => s.sample_rate(),
        }
    }

    fn total_duration(&self) -> Option<Duration> {
        match self {
            Self::Opus(s) => s.total_duration(),
            Self::Standard(s) => s.total_duration(),
        }
    }

    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        match self {
            Self::Opus(s) => s.try_seek(pos),
            Self::Standard(s) => s.try_seek(pos),
        }
    }
}

/// Builds the DSP-wrapped source for a fully cached track (optionally pre-seeking past
/// leading silence at `initial_seek_secs`) for sample-accurate gapless appends.
pub fn build_cached_source(
    path: &std::path::Path,
    eq_params: Arc<EqParams>,
    initial_seek_secs: f64,
) -> Result<BuiltCachedSource, String> {
    let mut file = std::fs::File::open(path)
        .map_err(|e| format!("Failed to open {}: {e}", path.display()))?;
    let byte_len = file.metadata().map(|m| m.len()).unwrap_or(0);
    let mut head = [0u8; 64];
    let n = file.read(&mut head).unwrap_or(0);
    file.seek(SeekFrom::Start(0))
        .map_err(|e| format!("Failed to rewind {}: {e}", path.display()))?;
    let buffered = BufReader::with_capacity(READ_BUF_CAPACITY, file);
    let mut applied_seek_secs = 0.0f64;
    let bass_duck = BassDuckControl::new();

    if is_ogg_opus(&head[..n]) {
        let mut source = catch_unwind(AssertUnwindSafe(|| OpusSource::from_reader(buffered)))
            .map_err(|_| "Opus decoder init panicked".to_string())??;
        if initial_seek_secs.is_finite() && initial_seek_secs > 0.05 {
            let seek_res = catch_unwind(AssertUnwindSafe(|| {
                source.try_seek(Duration::from_secs_f64(initial_seek_secs))
            }));
            if matches!(seek_res, Ok(Ok(()))) {
                applied_seek_secs = initial_seek_secs;
            }
        }
        let safe = PanicSafeSource::try_new(source)?;
        let format = (safe.channels().get(), safe.sample_rate().get());
        let duration_secs = safe.total_duration().map(|d| d.as_secs_f64());
        Ok(BuiltCachedSource {
            source: CachedSource::Opus(Box::new(wrap_dsp(safe, eq_params, bass_duck.clone()))),
            duration_secs,
            applied_seek_secs,
            format,
            bass_duck,
        })
    } else {
        let enable_seek = byte_len > 0;
        let mut builder = Decoder::builder()
            .with_data(buffered)
            .with_seekable(enable_seek);
        if byte_len > 0 {
            builder = builder.with_byte_len(byte_len);
        }
        let mut source = catch_unwind(AssertUnwindSafe(|| builder.build()))
            .map_err(|_| "Decoder probe panicked".to_string())?
            .map_err(|e| format!("Failed to decode cached track: {e}"))?;
        if enable_seek && initial_seek_secs.is_finite() && initial_seek_secs > 0.05 {
            let seek_res = catch_unwind(AssertUnwindSafe(|| {
                source.try_seek(Duration::from_secs_f64(initial_seek_secs))
            }));
            if matches!(seek_res, Ok(Ok(()))) {
                applied_seek_secs = initial_seek_secs;
            }
        }
        let safe = PanicSafeSource::try_new(source)?;
        let format = (safe.channels().get(), safe.sample_rate().get());
        let duration_secs = safe.total_duration().map(|d| d.as_secs_f64());
        Ok(BuiltCachedSource {
            source: CachedSource::Standard(Box::new(wrap_dsp(safe, eq_params, bass_duck.clone()))),
            duration_secs,
            applied_seek_secs,
            format,
            bass_duck,
        })
    }
}

pub fn is_ogg_opus(bytes: &[u8]) -> bool {
    bytes.len() >= 36
        && &bytes[0..4] == b"OggS"
        && bytes[..bytes.len().min(64)]
            .windows(8)
            .any(|w| w == b"OpusHead")
}

/// Counts samples at 48 kHz in an Opus packet from its RFC 6716 TOC byte.
fn opus_packet_samples_48k(pkt: &[u8]) -> u64 {
    let Some(&toc) = pkt.first() else {
        return 960;
    };
    let config = toc >> 3;
    let frame_samples: u64 = match config {
        0..=11 => match config % 4 {
            0 => 480,
            1 => 960,
            2 => 1920,
            _ => 2880,
        },
        12..=15 => {
            if config % 2 == 0 {
                480
            } else {
                960
            }
        }
        16..=31 => match config % 4 {
            0 => 120,
            1 => 240,
            2 => 480,
            _ => 960,
        },
        _ => 960,
    };
    let frame_count: u64 = match toc & 0x03 {
        0 => 1,
        1 | 2 => 2,
        _ => pkt.get(1).map(|b| (b & 0x3F) as u64).unwrap_or(1).max(1),
    };
    frame_samples * frame_count
}

/// Wraps any `rodio::Source` so panics inside third-party demuxers or codecs
/// (`symphonia-format-isomp4`, `opus-decoder`, etc.) cleanly end the track
/// instead of unwinding into the CPAL WASAPI audio output callback.
///
/// Decodes in 512-sample chunks inside a single `catch_unwind` call, amortizing
/// SEH unwind setup by 512× and keeping `Iterator::next` inlineable on the hot path.
pub struct PanicSafeSource<S: Source> {
    inner: Option<S>,
    channels: NonZero<u16>,
    sample_rate: NonZero<u32>,
    total_duration: Option<Duration>,
    chunk: [f32; PANIC_SAFE_CHUNK_LEN],
    pos: usize,
    len: usize,
    ended: bool,
}

impl<S: Source> PanicSafeSource<S> {
    pub fn try_new(source: S) -> Result<Self, String> {
        let (channels, sample_rate, total_duration) =
            catch_unwind(AssertUnwindSafe(|| {
                (source.channels(), source.sample_rate(), source.total_duration())
            }))
            .map_err(|_| "Audio source metadata probe panicked".to_string())?;

        Ok(Self {
            inner: Some(source),
            channels,
            sample_rate,
            total_duration,
            chunk: [0.0; PANIC_SAFE_CHUNK_LEN],
            pos: 0,
            len: 0,
            ended: false,
        })
    }

    #[cold]
    #[inline(never)]
    fn refill_chunk(&mut self) -> bool {
        if self.ended {
            return false;
        }
        let Some(inner) = self.inner.as_mut() else {
            self.ended = true;
            return false;
        };

        let chunk = &mut self.chunk;
        let mut filled = 0usize;
        let mut hit_eof = false;
        let res = catch_unwind(AssertUnwindSafe(|| {
            for slot in chunk.iter_mut() {
                match inner.next() {
                    Some(sample) => {
                        *slot = sample;
                        filled += 1;
                    }
                    None => {
                        hit_eof = true;
                        break;
                    }
                }
            }
        }));

        self.pos = 0;
        self.len = filled;
        match res {
            Ok(()) => {
                if hit_eof {
                    self.ended = true;
                }
            }
            Err(_) => {
                self.inner = None;
                self.ended = true;
            }
        }
        filled > 0
    }
}

impl<S: Source> Iterator for PanicSafeSource<S> {
    type Item = f32;

    #[inline]
    fn next(&mut self) -> Option<f32> {
        if self.pos >= self.len && !self.refill_chunk() {
            return None;
        }
        let sample = *self.chunk.get(self.pos)?;
        self.pos += 1;
        Some(sample)
    }
}

impl<S: Source> Source for PanicSafeSource<S> {
    fn current_span_len(&self) -> Option<usize> {
        let buffered = self.len.saturating_sub(self.pos);
        if self.ended {
            return (buffered > 0).then_some(buffered);
        }
        let inner = self.inner.as_ref()?;
        catch_unwind(AssertUnwindSafe(|| inner.current_span_len()))
            .ok()
            .flatten()
            .map(|n| n.saturating_add(buffered))
    }

    fn channels(&self) -> NonZero<u16> {
        self.channels
    }

    fn sample_rate(&self) -> NonZero<u32> {
        self.sample_rate
    }

    fn total_duration(&self) -> Option<Duration> {
        self.total_duration
    }

    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        let Some(inner) = self.inner.as_mut() else {
            return Err(SeekError::NotSupported {
                underlying_source: "stream ended",
            });
        };
        match catch_unwind(AssertUnwindSafe(|| inner.try_seek(pos))) {
            Ok(Ok(())) => {
                self.pos = 0;
                self.len = 0;
                self.ended = false;
                Ok(())
            }
            Ok(Err(err)) => Err(err),
            Err(_) => {
                self.inner = None;
                self.pos = 0;
                self.len = 0;
                self.ended = true;
                Err(SeekError::NotSupported {
                    underlying_source: "decoder seek panicked",
                })
            }
        }
    }
}

/// Pure-Rust streaming Ogg Opus source backed by `ogg` + `opus-decoder`.
pub struct OpusSource<R: Read + Seek> {
    reader: ogg::reading::PacketReader<R>,
    decoder: OpusDecoder,
    channels: NonZero<u16>,
    /// Reusable PCM scratch buffer sized once (`5760 * channels`) to avoid per-packet allocations.
    scratch: Vec<f32>,
    buf_len: usize,
    buf_pos: usize,
    serial: u32,
    pre_skip: usize,
    samples_skipped: usize,
    head_pre_skip: usize,
    queued: VecDeque<Vec<u8>>,
}

impl<R: Read + Seek> OpusSource<R> {
    pub fn from_reader(reader: R) -> Result<Self, String> {
        let mut reader = ogg::reading::PacketReader::new(reader);

        let head_pkt = reader
            .read_packet()
            .map_err(|e| format!("OGG read error: {e}"))?
            .ok_or_else(|| "Missing OpusHead packet".to_string())?;

        let head = &head_pkt.data;
        if head.len() < 19 || &head[..8] != b"OpusHead" {
            return Err("Invalid OpusHead header".to_string());
        }

        let serial = head_pkt.stream_serial();
        let ch_count = if head[9] == 1 { 1usize } else { 2usize };
        let pre_skip = u16::from_le_bytes([head[10], head[11]]) as usize;

        // Skip OpusTags packet.
        reader
            .read_packet()
            .map_err(|e| format!("OGG OpusTags read error: {e}"))?;

        let decoder = OpusDecoder::new(OPUS_SAMPLE_RATE, ch_count)
            .map_err(|e| format!("OpusDecoder init error: {e:?}"))?;

        Ok(Self {
            reader,
            decoder,
            channels: NonZero::new(ch_count as u16).unwrap(),
            scratch: vec![0.0f32; OPUS_MAX_FRAME_SAMPLES * ch_count],
            buf_len: 0,
            buf_pos: 0,
            serial,
            pre_skip: pre_skip * ch_count,
            samples_skipped: 0,
            head_pre_skip: pre_skip,
            queued: VecDeque::new(),
        })
    }

    fn decode_next_packet(&mut self) -> bool {
        let channels = self.channels.get() as usize;
        loop {
            let packet = match self.queued.pop_front() {
                Some(pkt) => pkt,
                None => match self.reader.read_packet() {
                    Ok(Some(pkt)) => pkt.data,
                    _ => return false,
                },
            };
            if packet.is_empty() {
                continue;
            }
            let Ok(samples_per_ch) = self.decoder.decode_float(&packet, &mut self.scratch, false)
            else {
                continue;
            };
            let total = (samples_per_ch * channels).min(self.scratch.len());
            if total == 0 {
                continue;
            }
            if self.samples_skipped < self.pre_skip {
                let skip = (self.pre_skip - self.samples_skipped).min(total);
                self.samples_skipped += skip;
                if skip >= total {
                    continue;
                }
                self.buf_pos = skip;
            } else {
                self.buf_pos = 0;
            }
            self.buf_len = total;
            return true;
        }
    }
}

impl<R: Read + Seek> Iterator for OpusSource<R> {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.buf_pos >= self.buf_len && !self.decode_next_packet() {
            return None;
        }
        let sample = self.scratch[self.buf_pos];
        self.buf_pos += 1;
        Some(sample)
    }
}

impl<R: Read + Seek> Source for OpusSource<R> {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> NonZero<u16> {
        self.channels
    }

    fn sample_rate(&self) -> NonZero<u32> {
        NonZero::new(OPUS_SAMPLE_RATE).unwrap()
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }

    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        let target_gp = (pos.as_secs_f64() * OPUS_SAMPLE_RATE as f64) as u64;
        self.reader
            .seek_absgp(Some(self.serial), target_gp)
            .map_err(|_| SeekError::NotSupported {
                underlying_source: "ogg seek failed",
            })?;

        self.queued.clear();
        let mut samples = 0u64;
        let mut end_gp = None;
        while let Ok(Some(pkt)) = self.reader.read_packet() {
            if !pkt.data.is_empty() {
                samples += opus_packet_samples_48k(&pkt.data);
            }
            let last = pkt.last_in_page();
            let gp = pkt.absgp_page();
            self.queued.push_back(pkt.data);
            if last {
                end_gp = Some(gp);
                break;
            }
            if self.queued.len() > 512 {
                break;
            }
        }

        let skip_frames = end_gp
            .map(|end| {
                let page_start = end.saturating_sub(samples);
                (target_gp + self.head_pre_skip as u64).saturating_sub(page_start)
            })
            .unwrap_or(0);

        let channels = self.channels.get() as usize;
        self.decoder = OpusDecoder::new(OPUS_SAMPLE_RATE, channels).map_err(|_| {
            SeekError::NotSupported {
                underlying_source: "opus decoder reinit failed",
            }
        })?;
        self.buf_len = 0;
        self.buf_pos = 0;
        self.pre_skip = skip_frames as usize * channels;
        self.samples_skipped = 0;
        Ok(())
    }
}

/// Builds a streaming `rodio::Player` backed by a 64 KB `BufReader` — never loads the full track into RAM.
///
/// Any requested `initial_seek_secs` is executed synchronously on the `Source` **before**
/// `player.append(...)` (away from the real-time audio callback thread), eliminating the
/// `Player::try_seek()` channel deadlock inside `rodio 0.22`.
///
/// `seekable` MUST be `false` for in-progress live streams (`GrowingReader`, especially HLS fMP4
/// where `byte_len == 0`): Symphonia's `IsoMp4Reader` errors with `SeekError(Unseekable)` when
/// `is_seekable == true` without a known `byte_len`, which makes rodio hit `unreachable!()`.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub fn create_player_from_reader<R>(
    reader: R,
    byte_len: u64,
    seekable: bool,
    opus: bool,
    mixer: &Mixer,
    volume: f32,
    speed: f32,
    initial_seek_secs: f64,
    eq_params: Arc<EqParams>,
    start_paused: bool,
) -> Result<(Player, Option<f64>, f64), String>
where
    R: Read + Seek + Send + Sync + 'static,
{
    create_player_from_reader_with_format(
        reader,
        byte_len,
        seekable,
        opus,
        mixer,
        volume,
        speed,
        initial_seek_secs,
        eq_params,
        start_paused,
    )
    .map(|b| (b.player, b.duration_secs, b.applied_seek_secs))
}

#[allow(clippy::too_many_arguments)]
pub fn create_player_from_reader_with_format<R>(
    reader: R,
    byte_len: u64,
    seekable: bool,
    opus: bool,
    mixer: &Mixer,
    volume: f32,
    speed: f32,
    initial_seek_secs: f64,
    eq_params: Arc<EqParams>,
    start_paused: bool,
) -> Result<BuiltPlayer, String>
where
    R: Read + Seek + Send + Sync + 'static,
{
    let buffered = BufReader::with_capacity(READ_BUF_CAPACITY, reader);
    let mut applied_seek_secs = 0.0f64;
    let bass_duck = BassDuckControl::new();

    if opus {
        let mut source = catch_unwind(AssertUnwindSafe(|| OpusSource::from_reader(buffered)))
            .map_err(|_| "Opus decoder init panicked".to_string())??;
        if initial_seek_secs.is_finite() && initial_seek_secs > 0.05 {
            let seek_res = catch_unwind(AssertUnwindSafe(|| {
                source.try_seek(Duration::from_secs_f64(initial_seek_secs))
            }));
            if matches!(seek_res, Ok(Ok(()))) {
                applied_seek_secs = initial_seek_secs;
            }
        }
        let safe = PanicSafeSource::try_new(source)?;
        let format = (safe.channels().get(), safe.sample_rate().get());
        let duration_secs = safe.total_duration().map(|d| d.as_secs_f64());
        let player = Player::connect_new(mixer);
        player.set_volume(volume.clamp(0.0, 1.0));
        player.set_speed(eq_params.dsp().player_speed(speed));
        if start_paused {
            player.pause();
        }
        player.append(wrap_dsp(safe, eq_params, bass_duck.clone()));
        Ok(BuiltPlayer {
            player,
            duration_secs,
            applied_seek_secs,
            format,
            bass_duck,
        })
    } else {
        let enable_seek = seekable && byte_len > 0;
        let mut builder = Decoder::builder()
            .with_data(buffered)
            .with_seekable(enable_seek);
        if byte_len > 0 {
            builder = builder.with_byte_len(byte_len);
        }
        let mut source = catch_unwind(AssertUnwindSafe(|| builder.build()))
            .map_err(|_| "Decoder probe interrupted by stream boundary".to_string())?
            .map_err(|e| format!("Failed to decode stream: {e}"))?;
        if enable_seek && initial_seek_secs.is_finite() && initial_seek_secs > 0.05 {
            let seek_res = catch_unwind(AssertUnwindSafe(|| {
                source.try_seek(Duration::from_secs_f64(initial_seek_secs))
            }));
            if matches!(seek_res, Ok(Ok(()))) {
                applied_seek_secs = initial_seek_secs;
            }
        }
        let safe = PanicSafeSource::try_new(source)?;
        let format = (safe.channels().get(), safe.sample_rate().get());
        let duration_secs = safe.total_duration().map(|d| d.as_secs_f64());
        let player = Player::connect_new(mixer);
        player.set_volume(volume.clamp(0.0, 1.0));
        player.set_speed(eq_params.dsp().player_speed(speed));
        if start_paused {
            player.pause();
        }
        player.append(wrap_dsp(safe, eq_params, bass_duck.clone()));
        Ok(BuiltPlayer {
            player,
            duration_secs,
            applied_seek_secs,
            format,
            bass_duck,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::num::{NonZeroU16, NonZeroU32};

    fn test_mixer() -> Mixer {
        let (mixer, _out) = rodio::mixer::mixer(
            NonZeroU16::new(2).unwrap(),
            NonZeroU32::new(48_000).unwrap(),
        );
        mixer
    }

    #[test]
    fn isomp4_unseekable_zero_len_does_not_panic() {
        // Minimal synthetic ftyp box mimicking the start of a SoundCloud HLS fMP4 stream
        // with unknown length (`byte_len = 0`, `seekable = false`). Must return a clean `Err`
        // (not panic inside rodio/symphonia).
        let mut ftyp = Vec::new();
        ftyp.extend_from_slice(&24u32.to_be_bytes());
        ftyp.extend_from_slice(b"ftyp");
        ftyp.extend_from_slice(b"iso5");
        ftyp.extend_from_slice(&0u32.to_be_bytes());
        ftyp.extend_from_slice(b"iso5mp41");

        let mixer = test_mixer();
        let eq = Arc::new(EqParams::default());
        let res = create_player_from_reader(
            Cursor::new(ftyp),
            0,
            false,
            false,
            &mixer,
            0.5,
            1.0,
            0.0,
            eq,
            true,
        );
        assert!(res.is_err(), "partial header without audio must return Err cleanly");
    }

    #[test]
    fn corrupt_stream_returns_err_without_panic() {
        let mixer = test_mixer();
        let eq = Arc::new(EqParams::default());
        let junk = vec![0xDE, 0xAD, 0xBE, 0xEF, 0x00, 0x01, 0x02, 0x03];
        let res = create_player_from_reader(
            Cursor::new(junk),
            8,
            true,
            false,
            &mixer,
            0.5,
            1.0,
            0.0,
            eq,
            true,
        );
        assert!(res.is_err());
    }

    #[test]
    fn pre_append_seek_on_valid_mp3_succeeds_without_player_try_seek() {
        // Build 50 valid silent MPEG-1 Layer 3 frames (44.1 kHz, 128 kbps, Mono => 417 bytes/frame, ~1.306s).
        let mut mp3 = Vec::with_capacity(50 * 417);
        for _ in 0..50 {
            mp3.extend_from_slice(&[0xFF, 0xFB, 0x90, 0xC0]);
            mp3.resize(mp3.len() + 413, 0);
        }

        let mixer = test_mixer();
        let eq = Arc::new(EqParams::default());
        let len = mp3.len() as u64;
        let (player, dur, applied_seek) = create_player_from_reader(
            Cursor::new(mp3),
            len,
            true,
            false,
            &mixer,
            0.5,
            1.25,
            0.4,
            eq,
            true,
        )
        .expect("pre-append seek on MP3 must succeed");
        assert!(dur.unwrap_or(0.0) > 1.0);
        assert!((applied_seek - 0.4).abs() < 1e-6);
        player.stop();
    }

    struct PanickingSource {
        emitted: usize,
    }

    impl Iterator for PanickingSource {
        type Item = f32;

        fn next(&mut self) -> Option<f32> {
            if self.emitted == 0 {
                self.emitted += 1;
                Some(0.25)
            } else {
                panic!("simulated codec panic mid-track");
            }
        }
    }

    impl Source for PanickingSource {
        fn current_span_len(&self) -> Option<usize> {
            None
        }

        fn channels(&self) -> NonZero<u16> {
            NonZero::new(2).unwrap()
        }

        fn sample_rate(&self) -> NonZero<u32> {
            NonZero::new(48_000).unwrap()
        }

        fn total_duration(&self) -> Option<Duration> {
            None
        }
    }

    #[test]
    fn panic_safe_source_swallows_next_panic_cleanly() {
        let mut safe = PanicSafeSource::try_new(PanickingSource { emitted: 0 }).unwrap();
        assert_eq!(safe.next(), Some(0.25));
        assert_eq!(safe.next(), None);
        assert_eq!(safe.next(), None);
    }

    struct ConfigurableSource {
        samples: Vec<f32>,
        pos: usize,
        panic_at: Option<usize>,
        sample_rate: u32,
        channels: u16,
    }

    impl Iterator for ConfigurableSource {
        type Item = f32;

        fn next(&mut self) -> Option<f32> {
            if self.panic_at == Some(self.pos) {
                panic!("simulated mid-chunk codec panic at {}", self.pos);
            }
            let val = *self.samples.get(self.pos)?;
            self.pos += 1;
            Some(val)
        }
    }

    impl Source for ConfigurableSource {
        fn current_span_len(&self) -> Option<usize> {
            None
        }

        fn channels(&self) -> NonZero<u16> {
            NonZero::new(self.channels).unwrap()
        }

        fn sample_rate(&self) -> NonZero<u32> {
            NonZero::new(self.sample_rate).unwrap()
        }

        fn total_duration(&self) -> Option<Duration> {
            let frames = self.samples.len() / self.channels as usize;
            Some(Duration::from_secs_f64(
                frames as f64 / self.sample_rate as f64,
            ))
        }

        fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
            let target = (pos.as_secs_f64()
                * (self.sample_rate as usize * self.channels as usize) as f64)
                .round() as usize;
            self.pos = target.min(self.samples.len());
            Ok(())
        }
    }

    #[test]
    fn panic_safe_source_chunked_output_exactness() {
        for count in [0usize, 1, 511, 512, 513, 1300] {
            let expected: Vec<f32> = (0..count).map(|i| (i as f32) * 0.0025 - 1.0).collect();
            let src = ConfigurableSource {
                samples: expected.clone(),
                pos: 0,
                panic_at: None,
                sample_rate: 48_000,
                channels: 2,
            };
            let mut safe = PanicSafeSource::try_new(src).unwrap();
            let actual: Vec<f32> = (&mut safe).collect();
            assert_eq!(actual, expected, "exact chunked output mismatch for len={count}");
            assert_eq!(safe.next(), None);
            assert_eq!(safe.next(), None);
        }
    }

    #[test]
    fn panic_safe_source_recovers_mid_chunk_after_full_chunk() {
        // 700 valid samples = 1 full 512-sample chunk + 188 samples in chunk #2 before panic.
        let all_samples: Vec<f32> = (0..1024).map(|i| i as f32).collect();
        let src = ConfigurableSource {
            samples: all_samples,
            pos: 0,
            panic_at: Some(700),
            sample_rate: 48_000,
            channels: 2,
        };
        let mut safe = PanicSafeSource::try_new(src).unwrap();
        let actual: Vec<f32> = (&mut safe).collect();
        let expected: Vec<f32> = (0..700).map(|i| i as f32).collect();
        assert_eq!(actual, expected);
        assert_eq!(safe.next(), None);
        assert!(safe.try_seek(Duration::ZERO).is_err());
    }

    #[test]
    fn panic_safe_source_try_seek_flushes_buffered_samples() {
        let samples: Vec<f32> = (0..2048).map(|i| i as f32).collect();
        let src = ConfigurableSource {
            samples,
            pos: 0,
            panic_at: None,
            sample_rate: 1000,
            channels: 1,
        };
        let mut safe = PanicSafeSource::try_new(src).unwrap();

        // Pull 10 samples so 502 buffered samples remain in `chunk`.
        let head: Vec<f32> = (&mut safe).take(10).collect();
        let expected_head: Vec<f32> = (0..10).map(|i| i as f32).collect();
        assert_eq!(head, expected_head);

        // Seek forward to 1.0 s (sample 1000): must discard stale buffered samples 10..512.
        safe.try_seek(Duration::from_secs(1)).unwrap();
        assert_eq!(safe.next(), Some(1000.0));
        let rest: Vec<f32> = (&mut safe).collect();
        let expected_rest: Vec<f32> = (1001..2048).map(|i| i as f32).collect();
        assert_eq!(rest, expected_rest);
        assert_eq!(safe.next(), None);

        // Seek backward to 0.25 s (sample 250) after hitting EOF (`ended == true`).
        safe.try_seek(Duration::from_millis(250)).unwrap();
        assert_eq!(safe.next(), Some(250.0));
        assert_eq!(safe.next(), Some(251.0));
    }

    #[test]
    fn opus_source_decodes_valid_toc_packet_and_honors_preskip() {
        use ogg::writing::{PacketWriteEndInfo, PacketWriter};
        use std::io::Cursor;

        let mut ogg_bytes = Vec::new();
        {
            let mut pw = PacketWriter::new(&mut ogg_bytes);
            // 19-byte RFC 7845 OpusHead: 2 channels, pre_skip = 312 frames (624 stereo samples), 48 kHz
            let mut head = Vec::with_capacity(19);
            head.extend_from_slice(b"OpusHead");
            head.push(1); // version
            head.push(2); // channels = 2
            head.extend_from_slice(&312u16.to_le_bytes()); // pre_skip = 312 frames
            head.extend_from_slice(&48_000u32.to_le_bytes());
            head.extend_from_slice(&0i16.to_le_bytes());
            head.push(0); // mapping family 0
            pw.write_packet(head, 42, PacketWriteEndInfo::EndPage, 0)
                .unwrap();

            let mut tags = Vec::new();
            tags.extend_from_slice(b"OpusTags");
            tags.extend_from_slice(&5u32.to_le_bytes());
            tags.extend_from_slice(b"motly");
            tags.extend_from_slice(&0u32.to_le_bytes());
            pw.write_packet(tags, 42, PacketWriteEndInfo::EndPage, 0)
                .unwrap();

            // Two 20 ms CELT FB stereo TOC packets (`0xFC` = config 31, stereo=1, code 0 -> 960 frames each = 1920 frames total).
            pw.write_packet(vec![0xFC, 0x00, 0x00], 42, PacketWriteEndInfo::NormalPacket, 960)
                .unwrap();
            pw.write_packet(vec![0xFC, 0x00, 0x00], 42, PacketWriteEndInfo::EndStream, 1920)
                .unwrap();
        }

        assert!(is_ogg_opus(&ogg_bytes));
        let mut src = OpusSource::from_reader(Cursor::new(ogg_bytes)).expect("valid Ogg Opus");
        assert_eq!(src.channels().get(), 2);
        assert_eq!(src.sample_rate().get(), 48_000);
        let pcm: Vec<f32> = (&mut src).collect();
        // 1920 decoded stereo frames minus 312 pre-skip frames = 1608 stereo frames = 3216 f32 samples.
        assert_eq!(pcm.len(), (1920 - 312) * 2);
        assert!(pcm.iter().all(|s| s.is_finite()));
    }
}
