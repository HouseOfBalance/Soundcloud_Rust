package org.motlysuana.scl.ui

import android.animation.ValueAnimator
import android.app.Dialog
import android.content.Context
import android.graphics.Color
import android.graphics.drawable.GradientDrawable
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
    private var controlsPinned: Boolean? = null
    private var controlsInVietnamese: Boolean? = null
    private var scrolledLyricIndex = -1
    private var currentGlowColor: Int = UiColors.ACCENT_ORANGE
    private var ambientAnimator: ValueAnimator? = null

    private lateinit var ambientGlowView: View
    private lateinit var qualityBadgeTv: TextView
    private lateinit var sleepBadgePill: LinearLayout
    private lateinit var sleepBadgeTv: TextView
    private lateinit var paneCapsule: LinearLayout

    private lateinit var coverPane: LinearLayout
    private lateinit var hdCoverView: ImageView
    private lateinit var titleTv: TextView
    private lateinit var artistTv: TextView
    private lateinit var playlistAction: View

    private lateinit var likeActionBox: LinearLayout
    private lateinit var likeActionIcon: ImageView
    private lateinit var likeActionTv: TextView

    private lateinit var pinActionBox: LinearLayout
    private lateinit var pinActionIcon: ImageView
    private lateinit var pinActionTv: TextView

    private lateinit var sleepActionBox: LinearLayout
    private lateinit var sleepActionIcon: ImageView
    private lateinit var sleepActionTv: TextView

    private lateinit var lyricsPane: LinearLayout
    private lateinit var lyricsHintTv: TextView
    private lateinit var lyricsEmptyBox: LinearLayout
    private lateinit var lyricsStatusTv: TextView
    private lateinit var lyricsRv: RecyclerView
    private lateinit var lyricsAdapter: SyncedLyricsAdapter

    private lateinit var queuePane: LinearLayout
    private lateinit var queueRv: RecyclerView
    private lateinit var queueAdapter: TrackListAdapter

    private lateinit var waveformView: WaveformSeekView
    private lateinit var posTv: TextView
    private lateinit var durTv: TextView

    private lateinit var shuffleBtn: ImageView
    private lateinit var playPauseBtn: ImageView
    private lateinit var repeatBtn: ImageView

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        window?.setLayout(
            WindowManager.LayoutParams.MATCH_PARENT,
            WindowManager.LayoutParams.MATCH_PARENT
        )
        val ctx = context
        val isVi = isVietnameseProvider()
        val str = StringsI18n.of(isVi)

        val outerFrame = FrameLayout(ctx).apply {
            setBackgroundColor(UiColors.BG_DEEP)
            layoutParams = ViewGroup.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT
            )
        }

        ambientGlowView = View(ctx).apply {
            layoutParams = FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT
            )
        }
        applyAmbientGradient(currentGlowColor)
        outerFrame.addView(ambientGlowView)

        val root = LinearLayout(ctx).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(ctx.dp(18), ctx.dp(10), ctx.dp(18), ctx.dp(18))
            layoutParams = FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT
            )
        }
        outerFrame.addView(root)

        // 1. Top Header Bar
        val topBar = LinearLayout(ctx).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }
        val closeBtn = makeIconButton(
            context = ctx,
            icon = IconId.CHEVRON_DOWN,
            sizeDp = 48,
            iconDp = 24,
            tint = UiColors.TEXT_PRIMARY,
            contentDesc = if (isVi) "Thu nhỏ trình phát" else "Minimize player"
        ) { dismiss() }

        val centerBadges = LinearLayout(ctx).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
        }
        qualityBadgeTv = TextView(ctx).apply {
            text = "MOTLYSCL"
            typeface = UiFonts.bold
            tabularNums()
            letterSpacing = 0.04f
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 10.5f)
            setTextColor(UiColors.ACCENT_ORANGE)
            setPadding(ctx.dp(10), ctx.dp(4), ctx.dp(10), ctx.dp(4))
            background = glassCardBackground(ctx, UiColors.ACCENT_ORANGE_SOFT, UiColors.STROKE_ACTIVE, 999)
        }

        sleepBadgePill = LinearLayout(ctx).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            minimumHeight = ctx.dp(30)
            setPadding(ctx.dp(10), ctx.dp(4), ctx.dp(10), ctx.dp(4))
            background = rippleBackground(ctx, UiColors.ACCENT_SKY_SOFT, 0x4460A5FA, 999, 1)
            visibility = View.GONE
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            ).apply { marginStart = ctx.dp(6) }
            isClickable = true
            isFocusable = true
            setOnClickListener { onOpenSleepTimer() }
        }
        sleepBadgePill.addView(ImageView(ctx).apply {
            layoutParams = LinearLayout.LayoutParams(ctx.dp(12), ctx.dp(12)).apply {
                marginEnd = ctx.dp(5)
            }
            setImageDrawable(ctx.iconDrawable(IconId.MOON, 12, UiColors.ACCENT_SKY))
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        })
        sleepBadgeTv = TextView(ctx).apply {
            typeface = UiFonts.bold
            tabularNums()
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 10.5f)
            setTextColor(UiColors.ACCENT_SKY)
        }
        sleepBadgePill.addView(sleepBadgeTv)

        centerBadges.addView(qualityBadgeTv)
        centerBadges.addView(sleepBadgePill)

        val eqShortcutBtn = makeIconButton(
            context = ctx,
            icon = IconId.EQUALIZER,
            sizeDp = 48,
            iconDp = 20,
            tint = UiColors.TEXT_PRIMARY,
            bgFill = UiColors.BG_SURFACE,
            strokeColor = UiColors.STROKE_SUBTLE,
            strokePx = 1,
            contentDesc = str.eqTitle
        ) { onOpenEqualizer() }

        topBar.addView(closeBtn)
        topBar.addView(centerBadges)
        topBar.addView(eqShortcutBtn)
        root.addView(topBar)

        // 2. Recessed Segmented Switcher (`Cover | Lyrics | Up Next`)
        paneCapsule = LinearLayout(ctx).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(ctx.dp(3), ctx.dp(3), ctx.dp(3), ctx.dp(3))
            background = glassCardBackground(ctx, UiColors.BG_SURFACE, UiColors.STROKE_SUBTLE, 999, 1)
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            ).apply {
                topMargin = ctx.dp(8)
                bottomMargin = ctx.dp(10)
            }
        }
        root.addView(paneCapsule)

        // 3. Center Content Frame
        val centerFrame = FrameLayout(ctx).apply {
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                0,
                1f
            )
        }

        // 3A. Cover Stage
        coverPane = LinearLayout(ctx).apply {
            orientation = LinearLayout.VERTICAL
            gravity = Gravity.CENTER
            layoutParams = FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT
            )
        }
        val dm = ctx.resources.displayMetrics
        val maxByW = dm.widthPixels - ctx.dp(56)
        val maxByH = (dm.heightPixels * 0.35f).toInt()
        val artSize = minOf(maxByW, maxByH).coerceIn(ctx.dp(164), ctx.dp(312))

        hdCoverView = ImageView(ctx).apply {
            layoutParams = LinearLayout.LayoutParams(artSize, artSize).apply {
                bottomMargin = ctx.dp(16)
            }
            scaleType = ImageView.ScaleType.CENTER_CROP
            setBackgroundColor(UiColors.BG_CARD)
            elevation = ctx.dpF(18f)
            clipRoundedCorners(22)
            foreground = glassCardBackground(ctx, Color.TRANSPARENT, 0x22FFFFFF, cornerDp = 22, strokePx = 1)
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        }

        titleTv = TextView(ctx).apply {
            typeface = UiFonts.bold
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 21f)
            setTextColor(UiColors.TEXT_PRIMARY)
            gravity = Gravity.CENTER
            maxLines = 2
            ellipsize = TextUtils.TruncateAt.END
        }

        artistTv = TextView(ctx).apply {
            typeface = UiFonts.medium
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 15f)
            setTextColor(UiColors.ACCENT_ORANGE)
            gravity = Gravity.CENTER
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
            minimumHeight = ctx.dp(36)
            setPadding(ctx.dp(12), ctx.dp(4), ctx.dp(12), ctx.dp(6))
            background = borderlessRipple(ctx, cornerDp = 10)
            isClickable = true
            isFocusable = true
            setOnClickListener {
                latestSnapshot.currentTrack?.artistId?.takeIf { it > 0L }?.let { aid ->
                    onOpenArtist(aid)
                }
            }
        }

        val quickRow = LinearLayout(ctx).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            ).apply { topMargin = ctx.dp(8) }
        }

        fun buildActionCell(
            initialIcon: IconId,
            initialLabel: String,
            isLast: Boolean = false,
            action: () -> Unit
        ): Triple<LinearLayout, ImageView, TextView> {
            val iconIv = ImageView(ctx).apply {
                layoutParams = LinearLayout.LayoutParams(ctx.dp(17), ctx.dp(17)).apply {
                    marginEnd = ctx.dp(5)
                }
                setImageDrawable(ctx.iconDrawable(initialIcon, 17, UiColors.TEXT_PRIMARY))
                importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
            }
            val labelTv = TextView(ctx).apply {
                text = initialLabel
                typeface = UiFonts.medium
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 11.5f)
                setTextColor(UiColors.TEXT_PRIMARY)
                maxLines = 1
                ellipsize = TextUtils.TruncateAt.END
                importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
            }
            val box = LinearLayout(ctx).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER
                minimumHeight = ctx.dp(48)
                setPadding(ctx.dp(6), ctx.dp(8), ctx.dp(6), ctx.dp(8))
                background = rippleBackground(ctx, UiColors.BG_SURFACE, UiColors.STROKE_SUBTLE, 14)
                layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f).apply {
                    if (!isLast) marginEnd = ctx.dp(6)
                }
                contentDescription = initialLabel
                isClickable = true
                isFocusable = true
                addView(iconIv)
                addView(labelTv)
                setOnClickListener { action() }
            }
            return Triple(box, iconIv, labelTv)
        }

        val likeTriple = buildActionCell(IconId.HEART_OUTLINE, if (isVi) "Thích" else "Like") {
            latestSnapshot.currentTrack?.let(onToggleLike)
        }
        likeActionBox = likeTriple.first
        likeActionIcon = likeTriple.second
        likeActionTv = likeTriple.third

        val pinTriple = buildActionCell(IconId.DOWNLOAD, if (isVi) "Tải về" else "Offline") {
            latestSnapshot.currentTrack?.let(onTogglePin)
        }
        pinActionBox = pinTriple.first
        pinActionIcon = pinTriple.second
        pinActionTv = pinTriple.third

        val addTriple = buildActionCell(IconId.PLUS, "Playlist") {
            latestSnapshot.currentTrack?.let(onAddToPlaylist)
        }
        playlistAction = addTriple.first

        val sleepTriple = buildActionCell(IconId.MOON, if (isVi) "Hẹn giờ" else "Sleep", isLast = true) {
            onOpenSleepTimer()
        }
        sleepActionBox = sleepTriple.first
        sleepActionIcon = sleepTriple.second
        sleepActionTv = sleepTriple.third

        quickRow.addView(likeActionBox)
        quickRow.addView(pinActionBox)
        quickRow.addView(addTriple.first)
        quickRow.addView(sleepActionBox)

        coverPane.addView(hdCoverView)
        coverPane.addView(titleTv)
        coverPane.addView(artistTv)
        coverPane.addView(quickRow)

        // 3B. Synced Karaoke Lyrics Pane
        lyricsPane = LinearLayout(ctx).apply {
            orientation = LinearLayout.VERTICAL
            visibility = View.GONE
            background = glassCardBackground(ctx, UiColors.BG_SURFACE, UiColors.STROKE_SUBTLE, 20)
            setPadding(ctx.dp(12), ctx.dp(12), ctx.dp(12), ctx.dp(12))
            layoutParams = FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT
            )
        }
        lyricsHintTv = TextView(ctx).apply {
            text = str.lyricsTapHint
            typeface = UiFonts.medium
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
            setTextColor(UiColors.ACCENT_SKY)
            setPadding(ctx.dp(10), ctx.dp(2), ctx.dp(10), ctx.dp(8))
        }
        lyricsEmptyBox = LinearLayout(ctx).apply {
            orientation = LinearLayout.VERTICAL
            gravity = Gravity.CENTER
            setPadding(ctx.dp(20), ctx.dp(32), ctx.dp(20), ctx.dp(32))
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            )
        }
        lyricsEmptyBox.addView(ImageView(ctx).apply {
            layoutParams = LinearLayout.LayoutParams(ctx.dp(36), ctx.dp(36)).apply {
                bottomMargin = ctx.dp(10)
            }
            setImageDrawable(ctx.iconDrawable(IconId.MUSIC_NOTE, 32, UiColors.TEXT_MUTED))
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        })
        lyricsStatusTv = TextView(ctx).apply {
            text = str.lyricsLoading
            typeface = UiFonts.medium
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
            setTextColor(UiColors.TEXT_SECONDARY)
            gravity = Gravity.CENTER
        }
        lyricsEmptyBox.addView(lyricsStatusTv)

        lyricsAdapter = SyncedLyricsAdapter { seekSecs ->
            onSeekMs((seekSecs * 1000.0).toLong())
        }
        lyricsRv = RecyclerView(ctx).apply {
            layoutManager = LinearLayoutManager(ctx)
            adapter = lyricsAdapter
            clipToPadding = false
            setPadding(0, ctx.dp(4), 0, ctx.dp(28))
            if (ImageLoader.lowSpecMode) itemAnimator = null
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                0,
                1f
            )
        }
        lyricsPane.addView(lyricsHintTv)
        lyricsPane.addView(lyricsEmptyBox)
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
            typeface = UiFonts.bold
            setTextColor(UiColors.TEXT_PRIMARY)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 16f)
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
        })
        queueHeader.addView(makeChipTextView(ctx, str.shuffle, false, leadingIcon = IconId.SHUFFLE) {
            onShuffleUpcoming()
        }.apply {
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            ).apply { marginEnd = ctx.dp(6) }
        })
        queueHeader.addView(makeChipTextView(ctx, if (isVi) "Dọn" else "Clear", false, leadingIcon = IconId.TRASH) {
            onClearUpcoming()
        })

        queueAdapter = TrackListAdapter(
            onTrackClick = { _, pos -> onJumpToQueueIndex(pos) },
            onMoreClick = { _, pos -> onRemoveQueueIndex(pos) },
            actionIcon = IconId.CLOSE,
            actionContentDesc = if (isVi) "Xóa khỏi hàng đợi" else "Remove from queue"
        )
        queueRv = RecyclerView(ctx).apply {
            layoutManager = LinearLayoutManager(ctx)
            adapter = queueAdapter
            clipToPadding = false
            setPadding(0, 0, 0, ctx.dp(16))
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

        // 4. Custom Canvas Waveform Seekbar + Tabular Timestamps
        waveformView = WaveformSeekView(ctx).apply {
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ctx.dp(54)
            ).apply { topMargin = ctx.dp(8) }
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
            setPadding(ctx.dp(4), ctx.dp(2), ctx.dp(4), ctx.dp(8))
        }
        posTv = TextView(ctx).apply {
            text = "0:00"
            typeface = UiFonts.medium
            tabularNums()
            setTextColor(UiColors.TEXT_SECONDARY)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
        }
        durTv = TextView(ctx).apply {
            text = "0:00"
            typeface = UiFonts.medium
            tabularNums()
            setTextColor(UiColors.TEXT_SECONDARY)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
        }
        timeRow.addView(posTv)
        timeRow.addView(durTv)
        root.addView(timeRow)

        // 5. Studio Transport Cluster
        val transportRow = LinearLayout(ctx).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER
            setPadding(0, ctx.dp(2), 0, ctx.dp(2))
        }

        shuffleBtn = makeIconButton(
            context = ctx,
            icon = IconId.SHUFFLE,
            sizeDp = 48,
            iconDp = 20,
            tint = UiColors.TEXT_SECONDARY,
            contentDesc = str.shuffle
        ) { onToggleShuffle() }.apply {
            (layoutParams as LinearLayout.LayoutParams).marginEnd = ctx.dp(8)
        }

        val prevBtn = makeIconButton(
            context = ctx,
            icon = IconId.SKIP_PREV,
            sizeDp = 56,
            iconDp = 26,
            tint = UiColors.TEXT_PRIMARY,
            contentDesc = if (isVi) "Bài trước" else "Previous track"
        ) { onPrev() }

        val fabPad = ctx.dp(22)
        playPauseBtn = ImageView(ctx).apply {
            layoutParams = LinearLayout.LayoutParams(ctx.dp(72), ctx.dp(72)).apply {
                marginStart = ctx.dp(14)
                marginEnd = ctx.dp(14)
            }
            scaleType = ImageView.ScaleType.CENTER_INSIDE
            setPadding(fabPad, fabPad, fabPad, fabPad)
            setImageDrawable(ctx.iconDrawable(IconId.PLAY, 28, UiColors.BG_DEEP))
            background = rippleBackground(
                context = ctx,
                fillColor = Color.WHITE,
                strokeColor = 0,
                cornerDp = 999,
                strokePx = 0,
                rippleColor = 0x36FF5A1F
            )
            elevation = ctx.dpF(8f)
            contentDescription = if (isVi) "Phát hoặc tạm dừng" else "Play or pause"
            isClickable = true
            isFocusable = true
            setOnClickListener { onTogglePlayPause() }
        }

        val nextBtn = makeIconButton(
            context = ctx,
            icon = IconId.SKIP_NEXT,
            sizeDp = 56,
            iconDp = 26,
            tint = UiColors.TEXT_PRIMARY,
            contentDesc = if (isVi) "Bài tiếp theo" else "Next track"
        ) { onNext() }

        repeatBtn = makeIconButton(
            context = ctx,
            icon = IconId.REPEAT,
            sizeDp = 48,
            iconDp = 20,
            tint = UiColors.TEXT_SECONDARY,
            contentDesc = if (isVi) "Chế độ lặp" else "Repeat mode"
        ) { onCycleRepeat() }.apply {
            (layoutParams as LinearLayout.LayoutParams).marginStart = ctx.dp(8)
        }

        transportRow.addView(shuffleBtn)
        transportRow.addView(prevBtn)
        transportRow.addView(playPauseBtn)
        transportRow.addView(nextBtn)
        transportRow.addView(repeatBtn)
        root.addView(transportRow)

        setContentView(outerFrame)
        enableDialogEdgeToEdge(root)
        renderPaneTabs()
        bindSnapshot(latestSnapshot)
    }

    override fun onStop() {
        ambientAnimator?.cancel()
        super.onStop()
    }

    private fun applyAmbientGradient(color: Int) {
        if (!::ambientGlowView.isInitialized) return
        val top = blendColors(UiColors.BG_DEEP, color, 0.36f)
        val mid = blendColors(UiColors.BG_DEEP, color, 0.14f)
        ambientGlowView.background = GradientDrawable(
            GradientDrawable.Orientation.TOP_BOTTOM,
            intArrayOf(top, mid, UiColors.BG_DEEP, UiColors.BG_DEEP)
        )
    }

    private fun animateAmbientGlow(targetColor: Int) {
        ambientAnimator?.cancel()
        if (ImageLoader.lowSpecMode || !context.areAnimationsEnabled() || currentGlowColor == targetColor) {
            currentGlowColor = targetColor
            applyAmbientGradient(targetColor)
            return
        }
        val start = currentGlowColor
        ambientAnimator = ValueAnimator.ofFloat(0f, 1f).apply {
            duration = 350L
            addUpdateListener { anim ->
                val blended = blendColors(start, targetColor, anim.animatedFraction)
                currentGlowColor = blended
                applyAmbientGradient(blended)
            }
            start()
        }
    }

    private fun renderPaneTabs() {
        if (!::paneCapsule.isInitialized) return
        val ctx = context
        val str = StringsI18n.of(isVietnameseProvider())
        paneCapsule.removeAllViews()
        val labels = listOf(str.nowPlayingCover, str.nowPlayingLyrics, str.nowPlayingUpNext)
        labels.forEachIndexed { index, label ->
            val selected = paneMode == index
            val seg = TextView(ctx).apply {
                text = label
                typeface = if (selected) UiFonts.bold else UiFonts.medium
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 12.5f)
                setTextColor(if (selected) UiColors.TEXT_PRIMARY else UiColors.TEXT_SECONDARY)
                gravity = Gravity.CENTER
                minimumHeight = ctx.dp(36)
                background = if (selected) {
                    rippleBackground(ctx, UiColors.BG_CARD_ELEVATED, UiColors.STROKE_STRONG, 999, 1)
                } else {
                    borderlessRipple(ctx, cornerDp = 999)
                }
                layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
                isSelected = selected
                isClickable = true
                isFocusable = true
                setOnClickListener {
                    paneMode = index
                    renderPaneTabs()
                }
            }
            paneCapsule.addView(seg)
        }
        coverPane.visibility = if (paneMode == 0) View.VISIBLE else View.GONE
        lyricsPane.visibility = if (paneMode == 1) View.VISIBLE else View.GONE
        queuePane.visibility = if (paneMode == 2) View.VISIBLE else View.GONE
        scrolledLyricIndex = -1
    }

    fun bindSnapshot(snap: PlaybackSnapshot) {
        val previous = latestSnapshot
        latestSnapshot = snap
        if (!::titleTv.isInitialized) return
        val isVi = isVietnameseProvider()
        val track = snap.currentTrack ?: return
        val offlineIds = pinnedIdsProvider()
        val pinned = offlineIds.contains(track.id)
        queueAdapter.submit(snap.queue, track.id, offlineIds)
        updatePlaybackProgress(snap)

        if (controlsPinned != pinned || controlsInVietnamese != isVi ||
            previous.currentTrack != track || previous.qualityBadge != snap.qualityBadge || previous.lastError != snap.lastError ||
            previous.isBuffering != snap.isBuffering || previous.isPlaying != snap.isPlaying ||
            previous.shuffle != snap.shuffle || previous.repeatMode != snap.repeatMode ||
            previous.sleepEndOfTrack != snap.sleepEndOfTrack ||
            (previous.sleepRemainingSecs == null) != (snap.sleepRemainingSecs == null)
        ) {
            controlsPinned = pinned
            controlsInVietnamese = isVi
            updateControls(snap, track, pinned, isVi)
        }

        if (lastLoadedTrackId != track.id) {
            lastLoadedTrackId = track.id
            val artUrl = track.hdArtworkUrl() ?: track.artworkUrl
            ImageLoader.loadInto(hdCoverView, artUrl, 500, R.drawable.app_logo) { dominantColor ->
                if (isShowing && lastLoadedTrackId == track.id) {
                    animateAmbientGlow(dominantColor)
                }
            }
            scrolledLyricIndex = -1
            loadWaveformAndLyrics(track)
        }
    }

    private fun updateControls(snap: PlaybackSnapshot, track: TrackModel, pinned: Boolean, isVi: Boolean) {
        val ctx = context

        titleTv.text = track.title
        artistTv.text = if (snap.lastError == "No verified full ad-free recording" && track.catalogSource != null)
            if (isVi) "Tìm thấy trên ${track.catalogSource}. Chưa tìm được bản đầy đủ không quảng cáo trên Audius hoặc Wikimedia Commons."
            else "Found on ${track.catalogSource}. No full ad-free copy found on Audius or Wikimedia Commons."
        else snap.lastError ?: track.artist
        val scActions = if (track.catalogSource == null) View.VISIBLE else View.GONE
        likeActionBox.visibility = scActions
        pinActionBox.visibility = scActions
        playlistAction.visibility = scActions
        qualityBadgeTv.text = when {
            snap.lastError != null -> if (isVi) "Chưa phát được" else "Unavailable"
            snap.isBuffering -> if (isVi) "ĐANG TẢI…" else "BUFFERING…"
            snap.qualityBadge.isNotEmpty() -> snap.qualityBadge
            pinned -> "OFFLINE"
            else -> "STREAMING"
        }

        val sleepActive = snap.sleepEndOfTrack || snap.sleepRemainingSecs != null
        sleepBadgePill.visibility = if (sleepActive) View.VISIBLE else View.GONE

        // Like action pill state
        likeActionIcon.setImageDrawable(
            ctx.iconDrawable(
                if (track.liked) IconId.HEART_FILLED else IconId.HEART_OUTLINE,
                17,
                if (track.liked) UiColors.ACCENT_ORANGE else UiColors.TEXT_PRIMARY
            )
        )
        likeActionTv.text = if (track.liked) (if (isVi) "Đã thích" else "Liked") else (if (isVi) "Thích" else "Like")
        likeActionTv.setTextColor(if (track.liked) UiColors.ACCENT_ORANGE else UiColors.TEXT_PRIMARY)
        likeActionBox.background = if (track.liked) {
            rippleBackground(ctx, UiColors.ACCENT_ORANGE_SOFT, UiColors.STROKE_ACTIVE, 14)
        } else {
            rippleBackground(ctx, UiColors.BG_SURFACE, UiColors.STROKE_SUBTLE, 14)
        }
        likeActionBox.isSelected = track.liked

        // Offline pin action pill state
        pinActionIcon.setImageDrawable(
            ctx.iconDrawable(
                if (pinned) IconId.CHECK else IconId.DOWNLOAD,
                17,
                if (pinned) UiColors.ACCENT_EMERALD else UiColors.TEXT_PRIMARY
            )
        )
        pinActionTv.text = if (pinned) (if (isVi) "Đã tải" else "Saved") else (if (isVi) "Tải về" else "Offline")
        pinActionTv.setTextColor(if (pinned) UiColors.ACCENT_EMERALD else UiColors.TEXT_PRIMARY)
        pinActionBox.background = if (pinned) {
            rippleBackground(ctx, UiColors.ACCENT_EMERALD_SOFT, 0x5510B981, 14)
        } else {
            rippleBackground(ctx, UiColors.BG_SURFACE, UiColors.STROKE_SUBTLE, 14)
        }
        pinActionBox.isSelected = pinned

        // Sleep timer action pill state
        sleepActionIcon.setImageDrawable(
            ctx.iconDrawable(
                IconId.MOON,
                17,
                if (sleepActive) UiColors.ACCENT_SKY else UiColors.TEXT_PRIMARY
            )
        )
        sleepActionTv.setTextColor(if (sleepActive) UiColors.ACCENT_SKY else UiColors.TEXT_PRIMARY)
        sleepActionBox.background = if (sleepActive) {
            rippleBackground(ctx, UiColors.ACCENT_SKY_SOFT, 0x5560A5FA, 14)
        } else {
            rippleBackground(ctx, UiColors.BG_SURFACE, UiColors.STROKE_SUBTLE, 14)
        }
        sleepActionBox.isSelected = sleepActive

        // Transport state
        playPauseBtn.setImageDrawable(
            ctx.iconDrawable(if (snap.isPlaying) IconId.PAUSE else IconId.PLAY, 28, UiColors.BG_DEEP)
        )

        shuffleBtn.setImageDrawable(
            ctx.iconDrawable(
                IconId.SHUFFLE,
                20,
                if (snap.shuffle) UiColors.ACCENT_ORANGE else UiColors.TEXT_SECONDARY
            )
        )
        shuffleBtn.background = if (snap.shuffle) {
            rippleBackground(ctx, UiColors.ACCENT_ORANGE_SOFT, UiColors.STROKE_ACTIVE, 999)
        } else {
            borderlessRipple(ctx, cornerDp = 999)
        }
        shuffleBtn.isSelected = snap.shuffle

        val repActive = snap.repeatMode != PlaybackSnapshot.REPEAT_OFF
        val repIcon = if (snap.repeatMode == PlaybackSnapshot.REPEAT_ONE) IconId.REPEAT_ONE else IconId.REPEAT
        repeatBtn.setImageDrawable(
            ctx.iconDrawable(
                repIcon,
                20,
                if (repActive) UiColors.ACCENT_ORANGE else UiColors.TEXT_SECONDARY
            )
        )
        repeatBtn.background = if (repActive) {
            rippleBackground(ctx, UiColors.ACCENT_ORANGE_SOFT, UiColors.STROKE_ACTIVE, 999)
        } else {
            borderlessRipple(ctx, cornerDp = 999)
        }
        repeatBtn.isSelected = repActive
    }

    private fun updatePlaybackProgress(snap: PlaybackSnapshot) {
        if (!waveformView.isScrubbing) {
            val position = StringsI18n.formatDuration(snap.positionMs)
            if (posTv.text != position) posTv.text = position
            val frac = if (snap.durationMs > 0L) {
                (snap.positionMs.toFloat() / snap.durationMs.toFloat()).coerceIn(0f, 1f)
            } else 0f
            waveformView.setProgressFraction(frac)
        }
        val duration = StringsI18n.formatDuration(snap.durationMs)
        if (durTv.text != duration) durTv.text = duration
        val sleepLabel = if (snap.sleepEndOfTrack) "EOT"
            else snap.sleepRemainingSecs?.let { StringsI18n.formatDuration(it * 1000L) }
        if (sleepLabel != null && sleepBadgeTv.text != sleepLabel) sleepBadgeTv.text = sleepLabel

        if (paneMode == 1) {
            val activeLyricIdx = lyricsAdapter.updatePlaybackPosition(snap.positionMs / 1000.0)
            if (activeLyricIdx != scrolledLyricIndex && activeLyricIdx >= 0) {
                (lyricsRv.layoutManager as? LinearLayoutManager)?.scrollToPositionWithOffset(
                    activeLyricIdx,
                    lyricsRv.height / 3
                )
            }
            scrolledLyricIndex = activeLyricIdx
        }
    }

    private fun loadWaveformAndLyrics(track: TrackModel) {
        val isVi = isVietnameseProvider()
        val str = StringsI18n.of(isVi)
        waveformView.setWaveformBars(null)
        lyricsEmptyBox.visibility = View.VISIBLE
        lyricsStatusTv.text = str.lyricsLoading
        lyricsHintTv.visibility = View.GONE
        lyricsAdapter.submitPlain(emptyList())

        if (track.catalogSource == null) scope.launch {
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
                        lyricsEmptyBox.visibility = View.GONE
                        lyricsHintTv.visibility = View.VISIBLE
                        lyricsHintTv.text = str.lyricsTapHint
                        lyricsAdapter.submitSynced(lrc.syncedLines)
                    }
                    "plain" -> {
                        lyricsEmptyBox.visibility = View.GONE
                        lyricsHintTv.visibility = View.GONE
                        lyricsAdapter.submitPlain(lrc.plainLines)
                    }
                    "instrumental" -> {
                        lyricsEmptyBox.visibility = View.VISIBLE
                        lyricsStatusTv.text = if (isVi) "Bản nhạc không lời (Instrumental)" else "Instrumental track"
                    }
                    else -> {
                        lyricsEmptyBox.visibility = View.VISIBLE
                        lyricsStatusTv.text = str.lyricsEmpty
                    }
                }
            } catch (_: Throwable) {
                if (lastLoadedTrackId == track.id) {
                    lyricsEmptyBox.visibility = View.VISIBLE
                    lyricsStatusTv.text = str.lyricsEmpty
                }
            }
        }
    }
}
