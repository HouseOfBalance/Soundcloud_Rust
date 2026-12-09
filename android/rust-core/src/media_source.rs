//! JNI adapter for MediaDataSource. The registry lock never spans disk I/O.
use crate::audio::cache::{get_live, GrowingReader, LiveDownload};
use jni::objects::{JByteArray, JObject};
use jni::sys::{jint, jlong};
use jni::JNIEnv;
use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{atomic::{AtomicI64, Ordering}, Arc, Mutex, OnceLock};
use std::time::Duration;

struct Reader {
    reader: Mutex<GrowingReader>,
    live: Arc<LiveDownload>,
}
type Session = Arc<Reader>;
fn sessions() -> &'static Mutex<HashMap<i64, Session>> {
    static SESSIONS: OnceLock<Mutex<HashMap<i64, Session>>> = OnceLock::new();
    SESSIONS.get_or_init(Default::default)
}

fn session(id: i64) -> Option<Session> {
    sessions().lock().ok()?.get(&id).cloned()
}

#[no_mangle]
pub extern "system" fn Java_org_motlysuana_scl_core_LiveMediaSource_nativeOpenStream(
    _: JNIEnv, _: JObject, track: jlong,
) -> jlong {
    static ID: AtomicI64 = AtomicI64::new(1);
    catch_unwind(|| {
        let live = get_live(track.try_into().ok()?)?;
        let reader = GrowingReader::open_playable_prefix(live.clone())?;
        live.set_read_timeout(Duration::from_secs(2));
        let id = ID.fetch_add(1, Ordering::Relaxed);
        sessions().lock().ok()?.insert(id, Arc::new(Reader {reader: Mutex::new(reader), live}));
        Some(id)
    }).ok().flatten().unwrap_or(0)
}

#[no_mangle]
pub extern "system" fn Java_org_motlysuana_scl_core_LiveMediaSource_nativeReadStreamAt(
    env: JNIEnv, _: JObject, id: jlong, pos: jlong, array: JByteArray, offset: jint, count: jint,
) -> jint {
    catch_unwind(AssertUnwindSafe(|| {
        let end = offset.checked_add(count)?;
        if pos < 0 || offset < 0 || count < 0 || end > env.get_array_length(&array).ok()? { return None; }
        if count == 0 { return Some(0); }
        let mut buf = [0u8; 16 * 1024];
        let len = (count as usize).min(buf.len());
        let n = session(id)?.reader.lock().ok()?.read_at(pos as u64, &mut buf[..len]).ok()?;
        if n == 0 { return Some(-1); }
        // jbyte and u8 have identical size/alignment and all bit patterns are valid.
        let bytes = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<i8>(), n) };
        env.set_byte_array_region(&array, offset, bytes).ok()?;
        Some(n as jint)
    })).ok().flatten().unwrap_or(-2)
}

#[no_mangle]
pub extern "system" fn Java_org_motlysuana_scl_core_LiveMediaSource_nativeGetStreamSize(
    _: JNIEnv, _: JObject, id: jlong,
) -> jlong {
    catch_unwind(|| session(id)?.reader.lock().ok()?.stream_size()?.try_into().ok())
        .ok().flatten().unwrap_or(-1)
}

#[no_mangle]
pub extern "system" fn Java_org_motlysuana_scl_core_LiveMediaSource_nativeBufferedPermille(
    _: JNIEnv, _: JObject, id: jlong,
) -> jint {
    let Some(session) = session(id) else { return -1 };
    let live = &session.live;
    live.written().saturating_mul(1000).checked_div(live.total())
        .map_or(-1, |p| p.min(1000) as jint)
}

#[no_mangle]
pub extern "system" fn Java_org_motlysuana_scl_core_LiveMediaSource_nativeCloseStream(
    _: JNIEnv, _: JObject, id: jlong,
) {
    if let Ok(mut entries) = sessions().lock() { entries.remove(&id); }
}
