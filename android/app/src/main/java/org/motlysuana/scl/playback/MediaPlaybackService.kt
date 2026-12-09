package org.motlysuana.scl.playback

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.ServiceInfo
import android.graphics.Bitmap
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.media.MediaPlayer
import android.media.PlaybackParams
import android.media.audiofx.Equalizer
import android.os.Binder
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import android.os.SystemClock
import android.support.v4.media.MediaMetadataCompat
import android.support.v4.media.session.MediaSessionCompat
import android.support.v4.media.session.PlaybackStateCompat
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import androidx.media.app.NotificationCompat.MediaStyle
import androidx.media.session.MediaButtonReceiver
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.async
import kotlinx.coroutines.selects.select
import kotlinx.coroutines.selects.onTimeout
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.motlysuana.scl.R
import org.motlysuana.scl.core.ConfigModel
import org.motlysuana.scl.core.ImageLoader
import org.motlysuana.scl.core.MotlyCore
import org.motlysuana.scl.core.LiveMediaSource
import org.motlysuana.scl.core.bufferedForForwardSeek
import org.motlysuana.scl.core.PreparedTrack
import org.motlysuana.scl.core.TrackModel
import org.motlysuana.scl.ui.MainActivity
import java.io.File
import java.io.FileInputStream
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.ln
import kotlin.math.sin

data class PlaybackSnapshot(
    val queue: List<TrackModel> = emptyList(),
    val queueIndex: Int = -1,
    val currentTrack: TrackModel? = null,
    val isPlaying: Boolean = false,
    val isBuffering: Boolean = false,
    val positionMs: Long = 0L,
    val durationMs: Long = 0L,
    val qualityBadge: String = "",
    val isPreview: Boolean = false,
    val shuffle: Boolean = false,
    val repeatMode: Int = REPEAT_OFF,
    val sleepRemainingSecs: Long? = null,
    val sleepEndOfTrack: Boolean = false,
    val lastError: String? = null
) {
    companion object {
        const val REPEAT_OFF = 0
        const val REPEAT_ALL = 1
        const val REPEAT_ONE = 2
    }
}

object BuiltInEqPresets {
    val PRESETS: List<Pair<String, FloatArray>> = listOf(
        "Flat" to floatArrayOf(0f, 0f, 0f, 0f, 0f, 0f, 0f, 0f, 0f, 0f),
        "Bass Boost" to floatArrayOf(6.5f, 5.5f, 4.0f, 1.5f, 0f, 0f, 0.5f, 1.0f, 1.5f, 1.5f),
        "Treble Boost" to floatArrayOf(0f, 0f, 0f, 0f, 0.5f, 1.5f, 3.0f, 4.5f, 5.5f, 6.0f),
        "Vocal" to floatArrayOf(-2.0f, -1.5f, -0.5f, 1.5f, 3.5f, 4.5f, 3.5f, 1.5f, 0f, -1.0f),
        "Electronic" to floatArrayOf(5.0f, 4.0f, 1.5f, 0f, -1.5f, 1.0f, 2.5f, 4.0f, 4.5f, 5.0f),
        "Pop" to floatArrayOf(-1.0f, 1.5f, 3.5f, 4.0f, 2.5f, 0f, -1.0f, 1.0f, 2.5f, 3.0f),
        "Rock" to floatArrayOf(4.5f, 3.5f, 2.0f, -1.0f, -1.5f, 0.5f, 2.5f, 4.0f, 4.5f, 4.5f),
        "Lo-Fi Warm" to floatArrayOf(4.0f, 4.5f, 3.0f, 1.5f, 0.5f, -1.0f, -2.5f, -4.0f, -5.0f, -6.0f)
    )

    val BAND_FREQS_HZ = floatArrayOf(31f, 62f, 125f, 250f, 500f, 1000f, 2000f, 4000f, 8000f, 16000f)

    fun interpolateGainDb(gains10: FloatArray, freqHz: Float): Float {
        if (gains10.size < 10) return 0f
        if (freqHz <= BAND_FREQS_HZ.first()) return gains10.first()
        if (freqHz >= BAND_FREQS_HZ.last()) return gains10.last()
        val logF = ln(freqHz)
        for (i in 0 until BAND_FREQS_HZ.lastIndex) {
            val f0 = BAND_FREQS_HZ[i]
            val f1 = BAND_FREQS_HZ[i + 1]
            if (freqHz in f0..f1) {
                val t = ((logF - ln(f0)) / (ln(f1) - ln(f0))).coerceIn(0f, 1f)
                return gains10[i] + (gains10[i + 1] - gains10[i]) * t
            }
        }
        return 0f
    }
}

class MediaPlaybackService : Service() {

    inner class LocalBinder : Binder() {
        val service: MediaPlaybackService get() = this@MediaPlaybackService
    }

    private data class PreparedSlot(
        val track: TrackModel,
        val queueIdx: Int,
        val localPath: String,
        val quality: String,
        val isPreview: Boolean,
        val durationMs: Long,
        val player: MediaPlayer,
        val equalizer: Equalizer?
    )

    private val binder = LocalBinder()
    private val serviceScope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private data class LivePlayer(val source: LiveMediaSource, val download: Deferred<PreparedTrack>)
    private val livePlayers = java.util.concurrent.ConcurrentHashMap<MediaPlayer, LivePlayer>()
    private var pendingSeek: Job? = null

    private val _state = MutableStateFlow(PlaybackSnapshot())
    val state: StateFlow<PlaybackSnapshot> = _state.asStateFlow()

    var onHistoryUpdated: ((TrackModel) -> Unit)? = null

    private lateinit var audioManager: AudioManager
    private lateinit var notificationManager: NotificationManager
    private lateinit var mediaSession: MediaSessionCompat
    private var wakeLock: PowerManager.WakeLock? = null

    private var audioFocusRequest: AudioFocusRequest? = null
    private var hasAudioFocus = false
    private var resumeOnFocusGain = false
    private var isDucked = false

    private var primaryGain: Float? = null
    private var primaryPlayer: MediaPlayer? = null
        set(value) {
            field = value
            primaryGain = null
        }
    private var primaryEqualizer: Equalizer? = null
    private var nextSlot: PreparedSlot? = null
    private var unshuffledQueueBackup: List<TrackModel>? = null

    private var loadJob: Job? = null
    private var prebufferJob: Job? = null
    private var radioRefillJob: Job? = null
    private var loadGeneration: Long = 0L

    private var crossfading = false
    private var crossfadeWindowMs = 1L
    private var prepareEstimateMs = 8_000L
    private var lastRadioAttemptMs: Long? = null
    private var prebufferRetryAfterMs = 0L
    private var currentArtBitmap: Bitmap? = null
    private var currentArtTrackId: Long = 0L
    private var trackStartedElapsedMs: Long = 0L

    private var config: ConfigModel = ConfigModel()

    // Sleep timer state
    private var sleepDeadlineElapsedMs: Long? = null
    private var sleepEndOfTrack: Boolean = false
    private var lastSessionSaveElapsedMs: Long = 0L
    private var foregroundStarted = false
    private var noisyReceiverRegistered = false

    private val audioAttributes: AudioAttributes by lazy {
        AudioAttributes.Builder()
            .setUsage(AudioAttributes.USAGE_MEDIA)
            .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
            .build()
    }

