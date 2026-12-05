package org.motlysuana.scl.ui

import android.app.Dialog
import android.content.Context
import android.graphics.Color
import android.os.Bundle
import android.text.TextUtils
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.view.WindowManager
import android.widget.FrameLayout
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.TextView
import androidx.recyclerview.widget.LinearLayoutManager
import androidx.recyclerview.widget.RecyclerView
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch
import org.motlysuana.scl.R
import org.motlysuana.scl.core.ImageLoader
import org.motlysuana.scl.core.MotlyCore
import org.motlysuana.scl.core.StringsI18n
import org.motlysuana.scl.core.TrackModel
import org.motlysuana.scl.playback.PlaybackSnapshot

class NowPlayingDialog(
    context: Context,
    private val scope: CoroutineScope,
    private val isVietnameseProvider: () -> Boolean,
    private val pinnedIdsProvider: () -> Set<Long>,
    private val onTogglePlayPause: () -> Unit,
    private val onNext: () -> Unit,
    private val onPrev: () -> Unit,
    private val onSeekMs: (Long) -> Unit,
    private val onToggleShuffle: () -> Unit,
    private val onCycleRepeat: () -> Unit,
    private val onToggleLike: (TrackModel) -> Unit,
    private val onTogglePin: (TrackModel) -> Unit,
    private val onAddToPlaylist: (TrackModel) -> Unit,
    private val onOpenArtist: (Long) -> Unit,
    private val onOpenSleepTimer: () -> Unit,
    private val onOpenEqualizer: () -> Unit,
    private val onJumpToQueueIndex: (Int) -> Unit,
    private val onRemoveQueueIndex: (Int) -> Unit,
    private val onShuffleUpcoming: () -> Unit,
    private val onClearUpcoming: () -> Unit
) : Dialog(context, R.style.Theme_MotlySCL_FullScreenDialog) {

    private var paneMode = 0 // 0 = Cover, 1 = Lyrics, 2 = Up Next
    private var lastLoadedTrackId: Long = 0L
    private var latestSnapshot: PlaybackSnapshot = PlaybackSnapshot()

    private lateinit var qualityBadgeTv: TextView
    private lateinit var sleepBadgeTv: TextView
    private lateinit var paneRow: LinearLayout

    private lateinit var coverPane: LinearLayout
    private lateinit var hdCoverView: ImageView
    private lateinit var titleTv: TextView
    private lateinit var artistTv: TextView
    private lateinit var likeBtn: TextView
    private lateinit var pinBtn: TextView
    private lateinit var addPlBtn: TextView
    private lateinit var sleepBtn: TextView

    private lateinit var lyricsPane: LinearLayout
    private lateinit var lyricsHintTv: TextView
    private lateinit var lyricsStatusTv: TextView
    private lateinit var lyricsRv: RecyclerView
    private lateinit var lyricsAdapter: SyncedLyricsAdapter

    private lateinit var queuePane: LinearLayout
    private lateinit var queueRv: RecyclerView
    private lateinit var queueAdapter: TrackListAdapter

    private lateinit var waveformView: WaveformSeekView
    private lateinit var posTv: TextView
    private lateinit var durTv: TextView

    private lateinit var shuffleBtn: TextView
    private lateinit var playPauseBtn: TextView
    private lateinit var repeatBtn: TextView

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        window?.setLayout(
            WindowManager.LayoutParams.MATCH_PARENT,
            WindowManager.LayoutParams.MATCH_PARENT
        )
        val ctx = context
        val str = StringsI18n.of(isVietnameseProvider())

        val root = LinearLayout(ctx).apply {
            orientation = LinearLayout.VERTICAL
            setBackgroundColor(UiColors.BG_DEEP)
            setPadding(ctx.dp(18), ctx.dp(14), ctx.dp(18), ctx.dp(20))
            layoutParams = ViewGroup.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT
            )
        }

        // 1. Top Header Bar
        val topBar = LinearLayout(ctx).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }
        val closeBtn = TextView(ctx).apply {
            text = "⌄"
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 24f)
            setTextColor(UiColors.TEXT_PRIMARY)
            gravity = Gravity.CENTER
            layoutParams = LinearLayout.LayoutParams(ctx.dp(40), ctx.dp(40))
            setOnClickListener { dismiss() }
        }
        val centerBadges = LinearLayout(ctx).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
        }
        qualityBadgeTv = TextView(ctx).apply {
            text = "MOTLYSCL"
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 10.5f)
            paint.isFakeBoldText = true
            setTextColor(UiColors.ACCENT_ORANGE)
            setPadding(ctx.dp(10), ctx.dp(4), ctx.dp(10), ctx.dp(4))
            background = glassCardBackground(ctx, UiColors.ACCENT_ORANGE_SOFT, UiColors.STROKE_ACTIVE, 999)
        }
        sleepBadgeTv = TextView(ctx).apply {
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 10.5f)
            paint.isFakeBoldText = true
            setTextColor(UiColors.ACCENT_SKY)
            setPadding(ctx.dp(10), ctx.dp(4), ctx.dp(10), ctx.dp(4))
            background = glassCardBackground(ctx, UiColors.ACCENT_SKY_SOFT, 0, 999, 0)
            visibility = View.GONE
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            ).apply { marginStart = ctx.dp(6) }
            setOnClickListener { onOpenSleepTimer() }
        }
        centerBadges.addView(qualityBadgeTv)
        centerBadges.addView(sleepBadgeTv)

        val eqShortcutBtn = TextView(ctx).apply {
            text = "EQ"
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
            paint.isFakeBoldText = true
            setTextColor(UiColors.TEXT_PRIMARY)
            gravity = Gravity.CENTER
            layoutParams = LinearLayout.LayoutParams(ctx.dp(40), ctx.dp(36))
            background = glassCardBackground(ctx, UiColors.BG_CARD, UiColors.STROKE_SUBTLE, 10)
            setOnClickListener { onOpenEqualizer() }
        }
        topBar.addView(closeBtn)
        topBar.addView(centerBadges)
        topBar.addView(eqShortcutBtn)
        root.addView(topBar)

        // 2. Mode Switcher (`Cover | Lyrics | Up Next`)
        paneRow = LinearLayout(ctx).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER
            setPadding(0, ctx.dp(10), 0, ctx.dp(12))
        }
        root.addView(paneRow)

        // 3. Center Content Frame
        val centerFrame = FrameLayout(ctx).apply {
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                0,
                1f
            )
        }

        // 3A. Cover Pane
        coverPane = LinearLayout(ctx).apply {
            orientation = LinearLayout.VERTICAL
            gravity = Gravity.CENTER_HORIZONTAL
            layoutParams = FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT
            )
        }
        val screenW = ctx.resources.displayMetrics.widthPixels
        val artSize = (screenW - ctx.dp(64)).coerceIn(ctx.dp(200), ctx.dp(320))
        hdCoverView = ImageView(ctx).apply {
            layoutParams = LinearLayout.LayoutParams(artSize, artSize).apply {
                topMargin = ctx.dp(6)
                bottomMargin = ctx.dp(16)
            }
            scaleType = ImageView.ScaleType.CENTER_CROP
            setBackgroundColor(UiColors.BG_CARD)
            clipRoundedCorners(22)
        }
        titleTv = TextView(ctx).apply {
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 20f)
            setTextColor(UiColors.TEXT_PRIMARY)
            paint.isFakeBoldText = true
            gravity = Gravity.CENTER
            maxLines = 2
            ellipsize = TextUtils.TruncateAt.END
        }
        artistTv = TextView(ctx).apply {
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 14.5f)
            setTextColor(UiColors.ACCENT_ORANGE)
            gravity = Gravity.CENTER
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
            setPadding(0, ctx.dp(4), 0, ctx.dp(14))
            setOnClickListener {
                latestSnapshot.currentTrack?.artistId?.takeIf { it > 0L }?.let { aid ->
                    onOpenArtist(aid)
                }
            }
        }

        val quickRow = LinearLayout(ctx).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER
        }
        fun makeQuickBtn(label: String, action: () -> Unit): TextView = TextView(ctx).apply {
            text = label
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 12.5f)
            setTextColor(UiColors.TEXT_PRIMARY)
            paint.isFakeBoldText = true
            gravity = Gravity.CENTER
            setPadding(ctx.dp(12), ctx.dp(8), ctx.dp(12), ctx.dp(8))
            background = glassCardBackground(ctx, UiColors.BG_CARD, UiColors.STROKE_SUBTLE, 12)
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            ).apply { marginEnd = ctx.dp(8) }
            setOnClickListener { action() }
        }

        likeBtn = makeQuickBtn("♡ Like") {
            latestSnapshot.currentTrack?.let(onToggleLike)
        }
        pinBtn = makeQuickBtn("⬇ Offline") {
            latestSnapshot.currentTrack?.let(onTogglePin)
        }
        addPlBtn = makeQuickBtn("＋ Playlist") {
            latestSnapshot.currentTrack?.let(onAddToPlaylist)
        }
        sleepBtn = makeQuickBtn("🌙 Sleep") {
            onOpenSleepTimer()
        }.apply {
            (layoutParams as LinearLayout.LayoutParams).marginEnd = 0
        }

        quickRow.addView(likeBtn)
        quickRow.addView(pinBtn)
        quickRow.addView(addPlBtn)
        quickRow.addView(sleepBtn)

        coverPane.addView(hdCoverView)
        coverPane.addView(titleTv)
        coverPane.addView(artistTv)
        coverPane.addView(quickRow)

        // 3B. Synced Lyrics Pane
        lyricsPane = LinearLayout(ctx).apply {
            orientation = LinearLayout.VERTICAL
            visibility = View.GONE
            background = glassCardBackground(ctx, UiColors.BG_SURFACE, UiColors.STROKE_SUBTLE, 18)
            setPadding(ctx.dp(12), ctx.dp(12), ctx.dp(12), ctx.dp(12))
            layoutParams = FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT
            )
        }
        lyricsHintTv = TextView(ctx).apply {
            text = str.lyricsTapHint
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 11.5f)
            setTextColor(UiColors.ACCENT_SKY)
            paint.isFakeBoldText = true
            setPadding(ctx.dp(8), 0, ctx.dp(8), ctx.dp(6))
        }
        lyricsStatusTv = TextView(ctx).apply {
            text = str.lyricsLoading
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
            setTextColor(UiColors.TEXT_SECONDARY)
            gravity = Gravity.CENTER
            setPadding(ctx.dp(16), ctx.dp(24), ctx.dp(16), ctx.dp(24))
        }
        lyricsAdapter = SyncedLyricsAdapter { seekSecs ->
            onSeekMs((seekSecs * 1000.0).toLong())
        }
        lyricsRv = RecyclerView(ctx).apply {
            layoutManager = LinearLayoutManager(ctx)
            adapter = lyricsAdapter
            if (ImageLoader.lowSpecMode) itemAnimator = null
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                0,
                1f
            )
        }
        lyricsPane.addView(lyricsHintTv)
        lyricsPane.addView(lyricsStatusTv)
        lyricsPane.addView(lyricsRv)

        // 3C. Up Next Queue Pane
        queuePane = LinearLayout(ctx).apply {
            orientation = LinearLayout.VERTICAL
            visibility = View.GONE
            layoutParams = FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT
            )
        }
        val queueHeader = LinearLayout(ctx).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(0, 0, 0, ctx.dp(8))
        }
        queueHeader.addView(TextView(ctx).apply {
            text = str.nowPlayingUpNext
            setTextColor(UiColors.TEXT_PRIMARY)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 15f)
            paint.isFakeBoldText = true
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
        })
        queueHeader.addView(makeChipTextView(ctx, str.shuffle, false) {
            onShuffleUpcoming()
        }.apply {
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            ).apply { marginEnd = ctx.dp(6) }
        })
        queueHeader.addView(makeChipTextView(ctx, "Clear", false) {
            onClearUpcoming()
        })

        queueAdapter = TrackListAdapter(
            onTrackClick = { _, pos -> onJumpToQueueIndex(pos) },
            onMoreClick = { _, pos -> onRemoveQueueIndex(pos) }
        )
        queueRv = RecyclerView(ctx).apply {
            layoutManager = LinearLayoutManager(ctx)
            adapter = queueAdapter
            if (ImageLoader.lowSpecMode) itemAnimator = null
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                0,
                1f
            )
        }
        queuePane.addView(queueHeader)
        queuePane.addView(queueRv)

        centerFrame.addView(coverPane)
        centerFrame.addView(lyricsPane)
        centerFrame.addView(queuePane)
        root.addView(centerFrame)

        // 4. Custom Canvas Waveform Seekbar + Timestamps
        waveformView = WaveformSeekView(ctx).apply {
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ctx.dp(52)
            ).apply { topMargin = ctx.dp(10) }
            onScrubProgress = { frac, scrubbing ->
                if (scrubbing && latestSnapshot.durationMs > 0L) {
                    val scrubMs = (frac * latestSnapshot.durationMs).toLong()
                    posTv.text = StringsI18n.formatDuration(scrubMs)
                }
            }
            onSeekConfirmed = { frac ->
                val dur = latestSnapshot.durationMs
                if (dur > 0L) {
                    onSeekMs((frac * dur).toLong())
                }
            }
        }
        root.addView(waveformView)

        val timeRow = LinearLayout(ctx).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(ctx.dp(4), ctx.dp(2), ctx.dp(4), ctx.dp(10))
        }
        posTv = TextView(ctx).apply {
            text = "0:00"
            setTextColor(UiColors.TEXT_SECONDARY)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
        }
        durTv = TextView(ctx).apply {
            text = "0:00"
            setTextColor(UiColors.TEXT_SECONDARY)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
        }
        timeRow.addView(posTv)
        timeRow.addView(durTv)
        root.addView(timeRow)

        // 5. Transport Bar
        val transportRow = LinearLayout(ctx).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER
        }
        fun makeTransportIcon(label: String, sizeSp: Float = 20f, onClick: () -> Unit): TextView =
            TextView(ctx).apply {
                text = label
                setTextSize(TypedValue.COMPLEX_UNIT_SP, sizeSp)
                setTextColor(UiColors.TEXT_PRIMARY)
                gravity = Gravity.CENTER
                layoutParams = LinearLayout.LayoutParams(ctx.dp(52), ctx.dp(52)).apply {
                    marginStart = ctx.dp(6)
                    marginEnd = ctx.dp(6)
                }
                setOnClickListener { onClick() }
            }

        shuffleBtn = makeTransportIcon("⇄", 18f) { onToggleShuffle() }
        val prevBtn = makeTransportIcon("⏮", 22f) { onPrev() }
        playPauseBtn = TextView(ctx).apply {
            text = "▶"
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 24f)
            setTextColor(Color.WHITE)
            paint.isFakeBoldText = true
            gravity = Gravity.CENTER
            layoutParams = LinearLayout.LayoutParams(ctx.dp(68), ctx.dp(68)).apply {
                marginStart = ctx.dp(12)
                marginEnd = ctx.dp(12)
            }
            background = solidAccentButtonBg(ctx, UiColors.ACCENT_ORANGE, 999)
            setOnClickListener { onTogglePlayPause() }
        }
        val nextBtn = makeTransportIcon("⏭", 22f) { onNext() }
        repeatBtn = makeTransportIcon("🔁", 17f) { onCycleRepeat() }

        transportRow.addView(shuffleBtn)
        transportRow.addView(prevBtn)
        transportRow.addView(playPauseBtn)
        transportRow.addView(nextBtn)
        transportRow.addView(repeatBtn)
        root.addView(transportRow)

        setContentView(root)
        renderPaneTabs()
        bindSnapshot(latestSnapshot)
    }

    private fun renderPaneTabs() {
        if (!::paneRow.isInitialized) return
        val ctx = context
        val str = StringsI18n.of(isVietnameseProvider())
        paneRow.removeAllViews()
        val labels = listOf(str.nowPlayingCover, str.nowPlayingLyrics, str.nowPlayingUpNext)
        labels.forEachIndexed { index, label ->
            val chip = makeChipTextView(ctx, label, paneMode == index) {
                paneMode = index
                renderPaneTabs()
            }.apply {
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply {
                    if (index < labels.lastIndex) marginEnd = ctx.dp(8)
                }
            }
            paneRow.addView(chip)
        }
        coverPane.visibility = if (paneMode == 0) View.VISIBLE else View.GONE
        lyricsPane.visibility = if (paneMode == 1) View.VISIBLE else View.GONE
        queuePane.visibility = if (paneMode == 2) View.VISIBLE else View.GONE
    }

    fun bindSnapshot(snap: PlaybackSnapshot) {
        latestSnapshot = snap
        if (!::titleTv.isInitialized) return
        val track = snap.currentTrack ?: return
        val pinned = pinnedIdsProvider().contains(track.id)

        titleTv.text = track.title
        artistTv.text = track.artist
        qualityBadgeTv.text = when {
            snap.isBuffering -> "BUFFERING…"
            snap.qualityBadge.isNotEmpty() -> snap.qualityBadge
            pinned -> "OFFLINE"
            else -> "STREAMING"
        }

        when {
            snap.sleepEndOfTrack -> {
                sleepBadgeTv.visibility = View.VISIBLE
                sleepBadgeTv.text = "🌙 EOT"
            }
            snap.sleepRemainingSecs != null -> {
                sleepBadgeTv.visibility = View.VISIBLE
                sleepBadgeTv.text = "🌙 ${StringsI18n.formatDuration(snap.sleepRemainingSecs * 1000L)}"
            }
            else -> sleepBadgeTv.visibility = View.GONE
        }

        likeBtn.text = if (track.liked) "♥ Liked" else "♡ Like"
        likeBtn.setTextColor(if (track.liked) UiColors.ACCENT_ORANGE else UiColors.TEXT_PRIMARY)

        pinBtn.text = if (pinned) "✓ Offline" else "⬇ Offline"
        pinBtn.setTextColor(if (pinned) UiColors.ACCENT_EMERALD else UiColors.TEXT_PRIMARY)

        playPauseBtn.text = if (snap.isPlaying) "⏸" else "▶"
        shuffleBtn.setTextColor(if (snap.shuffle) UiColors.ACCENT_ORANGE else UiColors.TEXT_SECONDARY)
        repeatBtn.text = when (snap.repeatMode) {
            PlaybackSnapshot.REPEAT_ONE -> "🔂"
            PlaybackSnapshot.REPEAT_ALL -> "🔁"
            else -> "↻"
        }
        repeatBtn.setTextColor(
            if (snap.repeatMode != PlaybackSnapshot.REPEAT_OFF) UiColors.ACCENT_ORANGE
            else UiColors.TEXT_SECONDARY
        )

        if (!waveformView.isScrubbing) {
            posTv.text = StringsI18n.formatDuration(snap.positionMs)
            val frac = if (snap.durationMs > 0L) {
                (snap.positionMs.toFloat() / snap.durationMs.toFloat()).coerceIn(0f, 1f)
            } else 0f
            waveformView.setProgressFraction(frac)
        }
        durTv.text = StringsI18n.formatDuration(snap.durationMs)

        queueAdapter.submit(snap.queue, track.id, pinnedIdsProvider())

        val activeLyricIdx = lyricsAdapter.updatePlaybackPosition(snap.positionMs / 1000.0)
        if (paneMode == 1 && activeLyricIdx >= 0) {
            (lyricsRv.layoutManager as? LinearLayoutManager)?.scrollToPositionWithOffset(
                activeLyricIdx,
                lyricsRv.height / 3
            )
        }

        if (lastLoadedTrackId != track.id) {
            lastLoadedTrackId = track.id
            ImageLoader.loadInto(hdCoverView, track.hdArtworkUrl() ?: track.artworkUrl, 500, R.drawable.app_logo)
            loadWaveformAndLyrics(track)
        }
    }

    private fun loadWaveformAndLyrics(track: TrackModel) {
        val str = StringsI18n.of(isVietnameseProvider())
        waveformView.setWaveformBars(null)
        lyricsStatusTv.visibility = View.VISIBLE
        lyricsStatusTv.text = str.lyricsLoading
        lyricsHintTv.visibility = View.GONE
        lyricsAdapter.submitPlain(emptyList())

        scope.launch {
            try {
                val bars = MotlyCore.fetchWaveform(track.id)
                if (lastLoadedTrackId == track.id && bars.isNotEmpty()) {
                    waveformView.setWaveformBars(bars)
                }
            } catch (_: Throwable) {
            }
        }

        scope.launch {
            try {
                val lrc = MotlyCore.fetchLyrics(track)
                if (lastLoadedTrackId != track.id) return@launch
                when (lrc.kind) {
                    "synced" -> {
                        lyricsStatusTv.visibility = View.GONE
                        lyricsHintTv.visibility = View.VISIBLE
                        lyricsHintTv.text = str.lyricsTapHint
                        lyricsAdapter.submitSynced(lrc.syncedLines)
                    }
                    "plain" -> {
                        lyricsStatusTv.visibility = View.GONE
                        lyricsHintTv.visibility = View.GONE
                        lyricsAdapter.submitPlain(lrc.plainLines)
                    }
                    "instrumental" -> {
                        lyricsStatusTv.visibility = View.VISIBLE
                        lyricsStatusTv.text = "♪ Instrumental"
                    }
                    else -> {
                        lyricsStatusTv.visibility = View.VISIBLE
                        lyricsStatusTv.text = str.lyricsEmpty
                    }
                }
            } catch (_: Throwable) {
                if (lastLoadedTrackId == track.id) {
                    lyricsStatusTv.visibility = View.VISIBLE
                    lyricsStatusTv.text = str.lyricsEmpty
                }
            }
        }
    }
}