    private val focusChangeListener = AudioManager.OnAudioFocusChangeListener { change ->
        when (change) {
            AudioManager.AUDIOFOCUS_LOSS -> {
                resumeOnFocusGain = false
                isDucked = false
                pauseInternal(abandonFocus = true)
            }
            AudioManager.AUDIOFOCUS_LOSS_TRANSIENT -> {
                if (_state.value.isPlaying) {
                    resumeOnFocusGain = true
                    pauseInternal(abandonFocus = false)
                }
            }
            AudioManager.AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK -> {
                isDucked = true
                applyVolumes()
            }
            AudioManager.AUDIOFOCUS_GAIN -> {
                isDucked = false
                applyVolumes()
                if (resumeOnFocusGain) {
                    resumeOnFocusGain = false
                    resumePlayback()
                }
            }
        }
    }

    private val noisyReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context?, intent: Intent?) {
            if (intent?.action == AudioManager.ACTION_AUDIO_BECOMING_NOISY) {
                pausePlayback()
            }
        }
    }

    override fun onCreate() {
        super.onCreate()
        MotlyCore.attach(applicationContext)
        audioManager = getSystemService(Context.AUDIO_SERVICE) as AudioManager
        notificationManager = getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        val pm = getSystemService(Context.POWER_SERVICE) as PowerManager
        wakeLock = pm.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "MotlySCL::PlaybackWakeLock").apply {
            setReferenceCounted(false)
        }
        ensureNotificationChannel()
        setupMediaSession()
        registerNoisyReceiver()
        startTicker()
    }

    override fun onBind(intent: Intent?): IBinder = binder

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        MediaButtonReceiver.handleIntent(mediaSession, intent)
        when (intent?.action) {
            ACTION_TOGGLE -> togglePlayPause()
            ACTION_PLAY -> resumePlayback()
            ACTION_PAUSE -> pausePlayback()
            ACTION_NEXT -> skipToNext(userInitiated = true)
            ACTION_PREV -> skipToPrevious()
            ACTION_STOP -> {
                if (!foregroundStarted) {
                    promoteToForeground(buildNotification(_state.value.currentTrack, false))
                }
                stopServiceCleanly()
                return START_NOT_STICKY
            }
        }
        // Guarantee Android 8-14 startForeground() contract within 5s even on denied focus or idle media keys
        if (!foregroundStarted) {
            val snap = _state.value
            promoteToForeground(buildNotification(snap.currentTrack, snap.isPlaying))
            if (snap.currentTrack == null && loadJob?.isActive != true) {
                stopServiceCleanly()
                return START_NOT_STICKY
            }
        }
        return START_STICKY
    }

    override fun onDestroy() {
        unregisterNoisyReceiver()
        abandonAudioFocus()
        releasePrimary()
        releaseNextSlot()
        updateWakeLock(false)
        mediaSession.isActive = false
        mediaSession.release()
        serviceScope.cancel()
        super.onDestroy()
    }

    fun applyConfig(newConfig: ConfigModel) {
        val previous = config
        config = newConfig
        primaryPlayer?.let { mp ->
            if (previous.eqEnabled != config.eqEnabled || !previous.eqGains.contentEquals(config.eqGains)) {
                bindOrUpdateEqualizer(mp, reuseExisting = true)
            }
            if (_state.value.isPlaying &&
                (previous.playbackSpeed != config.playbackSpeed || previous.keepPitch != config.keepPitch)
            ) {
                applyPlaybackParamsSafe(mp)
            }
        }
        applyVolumes()
    }

    fun restoreSessionQuietly(
        queue: List<TrackModel>,
        index: Int,
        positionSecs: Double,
        shuffle: Boolean,
        repeat: Int
    ) {
        if (_state.value.currentTrack != null || queue.isEmpty()) return
        val safeIdx = index.coerceIn(0, queue.lastIndex)
        val cur = queue[safeIdx]
        unshuffledQueueBackup = null
        _state.value = _state.value.copy(
            queue = queue,
            queueIndex = safeIdx,
            currentTrack = cur,
            positionMs = (positionSecs * 1000.0).toLong().coerceAtLeast(0L),
            durationMs = cur.durationMs,
            shuffle = shuffle,
            repeatMode = repeat.coerceIn(0, 2)
        )
    }

    fun playQueue(
        tracks: List<TrackModel>,
        startIndex: Int = 0,
        prefillSmartRadioForSingle: Boolean = false
    ) {
        if (tracks.isEmpty()) return
        ensureServiceStarted()
        val idx = startIndex.coerceIn(0, tracks.lastIndex)
        recordCurrentListenOutcome(completed = false)
        releaseNextSlot()
        val prevSnap = _state.value
        val activeQueue: List<TrackModel>
        val activeIdx: Int
        if (prevSnap.shuffle && tracks.size > 1) {
            if (tracks !== prevSnap.queue || unshuffledQueueBackup == null) {
                unshuffledQueueBackup = tracks.toList()
            }
            val chosen = tracks[idx]
            val remainder = tracks.filterIndexed { i, _ -> i != idx }.shuffled()
            activeQueue = listOf(chosen) + remainder
            activeIdx = 0
        } else {
            unshuffledQueueBackup = null
            activeQueue = tracks.toList()
            activeIdx = idx
        }
        val activeTrack = activeQueue[activeIdx]
        _state.value = prevSnap.copy(
            queue = activeQueue,
            queueIndex = activeIdx,
            currentTrack = activeTrack,
            positionMs = 0L,
            durationMs = activeTrack.durationMs,
            lastError = null
        )
        loadAndPlayIndex(activeIdx, startPositionMs = 0L)

        if (prefillSmartRadioForSingle && tracks.size == 1) {
            val seed = tracks[0]
            radioRefillJob?.cancel()
            radioRefillJob = serviceScope.launch {
                try {
                    val radio = MotlyCore.fetchSmartRadio(listOf(seed), 0, seed)
                    if (radio.isNotEmpty() && _state.value.currentTrack?.id == seed.id) {
                        val existingIds = _state.value.queue.map { it.id }.toHashSet()
                        val fresh = radio.filter { existingIds.add(it.id) }
                        if (fresh.isNotEmpty()) {
                            appendUniqueToBackup(fresh)
                            _state.value = _state.value.copy(queue = _state.value.queue + fresh)
                            persistSessionSnapshot()
                        }
                    }
                } catch (_: Throwable) {
                }
            }
        }
    }

    fun playNext(track: TrackModel) {
        val snap = _state.value
        if (snap.queue.isEmpty() || snap.queueIndex < 0) {
            playQueue(listOf(track), 0, prefillSmartRadioForSingle = true)
            return
        }
        releaseNextSlot()
        val mutable = snap.queue.toMutableList()
        val insertAt = (snap.queueIndex + 1).coerceAtMost(mutable.size)
        mutable.add(insertAt, track)
        unshuffledQueueBackup = unshuffledQueueBackup?.let { backup ->
            val m = backup.toMutableList()
            val curId = snap.currentTrack?.id
            val curIdx = if (curId != null) m.indexOfFirst { it.id == curId } else -1
            val backupInsertAt = if (curIdx >= 0) (curIdx + 1).coerceAtMost(m.size) else m.size
            m.add(backupInsertAt, track)
            m
        }
        _state.value = snap.copy(queue = mutable)
        persistSessionSnapshot()
    }

    fun addToQueue(track: TrackModel) {
        val snap = _state.value
        if (snap.queue.isEmpty() || snap.queueIndex < 0) {
            playQueue(listOf(track), 0, prefillSmartRadioForSingle = false)
            return
        }
        if (snap.queueIndex >= snap.queue.lastIndex) {
            releaseNextSlot()
        }
        unshuffledQueueBackup = unshuffledQueueBackup?.plus(track)
        _state.value = snap.copy(queue = snap.queue + track)
        persistSessionSnapshot()
    }

    fun removeQueueIndex(index: Int) {
        val snap = _state.value
        if (index !in snap.queue.indices || index == snap.queueIndex) return
        releaseNextSlot()
        val mutable = snap.queue.toMutableList()
        val removed = mutable.removeAt(index)
        unshuffledQueueBackup = unshuffledQueueBackup?.let { backup ->
            val m = backup.toMutableList()
            val bIdx = m.indexOfFirst { it.id == removed.id }
            if (bIdx >= 0) m.removeAt(bIdx)
            m
        }
        val newCurIdx = if (index < snap.queueIndex) snap.queueIndex - 1 else snap.queueIndex
        _state.value = snap.copy(queue = mutable, queueIndex = newCurIdx)
        persistSessionSnapshot()
    }

    fun clearUpcomingQueue() {
        val snap = _state.value
        val cur = snap.currentTrack ?: return
        releaseNextSlot()
        unshuffledQueueBackup = null
        _state.value = snap.copy(queue = listOf(cur), queueIndex = 0)
        persistSessionSnapshot()
    }

    fun shuffleUpcomingQueue() {
        val snap = _state.value
        if (snap.queueIndex < 0 || snap.queue.size <= snap.queueIndex + 2) return
        releaseNextSlot()
        if (!snap.shuffle && unshuffledQueueBackup == null) {
            unshuffledQueueBackup = snap.queue.toList()
        }
        val head = snap.queue.subList(0, snap.queueIndex + 1)
        val tail = snap.queue.subList(snap.queueIndex + 1, snap.queue.size).shuffled()
        _state.value = snap.copy(queue = head + tail, shuffle = true)
        persistSessionSnapshot()
    }

    fun updateTrackLikedInQueue(trackId: Long, liked: Boolean) {
        val snap = _state.value
        unshuffledQueueBackup = unshuffledQueueBackup?.map { if (it.id == trackId) it.copy(liked = liked) else it }
        val updatedQueue = snap.queue.map { if (it.id == trackId) it.copy(liked = liked) else it }
        val updatedCur = snap.currentTrack?.let { if (it.id == trackId) it.copy(liked = liked) else it }
        _state.value = snap.copy(queue = updatedQueue, currentTrack = updatedCur)
    }

    fun toggleShuffle() {
        val snap = _state.value
        val nextShuffle = !snap.shuffle
        releaseNextSlot()
        if (nextShuffle) {
            if (snap.queue.isNotEmpty()) {
                unshuffledQueueBackup = snap.queue.toList()
                val safeIdx = if (snap.queueIndex in snap.queue.indices) {
                    snap.queueIndex
                } else {
                    val curId = snap.currentTrack?.id
                    snap.queue.indexOfFirst { it.id == curId }.takeIf { it >= 0 } ?: 0
                }
                val cur = snap.currentTrack?.takeIf { it.id == snap.queue[safeIdx].id } ?: snap.queue[safeIdx]
                val remainder = snap.queue.filterIndexed { i, _ -> i != safeIdx }.shuffled()
                val shuffledQueue = listOf(cur) + remainder
                _state.value = snap.copy(
                    queue = shuffledQueue,
                    queueIndex = 0,
                    currentTrack = cur,
                    shuffle = true
                )
            } else {
                unshuffledQueueBackup = null
                _state.value = snap.copy(shuffle = true)
            }
        } else {
            val backup = unshuffledQueueBackup
            unshuffledQueueBackup = null
            if (backup != null && backup.isNotEmpty()) {
                val likedById = HashMap<Long, Boolean>(snap.queue.size + 1)
                for (t in snap.queue) likedById[t.id] = t.liked
                snap.currentTrack?.let { likedById[it.id] = it.liked }
                val restored = backup.map { tr ->
                    val latestLiked = likedById[tr.id]
                    if (latestLiked != null && latestLiked != tr.liked) tr.copy(liked = latestLiked) else tr
                }
                val cur = snap.currentTrack
                val foundIdx = if (cur != null) restored.indexOfFirst { it.id == cur.id } else -1
                val finalQueue: List<TrackModel>
                val finalIdx: Int
                if (foundIdx >= 0) {
                    finalQueue = restored
                    finalIdx = foundIdx
                } else if (cur != null) {
                    finalQueue = listOf(cur) + restored
                    finalIdx = 0
                } else {
                    finalQueue = restored
                    finalIdx = 0
                }
                _state.value = snap.copy(
                    queue = finalQueue,
                    queueIndex = finalIdx,
                    currentTrack = finalQueue[finalIdx],
                    shuffle = false
                )
            } else {
                _state.value = snap.copy(shuffle = false)
            }
        }
        persistSessionSnapshot()
    }

    private fun appendUniqueToBackup(tracks: List<TrackModel>) {
        val backup = unshuffledQueueBackup ?: return
        if (tracks.isEmpty()) return
        val existingIds = backup.map { it.id }.toHashSet()
        val additions = tracks.filter { existingIds.add(it.id) }
        if (additions.isNotEmpty()) {
            unshuffledQueueBackup = backup + additions
        }
    }

    fun cycleRepeatMode() {
        val nextRep = (_state.value.repeatMode + 1) % 3
        releaseNextSlot()
        _state.value = _state.value.copy(repeatMode = nextRep)
        persistSessionSnapshot()
    }

    fun setSleepTimerMinutes(minutes: Int?, endOfTrack: Boolean = false) {
        when {
            endOfTrack -> {
                sleepDeadlineElapsedMs = null
                sleepEndOfTrack = true
                _state.value = _state.value.copy(sleepRemainingSecs = null, sleepEndOfTrack = true)
            }
            minutes != null && minutes > 0 -> {
                sleepEndOfTrack = false
                val durMs = minutes * 60_000L
                sleepDeadlineElapsedMs = SystemClock.elapsedRealtime() + durMs
                _state.value = _state.value.copy(
                    sleepRemainingSecs = minutes * 60L,
                    sleepEndOfTrack = false
                )
            }
            else -> {
                sleepDeadlineElapsedMs = null
                sleepEndOfTrack = false
                _state.value = _state.value.copy(sleepRemainingSecs = null, sleepEndOfTrack = false)
                applyVolumes()
            }
        }
    }

    fun togglePlayPause() {
        if (_state.value.isPlaying) {
            pausePlayback()
        } else {
            resumePlayback()
        }
    }

    fun resumePlayback() {
        val snap = _state.value
        if (snap.currentTrack == null) return
        val mp = primaryPlayer
        if (mp == null) {
            ensureServiceStarted()
            loadAndPlayIndex(snap.queueIndex.coerceAtLeast(0), snap.positionMs)
            return
        }
        if (!requestAudioFocus()) return
        ensureServiceStarted()
        try {
            mp.start()
            applyPlaybackParamsSafe(mp)
            applyVolumes()
            updateWakeLock(true)
            _state.value = _state.value.copy(isPlaying = true, isBuffering = false)
            updateMediaSessionAndNotification()
        } catch (_: Throwable) {
            loadAndPlayIndex(snap.queueIndex.coerceAtLeast(0), snap.positionMs)
        }
    }

    fun pausePlayback() {
        resumeOnFocusGain = false
        pauseInternal(abandonFocus = true)
    }

    private fun pauseInternal(abandonFocus: Boolean) {
        if (crossfading) releaseNextSlot()
        primaryPlayer?.let { mp ->
            try {
                if (mp.isPlaying) mp.pause()
            } catch (_: Throwable) {
            }
        }
        if (abandonFocus) abandonAudioFocus()
        updateWakeLock(false)
        _state.value = _state.value.copy(isPlaying = false, isBuffering = false)
        updateMediaSessionAndNotification()
        persistSessionSnapshot()
    }

    fun seekToMs(targetMs: Long) {
        if (crossfading) releaseNextSlot()
        val mp = primaryPlayer
        val dur = _state.value.durationMs
        val clamped = if (dur > 0L) targetMs.coerceIn(0L, dur) else targetMs.coerceAtLeast(0L)
        if (mp != null) {
            pendingSeek?.cancel()
            val live = livePlayers[mp]
            if (live != null && !live.download.isCompleted && clamped > mp.currentPosition) {
                pendingSeek = serviceScope.launch {
                    try {
                        // Keep a margin for the extractor's next reads. Unknown-size HLS
                        // has no byte/time mapping, so forward seeks wait off the audio thread.
                        while (!live.download.isCompleted &&
                            !bufferedForForwardSeek(clamped, dur, live.source.bufferedPermille())) delay(100)
                        if (live.download.isCompleted) live.download.await()
                        if (primaryPlayer === mp) mp.seekTo(clamped.toInt())
                    } catch (_: Exception) { /* cancelled by a track change */ }
                }
                return
            }
            try {
                mp.seekTo(clamped.toInt())
            } catch (_: Throwable) {
            }
        }
        _state.value = _state.value.copy(positionMs = clamped)
        updateMediaSessionState()
    }

    fun skipToNext(userInitiated: Boolean = true) {
        val snap = _state.value
        if (snap.queue.isEmpty()) return
        recordCurrentListenOutcome(completed = !userInitiated)

        val nextIdx = computeNextQueueIndex(snap, ignoreRepeatOne = userInitiated)
        if (nextIdx != null) {
            val prepared = nextSlot
            if (prepared != null && prepared.queueIdx == nextIdx && prepared.track.id == snap.queue[nextIdx].id) {
                promotePreparedSlotToPrimary(prepared)
                return
            }
            loadAndPlayIndex(nextIdx, 0L)
            return
        }

        // End of queue: trigger Smart Radio refill if enabled!
        if (config.autoplayRadio) {
            triggerSmartRadioAndPlayNext()
        } else {
            pausePlayback()
            seekToMs(0L)
        }
    }

    fun skipToPrevious() {
        val snap = _state.value
        if (snap.queue.isEmpty()) return
        if (snap.positionMs > 3_500L && primaryPlayer != null) {
            seekToMs(0L)
            return
        }
        recordCurrentListenOutcome(completed = false)
        val prevIdx = if (snap.queueIndex > 0) {
            snap.queueIndex - 1
        } else if (snap.repeatMode == PlaybackSnapshot.REPEAT_ALL) {
            snap.queue.lastIndex
        } else {
            0
        }
        loadAndPlayIndex(prevIdx, 0L)
    }

    private fun computeNextQueueIndex(snap: PlaybackSnapshot, ignoreRepeatOne: Boolean): Int? {
        if (snap.queue.isEmpty()) return null
        if (!ignoreRepeatOne && snap.repeatMode == PlaybackSnapshot.REPEAT_ONE) {
            return snap.queueIndex.coerceIn(0, snap.queue.lastIndex)
        }
        val cand = snap.queueIndex + 1
        return when {
            cand in snap.queue.indices -> cand
            snap.repeatMode == PlaybackSnapshot.REPEAT_ALL -> 0
            else -> null
        }
    }

    private fun loadAndPlayIndex(index: Int, startPositionMs: Long) {
        val snap = _state.value
        val track = snap.queue.getOrNull(index) ?: return
        val gen = ++loadGeneration
        crossfading = false
        loadJob?.cancel()
        prebufferJob?.cancel()
        releaseNextSlot()
        releasePrimary()

        _state.value = snap.copy(
            queueIndex = index,
            currentTrack = track,
            isBuffering = true,
            isPlaying = true,
            positionMs = startPositionMs,
            durationMs = track.durationMs,
            qualityBadge = "",
            isPreview = false,
            lastError = null
        )
        updateWakeLock(true)
        updateMediaSessionAndNotification()
        fetchArtworkForNotification(track)

        loadJob = serviceScope.launch {
            try {
                val (mp, prepared) = preparePrimaryPlayer(track, startPositionMs == 0L)
                if (gen != loadGeneration) {
                    mp.releaseSafe()
                    return@launch
                }

                if (!requestAudioFocus()) {
                    mp.releaseSafe()
                    _state.value = _state.value.copy(isPlaying = false, isBuffering = false)
                    updateWakeLock(false)
                    return@launch
                }

                val actualDur = resolveReliableDurationMs(
                    playerDurationMs = mp.duration,
                    resolvedDurationMs = prepared.resolvedDurationMs,
                    fallbackDurationMs = track.durationMs,
                    isPreview = prepared.isPreview
                )

                primaryPlayer = mp
                bindOrUpdateEqualizer(mp, reuseExisting = false)
                setupPrimaryListeners(mp, gen)

                if (startPositionMs in 500L until (actualDur - 1_500L).coerceAtLeast(501L)) {
                    mp.seekTo(startPositionMs.toInt())
                }
                mp.start()
                applyPlaybackParamsSafe(mp)
                applyVolumes()
                trackStartedElapsedMs = SystemClock.elapsedRealtime()

                _state.value = _state.value.copy(
                    isPlaying = true,
                    isBuffering = false,
                    durationMs = actualDur,
                    qualityBadge = prepared.quality,
                    isPreview = prepared.isPreview
                )
                updateMediaSessionAndNotification()
                persistSessionSnapshot()

                launch {
                    try {
                        MotlyCore.recordHistory(track)
                        onHistoryUpdated?.invoke(track)
                    } catch (_: Throwable) {
                    }
                }
            } catch (e: Throwable) {
                if (gen != loadGeneration) return@launch
                _state.value = _state.value.copy(
                    isPlaying = false,
                    isBuffering = false,
                    lastError = e.message ?: "Stream unavailable"
                )
                updateWakeLock(false)
                updateMediaSessionAndNotification()
            }
        }
    }

    @OptIn(kotlinx.coroutines.ExperimentalCoroutinesApi::class)
    private suspend fun preparePrimaryPlayer(track: TrackModel, startAtZero: Boolean): Pair<MediaPlayer, PreparedTrack> {
        if (track.catalogSource != null || !startAtZero) {
            val full = MotlyCore.prepareTrack(track, config.preferHq)
            return createConfiguredMediaPlayer(track, full) to full
        }
        val download = serviceScope.async { MotlyCore.prepareTrack(track, config.preferHq) }
        val source = LiveMediaSource()
        var transferred = false
        try {
            while (!download.isCompleted) {
                // Cache hits return the descriptor immediately through onAwait.
                val full = select<PreparedTrack?> {
                    download.onAwait { it }
                    onTimeout(24L) { null }
                }
                if (full != null) return createConfiguredMediaPlayer(track, full) to full
                if (!MotlyCore.openBufferedSource(track.id, source)) continue
                val prefix = PreparedTrack("", "STREAM", false, track.durationMs, false, 0L)
                try {
                    val mp = createConfiguredMediaPlayer(track, prefix, source)
                    livePlayers[mp] = LivePlayer(source, download)
                    transferred = true
                    return mp to prefix
                } catch (e: kotlinx.coroutines.CancellationException) {
                    throw e
                } catch (_: Exception) {
                    // Extractors which require the tail index still get a complete FD.
                    source.close()
                    break
                }
            }
            val full = download.await()
            return createConfiguredMediaPlayer(track, full) to full
        } finally {
            if (!transferred) {
                source.close()
                download.cancel()
            }
        }
    }

    private suspend fun createConfiguredMediaPlayer(track: TrackModel, prepared: PreparedTrack, source: LiveMediaSource? = null): MediaPlayer {
        var created: MediaPlayer? = null
        try {
            return withContext(Dispatchers.IO) {
                val mp = MediaPlayer()
                created = mp
                mp.setAudioAttributes(audioAttributes)
                if (source != null) {
                    mp.setDataSource(source)
                } else if (track.catalogSource != null) {
                    mp.setDataSource(prepared.localPath)
                } else {
                    FileInputStream(File(prepared.localPath)).use { mp.setDataSource(it.fd) }
                }
                mp.prepare()
                val durations = listOfNotNull(track.durationMs.takeIf { it > 0 }, prepared.resolvedDurationMs)
                if (durations.any { expected ->
                        val tolerance = maxOf(8_000L, expected / 20)
                        if (track.catalogSource != null) kotlin.math.abs(mp.duration.toLong() - expected) > tolerance
                        else !prepared.isPreview && mp.duration in 1..34_000 && expected >= 45_000
                    }) throw IllegalStateException("No verified full ad-free recording")
                mp
            }
        } catch (t: Throwable) {
            created.releaseSafe()
            throw t
        }
    }

    private fun setupPrimaryListeners(mp: MediaPlayer, gen: Long) {
        mp.setOnCompletionListener {
            if (gen != loadGeneration) return@setOnCompletionListener
            onTrackCompletedNaturally()
        }
        mp.setOnErrorListener { _, _, _ ->
            if (gen == loadGeneration) {
                skipToNext(userInitiated = false)
            }
            true
        }
    }

    private fun onTrackCompletedNaturally() {
        if (sleepEndOfTrack) {
            sleepEndOfTrack = false
            _state.value = _state.value.copy(sleepEndOfTrack = false)
            recordCurrentListenOutcome(completed = true)
            pausePlayback()
            return
        }
        val slot = nextSlot
        if (slot != null) {
            recordCurrentListenOutcome(completed = true)
            promotePreparedSlotToPrimary(slot)
            return
        }
        skipToNext(userInitiated = false)
    }

    private fun promotePreparedSlotToPrimary(slot: PreparedSlot) {
        val gen = ++loadGeneration
        nextSlot = null
        crossfading = false

        val oldMp = primaryPlayer
        val oldEq = primaryEqualizer
        primaryPlayer = null
        primaryEqualizer = null
        oldEq.releaseSafe()
        oldMp.releaseSafe()

        primaryPlayer = slot.player
        primaryEqualizer = slot.equalizer
        if (primaryEqualizer == null) {
            bindOrUpdateEqualizer(slot.player, reuseExisting = false)
        } else {
            applyEqualizerCurve(primaryEqualizer)
        }
        setupPrimaryListeners(slot.player, gen)

        if (!slot.player.isPlaying) {
            if (requestAudioFocus()) {
                slot.player.start()
            }
        }
        applyPlaybackParamsSafe(slot.player)
        applyVolumes()
        trackStartedElapsedMs = SystemClock.elapsedRealtime()

        val actualDur = resolveReliableDurationMs(
            playerDurationMs = slot.player.duration,
            resolvedDurationMs = slot.durationMs,
            fallbackDurationMs = slot.track.durationMs,
            isPreview = slot.isPreview
        )
        _state.value = _state.value.copy(
            queueIndex = slot.queueIdx,
            currentTrack = slot.track,
            isPlaying = slot.player.isPlaying,
            isBuffering = false,
            positionMs = slot.player.currentPosition.toLong().coerceAtLeast(0L),
            durationMs = actualDur,
            qualityBadge = slot.quality,
            isPreview = slot.isPreview,
            lastError = null
        )
        fetchArtworkForNotification(slot.track)
        updateMediaSessionAndNotification()
        persistSessionSnapshot()

        serviceScope.launch {
            try {
                MotlyCore.recordHistory(slot.track)
                onHistoryUpdated?.invoke(slot.track)
            } catch (_: Throwable) {
            }
        }
    }

    private fun triggerSmartRadioAndPlayNext() {
        if (radioRefillJob?.isActive == true) return
        val snap = _state.value
        if (snap.currentTrack?.catalogSource != null) { pausePlayback(); return }
        val generation = loadGeneration
        _state.value = snap.copy(isBuffering = true)
        radioRefillJob = serviceScope.launch {
            try {
                val fresh = MotlyCore.fetchSmartRadio(
                    queue = snap.queue,
                    queueIndex = snap.queueIndex.takeIf { it >= 0 },
                    seedTrack = snap.currentTrack
                )
                if (generation != loadGeneration || !isActive) return@launch
                val existingIds = _state.value.queue.map { it.id }.toHashSet()
                val unique = fresh.filter { existingIds.add(it.id) }
                if (unique.isNotEmpty()) {
                    val startIdx = _state.value.queue.size
                    appendUniqueToBackup(unique)
                    _state.value = _state.value.copy(queue = _state.value.queue + unique)
                    loadAndPlayIndex(startIdx, 0L)
                } else {
                    pausePlayback()
                }
            } catch (_: Throwable) {
                if (generation == loadGeneration && isActive) pausePlayback()
            }
        }
    }

    private fun maybePrebufferUpcoming(remainingMs: Long) {
        val snap = _state.value
        if (!snap.isPlaying || snap.isBuffering || snap.queue.isEmpty()) return
        val now = SystemClock.elapsedRealtime()
        val generation = loadGeneration

        // Background Smart Radio queue refill ~18s before last track ends (works with screen OFF!)
        if (config.autoplayRadio && snap.currentTrack?.catalogSource == null &&
            snap.repeatMode == PlaybackSnapshot.REPEAT_OFF &&
            snap.queueIndex >= snap.queue.lastIndex &&
            remainingMs <= 18_000L &&
            lastRadioAttemptMs?.let { now - it >= 7_000L } != false &&
            radioRefillJob?.isActive != true
        ) {
            lastRadioAttemptMs = now
            radioRefillJob = serviceScope.launch {
                try {
                    val fresh = MotlyCore.fetchSmartRadio(
                        queue = snap.queue,
                        queueIndex = snap.queueIndex.takeIf { it >= 0 },
                        seedTrack = snap.currentTrack
                    )
                    if (generation != loadGeneration || !isActive) return@launch
                    val existingIds = _state.value.queue.map { it.id }.toHashSet()
                    val unique = fresh.filter { existingIds.add(it.id) }
                    if (unique.isNotEmpty()) {
                        appendUniqueToBackup(unique)
                        _state.value = _state.value.copy(queue = _state.value.queue + unique)
                        persistSessionSnapshot()
                    }
                } catch (_: Throwable) {
                }
            }
        }

        val nextIdx = computeNextQueueIndex(snap, ignoreRepeatOne = false) ?: return
        if (nextIdx == snap.queueIndex && snap.repeatMode != PlaybackSnapshot.REPEAT_ONE) return
        val nextTrack = snap.queue.getOrNull(nextIdx) ?: return
        if (nextSlot?.track?.id == nextTrack.id && nextSlot?.queueIdx == nextIdx) return
        if (prebufferJob?.isActive == true || now < prebufferRetryAfterMs) return

        val speed = config.playbackSpeed.coerceIn(0.5f, 2.0f)
        val fadeMs = (effectiveCrossfadeSecs() * 1_000f).toLong()
        val leadWallMs = (prepareEstimateMs * 2 + fadeMs + 2_000L).coerceIn(15_000L, 60_000L)
        val prebufferLeadMs = (leadWallMs * speed).toLong()
        if (remainingMs > prebufferLeadMs) return

        prebufferJob = serviceScope.launch {
            try {
                val started = SystemClock.elapsedRealtime()
                val prep = MotlyCore.prepareTrack(nextTrack, config.preferHq)
                val mp = createConfiguredMediaPlayer(nextTrack, prep)
                val current = _state.value
                val expectedIndex = computeNextQueueIndex(current, ignoreRepeatOne = false)
                if (generation != loadGeneration || !isActive || expectedIndex != nextIdx || current.queue.getOrNull(nextIdx)?.id != nextTrack.id) {
                    mp.releaseSafe()
                    return@launch
                }
                if (!prep.cached) {
                    val elapsed = (SystemClock.elapsedRealtime() - started).coerceIn(1_000L, 30_000L)
                    prepareEstimateMs = (prepareEstimateMs * 3 + elapsed) / 4
                }
                mp.setVolume(0f, 0f)
                val eq = createEqualizerSafe(mp.audioSessionId)
                applyEqualizerCurve(eq)
                discardNextSlot()
                nextSlot = PreparedSlot(
                    track = nextTrack,
                    queueIdx = nextIdx,
                    localPath = prep.localPath,
                    quality = prep.quality,
                    isPreview = prep.isPreview,
                    durationMs = resolveReliableDurationMs(
                        playerDurationMs = mp.duration,
                        resolvedDurationMs = prep.resolvedDurationMs,
                        fallbackDurationMs = nextTrack.durationMs,
                        isPreview = prep.isPreview
                    ),
                    player = mp,
                    equalizer = eq
                )
            } catch (_: Throwable) {
                if (generation == loadGeneration && isActive) {
                    prebufferRetryAfterMs = SystemClock.elapsedRealtime() + 3_000L
                }
            }
        }
    }

    private fun resolveReliableDurationMs(
        playerDurationMs: Int,
        resolvedDurationMs: Long?,
        fallbackDurationMs: Long,
        isPreview: Boolean
    ): Long {
        val mpDur = playerDurationMs.toLong().takeIf { it > 0L }
        val expected = resolvedDurationMs?.takeIf { it > 0L } ?: fallbackDurationMs.takeIf { it > 0L }
        if (!isPreview && expected != null && expected >= 45_000L) {
            if (mpDur == null || mpDur < (expected * 2L) / 5L) {
                return expected
            }
        }
        return mpDur ?: expected ?: 0L
    }

    private fun effectiveCrossfadeSecs(): Float {
        if (sleepEndOfTrack) return 0f
        return config.crossfadeSecs.coerceIn(0f, 8f)
    }

    private fun startTicker() {
        serviceScope.launch {
            state.map { (it.isPlaying && !it.isBuffering) || it.sleepRemainingSecs != null }
                .distinctUntilChanged()
                .collectLatest { active ->
                    if (!active) return@collectLatest
                    while (isActive) {
                        delay(200L)
                        tickPlayback()
                    }
                }
        }
    }

    private fun tickPlayback() {
        // 1. Sleep timer countdown & gentle fade-out
        var sleepFade = 1.0f
        sleepDeadlineElapsedMs?.let { deadline ->
            val remMs = deadline - SystemClock.elapsedRealtime()
            if (remMs <= 0L) {
                sleepDeadlineElapsedMs = null
                _state.value = _state.value.copy(sleepRemainingSecs = null)
                pausePlayback()
                applyVolumes()
                return
            }
            _state.value = _state.value.copy(sleepRemainingSecs = (remMs + 999L) / 1000L)
            if (remMs < 5_000L) {
                sleepFade = (remMs.toFloat() / 5_000f).coerceIn(0.02f, 1.0f)
            }
        }

        val mp = primaryPlayer ?: return
        val snap = _state.value
        if (!snap.isPlaying || snap.isBuffering) return

        val posMs = try {
            mp.currentPosition.toLong().coerceAtLeast(0L)
        } catch (_: Throwable) {
            return
        }
        val durMs = snap.durationMs.takeIf { it > 0L } ?: try {
            mp.duration.toLong().coerceAtLeast(0L)
        } catch (_: Throwable) {
            0L
        }
        _state.value = snap.copy(positionMs = posMs, durationMs = durMs)

        if (durMs > 0L) {
            val remainingMs = (durMs - posMs).coerceAtLeast(0L)
            maybePrebufferUpcoming(remainingMs)

            // 2. Dual-MediaPlayer Equal-Power (cos/sin) Smart Crossfade
            val xfSecs = effectiveCrossfadeSecs()
            val slot = nextSlot
            if (crossfading && xfSecs < 0.4f) {
                releaseNextSlot()
                return
            }
            if (xfSecs >= 0.4f && slot != null && durMs >= 20_000L) {
                val speed = config.playbackSpeed.coerceIn(0.5f, 2.0f)
                val requestedMs = (xfSecs * 1_000f * speed).toLong()
                val xfMs = if (config.smartCrossfade && slot.durationMs > 0L) {
                    minOf(requestedMs, slot.durationMs / 4)
                } else requestedMs
                if (crossfading || remainingMs in 250L..xfMs) {
                    if (!crossfading) {
                        try {
                            slot.player.setVolume(0f, 0f)
                            slot.player.start()
                            applyPlaybackParamsSafe(slot.player)
                            crossfadeWindowMs = remainingMs.coerceAtLeast(1L)
                            crossfading = true
                        } catch (_: Throwable) {
                            releaseNextSlot()
                            return
                        }
                    }
                    val progress = (1f - (remainingMs.toFloat() / crossfadeWindowMs)).coerceIn(0f, 1f)
                    val theta = (progress * (PI / 2.0)).toFloat()
                    val baseGain = (if (isDucked) 0.22f else 1.0f) * sleepFade
                    val outVol = cos(theta.toDouble()).toFloat() * baseGain
                    val inVol = sin(theta.toDouble()).toFloat() * baseGain
                    applyPrimaryGain(outVol)
                    slot.player.setVolumeSafe(inVol)

                    if (progress >= 0.985f) {
                        recordCurrentListenOutcome(completed = true)
                        promotePreparedSlotToPrimary(slot)
                        return
                    }
                }
            } else {
                applyVolumes(sleepFade)
            }
        }

        // Periodic session persistence every 12 seconds
        val nowElapsed = SystemClock.elapsedRealtime()
        if (nowElapsed - lastSessionSaveElapsedMs >= 12_000L) {
            lastSessionSaveElapsedMs = nowElapsed
            persistSessionSnapshot()
            updateMediaSessionState()
        }
    }

    private fun applyVolumes(sleepFade: Float = 1.0f) {
        if (crossfading) return
        val gain = (if (isDucked) 0.22f else 1.0f) * sleepFade
        applyPrimaryGain(gain)
    }

    private fun applyPrimaryGain(gain: Float) {
        if (primaryGain == gain) return
        val player = primaryPlayer ?: return
        if (player.setVolumeSafe(gain)) primaryGain = gain
    }

    private fun applyPlaybackParamsSafe(mp: MediaPlayer) {
        val speed = config.playbackSpeed.coerceIn(0.5f, 2.0f)
        val pitch = if (config.keepPitch) 1.0f else speed
        if (kotlin.math.abs(speed - 1.0f) < 0.01f && kotlin.math.abs(pitch - 1.0f) < 0.01f) {
            try {
                if (mp.isPlaying) {
                    mp.playbackParams = PlaybackParams().setSpeed(1.0f).setPitch(1.0f)
                }
            } catch (_: Throwable) {
            }
            return
        }
        try {
            mp.playbackParams = PlaybackParams()
                .setAudioFallbackMode(PlaybackParams.AUDIO_FALLBACK_MODE_DEFAULT)
                .setSpeed(speed)
                .setPitch(pitch)
        } catch (_: Throwable) {
        }
    }

    private fun createEqualizerSafe(audioSessionId: Int): Equalizer? {
        if (audioSessionId <= 0) return null
        return try {
            Equalizer(0, audioSessionId)
        } catch (_: Throwable) {
            null
        }
    }

    private fun bindOrUpdateEqualizer(mp: MediaPlayer, reuseExisting: Boolean) {
        if (!reuseExisting || primaryEqualizer == null) {
            primaryEqualizer.releaseSafe()
            primaryEqualizer = createEqualizerSafe(mp.audioSessionId)
        }
        applyEqualizerCurve(primaryEqualizer)
    }

    private fun applyEqualizerCurve(eq: Equalizer?) {
        if (eq == null) return
        try {
            eq.enabled = config.eqEnabled
            if (!config.eqEnabled) return
            val range = eq.bandLevelRange
            val minMb = range[0].toInt()
            val maxMb = range[1].toInt()
            val bands = eq.numberOfBands.toInt()
            for (b in 0 until bands) {
                val bandShort = b.toShort()
                val centerHz = (eq.getCenterFreq(bandShort) / 1000f).coerceAtLeast(20f)
                val targetDb = BuiltInEqPresets.interpolateGainDb(config.eqGains, centerHz)
                val targetMb = (targetDb * 100f).toInt().coerceIn(minMb, maxMb).toShort()
                eq.setBandLevel(bandShort, targetMb)
            }
        } catch (_: Throwable) {
        }
    }

    private fun recordCurrentListenOutcome(completed: Boolean) {
        val cur = _state.value.currentTrack ?: return
        val posSecs = (_state.value.positionMs / 1000.0).coerceAtLeast(0.0)
        if (posSecs < 2.0 && !completed) return
        serviceScope.launch {
            try {
                MotlyCore.recordListen(cur, posSecs, completed)
            } catch (_: Throwable) {
            }
        }
    }

    private fun persistSessionSnapshot() {
        val snap = _state.value
        if (snap.queue.isEmpty()) return
        val posSecs = snap.positionMs / 1000.0
        serviceScope.launch {
            try {
                MotlyCore.saveSession(
                    queue = snap.queue,
                    queueIndex = snap.queueIndex.takeIf { it >= 0 },
                    positionSecs = posSecs,
                    shuffle = snap.shuffle,
                    repeat = snap.repeatMode
                )
            } catch (_: Throwable) {
            }
        }
    }

    private fun fetchArtworkForNotification(track: TrackModel) {
        if (currentArtTrackId == track.id && currentArtBitmap != null) return
        val artUrl = track.hdArtworkUrl() ?: track.artworkUrl
        if (artUrl.isNullOrBlank()) {
            currentArtTrackId = track.id
            currentArtBitmap = null
            return
        }
        serviceScope.launch {
            val bmp = ImageLoader.fetchBitmap(artUrl, 320)
            if (_state.value.currentTrack?.id == track.id) {
                currentArtTrackId = track.id
                currentArtBitmap = bmp
                updateMediaSessionAndNotification()
            }
        }
    }

    private fun setupMediaSession() {
        mediaSession = MediaSessionCompat(this, "MotlySCLMediaSession").apply {
            isActive = true
            setCallback(object : MediaSessionCompat.Callback() {
                override fun onPlay() = resumePlayback()
                override fun onPause() = pausePlayback()
                override fun onSkipToNext() = skipToNext(userInitiated = true)
                override fun onSkipToPrevious() = skipToPrevious()
                override fun onSeekTo(pos: Long) = seekToMs(pos)
                override fun onStop() = stopServiceCleanly()
            })
        }
        updateMediaSessionState()
    }

    private fun updateMediaSessionState() {
        val snap = _state.value
        val pbState = when {
            snap.isBuffering -> PlaybackStateCompat.STATE_BUFFERING
            snap.isPlaying -> PlaybackStateCompat.STATE_PLAYING
            snap.currentTrack != null -> PlaybackStateCompat.STATE_PAUSED
            else -> PlaybackStateCompat.STATE_STOPPED
        }
        val actions = PlaybackStateCompat.ACTION_PLAY or
            PlaybackStateCompat.ACTION_PAUSE or
            PlaybackStateCompat.ACTION_PLAY_PAUSE or
            PlaybackStateCompat.ACTION_SKIP_TO_NEXT or
            PlaybackStateCompat.ACTION_SKIP_TO_PREVIOUS or
            PlaybackStateCompat.ACTION_SEEK_TO or
            PlaybackStateCompat.ACTION_STOP

        val stateBuilder = PlaybackStateCompat.Builder()
            .setActions(actions)
            .setState(
                pbState,
                snap.positionMs,
                if (snap.isPlaying) config.playbackSpeed else 0f,
                SystemClock.elapsedRealtime()
            )
        mediaSession.setPlaybackState(stateBuilder.build())
    }

    private fun updateMediaSessionAndNotification() {
        val snap = _state.value
        val track = snap.currentTrack
        if (track != null) {
            val meta = MediaMetadataCompat.Builder()
                .putString(MediaMetadataCompat.METADATA_KEY_TITLE, track.title)
                .putString(MediaMetadataCompat.METADATA_KEY_ARTIST, track.artist)
                .putLong(MediaMetadataCompat.METADATA_KEY_DURATION, snap.durationMs)
            currentArtBitmap?.takeIf { !it.isRecycled }?.let {
                meta.putBitmap(MediaMetadataCompat.METADATA_KEY_ALBUM_ART, it)
            }
            mediaSession.setMetadata(meta.build())
        }
        updateMediaSessionState()

        if (track == null) return
        val notification = buildNotification(track, snap.isPlaying)
        if (snap.isPlaying || snap.isBuffering) {
            promoteToForeground(notification)
        } else if (foregroundStarted) {
            notificationManager.notify(NOTIFICATION_ID, notification)
        }
    }

    private fun promoteToForeground(notification: Notification) {
        try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                ServiceCompat.startForeground(
                    this,
                    NOTIFICATION_ID,
                    notification,
                    ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK
                )
            } else {
                startForeground(NOTIFICATION_ID, notification)
            }
            foregroundStarted = true
        } catch (_: Throwable) {
            notificationManager.notify(NOTIFICATION_ID, notification)
        }
    }

    private fun buildNotification(track: TrackModel?, playing: Boolean): Notification {
        val openAppIntent = Intent(this, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
        }
        val contentPi = PendingIntent.getActivity(
            this,
            100,
            openAppIntent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        )

        val prevAction = NotificationCompat.Action(
            android.R.drawable.ic_media_previous,
            "Previous",
            serviceActionPendingIntent(ACTION_PREV, 101)
        )
        val toggleAction = NotificationCompat.Action(
            if (playing) android.R.drawable.ic_media_pause else android.R.drawable.ic_media_play,
            if (playing) "Pause" else "Play",
            serviceActionPendingIntent(ACTION_TOGGLE, 102)
        )
        val nextAction = NotificationCompat.Action(
            android.R.drawable.ic_media_next,
            "Next",
            serviceActionPendingIntent(ACTION_NEXT, 103)
        )

        return NotificationCompat.Builder(this, CHANNEL_ID)
            .setSmallIcon(android.R.drawable.ic_media_play)
            .setContentTitle(track?.title ?: getString(R.string.app_name))
            .setContentText(track?.artist ?: "MotlySCL")
            .setSubText(_state.value.qualityBadge.ifEmpty { "MotlySCL" })
            .setLargeIcon(currentArtBitmap?.takeIf { !it.isRecycled })
            .setContentIntent(contentPi)
            .setDeleteIntent(serviceActionPendingIntent(ACTION_STOP, 104))
            .setVisibility(NotificationCompat.VISIBILITY_PUBLIC)
            .setOngoing(playing)
            .setOnlyAlertOnce(true)
            .setShowWhen(false)
            .addAction(prevAction)
            .addAction(toggleAction)
            .addAction(nextAction)
            .setStyle(
                MediaStyle()
                    .setMediaSession(mediaSession.sessionToken)
                    .setShowActionsInCompactView(0, 1, 2)
            )
            .build()
    }

    private fun serviceActionPendingIntent(action: String, reqCode: Int): PendingIntent {
        val i = Intent(this, MediaPlaybackService::class.java).apply { this.action = action }
        return PendingIntent.getService(
            this,
            reqCode,
            i,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        )
    }

    private fun ensureServiceStarted() {
        val intent = Intent(this, MediaPlaybackService::class.java)
        try {
            ContextCompat.startForegroundService(this, intent)
        } catch (_: Throwable) {
            try {
                startService(intent)
            } catch (_: Throwable) {
            }
        }
    }

    private fun stopServiceCleanly() {
        pausePlayback()
        if (foregroundStarted) {
            ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE)
            foregroundStarted = false
        }
        stopSelf()
    }

    private fun ensureNotificationChannel() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val ch = NotificationChannel(
                CHANNEL_ID,
                getString(R.string.playback_channel_name),
                NotificationManager.IMPORTANCE_LOW
            ).apply {
                description = getString(R.string.playback_channel_desc)
                setShowBadge(false)
                lockscreenVisibility = Notification.VISIBILITY_PUBLIC
            }
            notificationManager.createNotificationChannel(ch)
        }
    }

    private fun requestAudioFocus(): Boolean {
        if (hasAudioFocus) return true
        val granted = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val req = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
                .setAudioAttributes(audioAttributes)
                .setAcceptsDelayedFocusGain(true)
                .setWillPauseWhenDucked(false)
                .setOnAudioFocusChangeListener(focusChangeListener)
                .build()
            audioFocusRequest = req
            audioManager.requestAudioFocus(req) == AudioManager.AUDIOFOCUS_REQUEST_GRANTED
        } else {
            @Suppress("DEPRECATION")
            audioManager.requestAudioFocus(
                focusChangeListener,
                AudioManager.STREAM_MUSIC,
                AudioManager.AUDIOFOCUS_GAIN
            ) == AudioManager.AUDIOFOCUS_REQUEST_GRANTED
        }
        hasAudioFocus = granted
        return granted
    }

    private fun abandonAudioFocus() {
        if (!hasAudioFocus) return
        hasAudioFocus = false
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            audioFocusRequest?.let { audioManager.abandonAudioFocusRequest(it) }
        } else {
            @Suppress("DEPRECATION")
            audioManager.abandonAudioFocus(focusChangeListener)
        }
    }

    private fun registerNoisyReceiver() {
        if (noisyReceiverRegistered) return
        ContextCompat.registerReceiver(
            this,
            noisyReceiver,
            IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY),
            ContextCompat.RECEIVER_NOT_EXPORTED
        )
        noisyReceiverRegistered = true
    }

    private fun unregisterNoisyReceiver() {
        if (!noisyReceiverRegistered) return
        try {
            unregisterReceiver(noisyReceiver)
        } catch (_: Throwable) {
        }
        noisyReceiverRegistered = false
    }

    private fun updateWakeLock(hold: Boolean) {
        val wl = wakeLock ?: return
        try {
            if (hold && !wl.isHeld) {
                wl.acquire(6 * 3600 * 1000L)
            } else if (!hold && wl.isHeld) {
                wl.release()
            }
        } catch (_: Throwable) {
        }
    }

    private fun releasePrimary() {
        crossfading = false
        primaryEqualizer.releaseSafe()
        primaryEqualizer = null
        primaryPlayer.releaseSafe()
        primaryPlayer = null
    }

    private fun releaseNextSlot() {
        prebufferJob?.cancel()
        prebufferRetryAfterMs = 0L
        discardNextSlot()
    }

    private fun discardNextSlot() {
        val wasCrossfading = crossfading
        crossfading = false
        val slot = nextSlot ?: return
        nextSlot = null
        slot.equalizer.releaseSafe()
        slot.player.releaseSafe()
        if (wasCrossfading) applyVolumes()
    }

    private fun MediaPlayer?.releaseSafe() {
        if (this == null) return
        livePlayers.remove(this)?.let {
            it.download.cancel()
            it.source.close()
        }
        try {
            reset()
        } catch (_: Throwable) {
        }
        try {
            release()
        } catch (_: Throwable) {
        }
    }

    private fun MediaPlayer.setVolumeSafe(vol: Float): Boolean {
        val c = vol.coerceIn(0f, 1f)
        return try {
            setVolume(c, c)
            true
        } catch (_: Throwable) {
            false
        }
    }

    private fun Equalizer?.releaseSafe() {
        if (this == null) return
        try {
            release()
        } catch (_: Throwable) {
        }
    }

    companion object {
        private const val CHANNEL_ID = "motly_playback_channel"
        private const val NOTIFICATION_ID = 2201
        const val ACTION_TOGGLE = "org.motlysuana.scl.action.TOGGLE"
        const val ACTION_PLAY = "org.motlysuana.scl.action.PLAY"
        const val ACTION_PAUSE = "org.motlysuana.scl.action.PAUSE"
        const val ACTION_NEXT = "org.motlysuana.scl.action.NEXT"
        const val ACTION_PREV = "org.motlysuana.scl.action.PREV"
        const val ACTION_STOP = "org.motlysuana.scl.action.STOP"
    }
}
