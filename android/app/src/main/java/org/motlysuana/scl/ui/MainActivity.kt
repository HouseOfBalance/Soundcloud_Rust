package org.motlysuana.scl.ui

import android.Manifest
import android.content.ClipboardManager
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.ServiceConnection
import android.content.pm.PackageManager
import android.content.res.ColorStateList
import android.graphics.Color
import android.graphics.drawable.ClipDrawable
import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.InsetDrawable
import android.graphics.drawable.LayerDrawable
import android.graphics.drawable.RippleDrawable
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.IBinder
import android.text.Editable
import android.text.InputType
import android.text.TextUtils
import android.text.TextWatcher
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputMethodManager
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.HorizontalScrollView
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.ProgressBar
import android.widget.ScrollView
import android.widget.TextView
import android.widget.Toast
import androidx.appcompat.app.AppCompatActivity
import androidx.core.app.ActivityCompat
import androidx.core.content.ContextCompat
import androidx.recyclerview.widget.LinearLayoutManager
import androidx.recyclerview.widget.RecyclerView
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collect
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import org.json.JSONObject
import org.motlysuana.scl.R
import org.motlysuana.scl.core.ChartGenreModel
import org.motlysuana.scl.core.ConfigModel
import org.motlysuana.scl.core.HistoryEntryModel
import org.motlysuana.scl.core.ImageLoader
import org.motlysuana.scl.core.MotlyCore
import org.motlysuana.scl.core.OAuthPollResult
import org.motlysuana.scl.core.OAuthStartData
import org.motlysuana.scl.core.PinnedEntryModel
import org.motlysuana.scl.core.PlaylistModel
import org.motlysuana.scl.core.ResolvedUrlResult
import org.motlysuana.scl.core.SessionRestoreModel
import org.motlysuana.scl.core.StorageStatsModel
import org.motlysuana.scl.core.StringsI18n
import org.motlysuana.scl.core.TasteSummaryModel
import org.motlysuana.scl.core.TrackModel
import org.motlysuana.scl.core.UserModel
import org.motlysuana.scl.core.UserProfileModel
import org.motlysuana.scl.playback.MediaPlaybackService
import org.motlysuana.scl.playback.PlaybackSnapshot

class MainActivity : AppCompatActivity() {

    private data class NavTabHolder(
        val root: LinearLayout,
        val pill: FrameLayout,
        val iconView: ImageView,
        val labelView: TextView,
        val iconId: IconId
    )

    private val uiScope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

    private var playbackService: MediaPlaybackService? = null
    private var playbackUiJob: Job? = null
    private var playbackUiVisible = false
    private var historyNeedsRefresh = false
    private var serviceBound = false
    private var pendingSessionRestore: SessionRestoreModel? = null
    private var nowPlayingDialog: NowPlayingDialog? = null

    // Core app state
    private var config: ConfigModel = ConfigModel()
    private var user: UserModel? = null
    private var tasteSummary: TasteSummaryModel = TasteSummaryModel()
    private var chartGenres: List<ChartGenreModel> = emptyList()
    private var adblockBlocked: Long = 0L

    private var currentTab = 0 // 0=Home, 1=Search, 2=Library, 3=Offline, 4=Settings

    // Home state
    private var homeSection = 0 // 0=Charts, 1=Stream, 2=Import
    private var chartKind = "trending"
    private var chartGenre = 0
    private var homeTracks: List<TrackModel> = emptyList()
    private var homeNextHref: String? = null
    private var homeLoading = false
    private var importedPlaylists: List<PlaylistModel> = emptyList()

    // Search state
    private var searchQuery = ""
    private var searchSource = "yt_music"
    private var searchMode = 0 // 0=Tracks, 1=Playlists, 2=Artists
    private var searchTracksList: List<TrackModel> = emptyList()
    private var searchPlaylistsList: List<PlaylistModel> = emptyList()
    private var searchUsersList: List<UserProfileModel> = emptyList()
    private var searchHasMore = false
    private var searchLoading = false
    private var searchJob: Job? = null
    private var searchNeedsRender = true

    // Library state
    private var librarySubTab = 0 // 0=Likes, 1=Playlists
    private var likesList: List<TrackModel> = emptyList()
    private var likesNextHref: String? = null
    private var likesFilter = ""
    private var playlistsList: List<PlaylistModel> = emptyList()

    // Offline & History state
    private var offlineSubTab = 0 // 0=Offline Pinned, 1=History
    private var offlineEntries: List<PinnedEntryModel> = emptyList()
    private var offlineBytes: Long = 0L
    private var historyEntries: List<HistoryEntryModel> = emptyList()
    private var storageStats: StorageStatsModel? = null
    private var offlinePollJob: Job? = null

    // OAuth pending browser sign-in
    private var pendingOAuth: OAuthStartData? = null
    private var oauthPollJob: Job? = null

    // Top-level Shell Views
    private lateinit var headerShieldPill: LinearLayout
    private lateinit var headerShieldCountTv: TextView
    private lateinit var headerAccountPill: LinearLayout
    private lateinit var headerAccountAvatar: ImageView
    private lateinit var headerAccountIcon: ImageView
    private lateinit var headerAccountNameTv: TextView
    private var lastLoadedAvatarUrl: String? = null

    private lateinit var tabContainer: FrameLayout
    private lateinit var miniPlayerCard: LinearLayout
    private lateinit var miniCover: ImageView
    private lateinit var miniTitle: TextView
    private lateinit var miniSub: TextView
    private lateinit var miniPlayBtn: ImageView
    private lateinit var miniNextBtn: ImageView
    private lateinit var miniProgress: ProgressBar
    private var lastMiniTrackId: Long = 0L
    private var lastMiniPlayingState: Boolean? = null

    private val navTabs = ArrayList<NavTabHolder>(5)

    // Tab root containers
    private lateinit var homeRoot: LinearLayout
    private lateinit var searchRoot: LinearLayout
    private lateinit var libraryRoot: LinearLayout
    private lateinit var offlineRoot: LinearLayout
    private lateinit var settingsScroll: ScrollView
    private lateinit var settingsRoot: LinearLayout

    // Adapters
    private lateinit var homeTrackAdapter: TrackListAdapter
    private lateinit var homeImportedAdapter: PlaylistListAdapter
    private lateinit var searchTrackAdapter: TrackListAdapter
    private lateinit var searchPlaylistAdapter: PlaylistListAdapter
    private lateinit var searchArtistAdapter: ArtistListAdapter
    private lateinit var likesAdapter: TrackListAdapter
    private lateinit var playlistsAdapter: PlaylistListAdapter
    private lateinit var offlineTrackAdapter: TrackListAdapter
    private lateinit var historyTrackAdapter: TrackListAdapter

    private val isVi: Boolean get() = config.isVietnamese
    private var pinnedIds: Set<Long> = emptySet()

    private val serviceConnection = object : ServiceConnection {
        override fun onServiceConnected(name: ComponentName?, binder: IBinder?) {
            val svc = (binder as? MediaPlaybackService.LocalBinder)?.service ?: return
            playbackService = svc
            serviceBound = true
            svc.applyConfig(config)
            svc.onHistoryUpdated = {
                if (playbackUiVisible) refreshHistoryAndStatsQuietly()
                else historyNeedsRefresh = true
            }
            pendingSessionRestore?.let { sess ->
                pendingSessionRestore = null
                svc.restoreSessionQuietly(
                    sess.queue,
                    sess.queueIndex,
                    sess.positionSecs,
                    sess.shuffle,
                    sess.repeat
                )
            }
            collectPlaybackUi()
        }

        override fun onServiceDisconnected(name: ComponentName?) {
            playbackUiJob?.cancel()
            serviceBound = false
            playbackService = null
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        MotlyCore.attach(applicationContext)
        requestNotificationPermissionIfNeeded()

        setupAdapters()
        buildRootHierarchy()
        bindService(
            Intent(this, MediaPlaybackService::class.java),
            serviceConnection,
            Context.BIND_AUTO_CREATE
        )
        runInitialBootstrap()
    }

    override fun onStart() {
        super.onStart()
        playbackUiVisible = true
        collectPlaybackUi()
        if (historyNeedsRefresh) {
            historyNeedsRefresh = false
            refreshHistoryAndStatsQuietly()
        }
    }

    override fun onStop() {
        playbackUiVisible = false
        playbackUiJob?.cancel()
        playbackUiJob = null
        tabContainer.getChildAt(currentTab)?.resetGlassReveal()
        super.onStop()
    }

    private fun collectPlaybackUi() {
        playbackUiJob?.cancel()
        val service = playbackService ?: return
        if (playbackUiVisible) {
            playbackUiJob = uiScope.launch { service.state.collect { onPlaybackSnapshotChanged(it) } }
        }
    }

    override fun onResume() {
        super.onResume()
        if (pendingOAuth != null) {
            checkPendingOAuthOnce(showPendingToast = false)
        }
        if (currentTab == 3 || currentTab == 4) refreshStorageStatsQuietly()
    }

    override fun onTrimMemory(level: Int) {
        super.onTrimMemory(level)
        ImageLoader.onTrimMemory(level)
    }

    override fun onDestroy() {
        playbackService?.onHistoryUpdated = null
        nowPlayingDialog?.dismiss()
        nowPlayingDialog = null
        if (serviceBound) {
            try {
                unbindService(serviceConnection)
            } catch (_: Throwable) {
            }
            serviceBound = false
        }
        uiScope.cancel()
        super.onDestroy()
    }

    private fun requestNotificationPermissionIfNeeded() {
        if (Build.VERSION.SDK_INT >= 33) {
            if (ContextCompat.checkSelfPermission(this, Manifest.permission.POST_NOTIFICATIONS) !=
                PackageManager.PERMISSION_GRANTED
            ) {
                ActivityCompat.requestPermissions(
                    this,
                    arrayOf(Manifest.permission.POST_NOTIFICATIONS),
                    901
                )
            }
        }
    }

    private fun setupAdapters() {
        homeTrackAdapter = TrackListAdapter(
            onTrackClick = { _, pos ->
                playTrackBatch(homeTracks, pos, singleSmartRadio = false)
            },
            onMoreClick = { tr, _ -> openTrackMenu(tr) }
        )
        homeImportedAdapter = PlaylistListAdapter(
            onPlaylistClick = { pl -> openPlaylistDetail(pl) },
            onPlaylistLongOrMenu = { pl -> deletePlaylistWithConfirm(pl) }
        )

        searchTrackAdapter = TrackListAdapter(
            onTrackClick = { tr, _ ->
                playTrackBatch(listOf(tr), 0, singleSmartRadio = true)
            },
            onMoreClick = { tr, _ -> openTrackMenu(tr) }
        )
        searchPlaylistAdapter = PlaylistListAdapter(
            onPlaylistClick = { pl -> openPlaylistDetail(pl) }
        )
        searchArtistAdapter = ArtistListAdapter(
            onArtistClick = { u -> openArtistSheet(u.id) }
        )

        likesAdapter = TrackListAdapter(
            onTrackClick = { _, pos ->
                val list = filteredLikes()
                playTrackBatch(list, pos, singleSmartRadio = false)
            },
            onMoreClick = { tr, _ -> openTrackMenu(tr) }
        )
        playlistsAdapter = PlaylistListAdapter(
            onPlaylistClick = { pl -> openPlaylistDetail(pl) },
            onPlaylistLongOrMenu = { pl -> deletePlaylistWithConfirm(pl) }
        )

        offlineTrackAdapter = TrackListAdapter(
            onTrackClick = { _, pos ->
                val list = offlineEntries.map { it.track }
                playTrackBatch(list, pos, singleSmartRadio = false)
            },
            onMoreClick = { tr, _ -> openTrackMenu(tr) }
        )
        historyTrackAdapter = TrackListAdapter(
            onTrackClick = { _, pos ->
                val list = historyEntries.map { it.track }
                playTrackBatch(list, pos, singleSmartRadio = false)
            },
            onMoreClick = { tr, _ -> openTrackMenu(tr) }
        )
    }

    private fun makeMiniPlayCircleRipple(): RippleDrawable {
        val circle = GradientDrawable().apply {
            shape = GradientDrawable.OVAL
            setColor(Color.WHITE)
        }
        val insetContent = InsetDrawable(circle, dp(5))
        val mask = InsetDrawable(
            GradientDrawable().apply {
                shape = GradientDrawable.OVAL
                setColor(Color.WHITE)
            },
            dp(3)
        )
        return RippleDrawable(ColorStateList.valueOf(0x36FF5A1F), insetContent, mask)
    }

    private fun makeSleekMiniProgressDrawable(accentColor: Int = UiColors.ACCENT_ORANGE): LayerDrawable {
        val track = GradientDrawable().apply {
            shape = GradientDrawable.RECTANGLE
            cornerRadius = dpF(4f)
            setColor(0x22FFFFFF)
        }
        val fill = GradientDrawable().apply {
            shape = GradientDrawable.RECTANGLE
            cornerRadius = dpF(4f)
            setColor(accentColor)
        }
        val clip = ClipDrawable(fill, Gravity.START, ClipDrawable.HORIZONTAL)
        return LayerDrawable(arrayOf(track, clip)).apply {
            setId(0, android.R.id.background)
            setId(1, android.R.id.progress)
        }
    }

    private fun applyMiniPlayerTint(accentColor: Int) {
        val fill = blendColors(UiColors.BG_CARD_ELEVATED, accentColor, 0.16f)
        val stroke = blendColors(0x36FFFFFF, withAlpha(accentColor, 0x99), 0.32f)
        miniPlayerCard.background = rippleBackground(
            context = this,
            fillColor = fill,
            strokeColor = stroke,
            cornerDp = 16,
            strokePx = 1,
            rippleColor = 0x26FFFFFF,
            topColor = blendColors(fill, Color.WHITE, 0.06f)
        )
    }

    private fun buildRootHierarchy() {
        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setBackgroundColor(UiColors.BG_DEEP)
            layoutParams = ViewGroup.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT
            )
        }

        // 1. Flagship Top App Header
        val topHeader = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(16), dp(10), dp(16), dp(10))
            setBackgroundColor(UiColors.BG_DEEP)
        }
        val logo = ImageView(this).apply {
            setImageResource(R.drawable.app_logo)
            layoutParams = LinearLayout.LayoutParams(dp(28), dp(28))
            scaleType = ImageView.ScaleType.FIT_CENTER
            clipRoundedCorners(8)
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        }
        val brandTv = TextView(this).apply {
            text = "MotlySCL"
            typeface = UiFonts.bold
            letterSpacing = -0.02f
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 20f)
            setTextColor(UiColors.TEXT_PRIMARY)
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f).apply {
                marginStart = dp(10)
            }
        }

        headerShieldPill = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            minimumHeight = dp(34)
            setPadding(dp(10), dp(5), dp(10), dp(5))
            background = rippleBackground(this@MainActivity, UiColors.ACCENT_EMERALD_SOFT, 0x3810B981, 999, 1)
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            ).apply { marginEnd = dp(8) }
            isClickable = true
            isFocusable = true
            setOnClickListener { switchTab(4) }
        }
        headerShieldPill.addView(ImageView(this).apply {
            layoutParams = LinearLayout.LayoutParams(dp(14), dp(14)).apply {
                marginEnd = dp(5)
            }
            setImageDrawable(iconDrawable(IconId.SHIELD, 14, UiColors.ACCENT_EMERALD))
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        })
        headerShieldCountTv = TextView(this).apply {
            text = "0"
            typeface = UiFonts.bold
            tabularNums()
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 11.5f)
            setTextColor(UiColors.ACCENT_EMERALD)
        }
        headerShieldPill.addView(headerShieldCountTv)

        headerAccountPill = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            minimumHeight = dp(34)
            setPadding(dp(8), dp(4), dp(12), dp(4))
            background = rippleBackground(this@MainActivity, UiColors.BG_SURFACE, UiColors.STROKE_SUBTLE, 999, 1)
            isClickable = true
            isFocusable = true
            setOnClickListener { switchTab(4) }
        }
        headerAccountAvatar = ImageView(this).apply {
            layoutParams = LinearLayout.LayoutParams(dp(22), dp(22)).apply {
                marginEnd = dp(7)
            }
            scaleType = ImageView.ScaleType.CENTER_CROP
            clipRoundedCorners(11)
            visibility = View.GONE
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        }
        headerAccountIcon = ImageView(this).apply {
            layoutParams = LinearLayout.LayoutParams(dp(15), dp(15)).apply {
                marginStart = dp(2)
                marginEnd = dp(6)
            }
            setImageDrawable(iconDrawable(IconId.USER, 15, UiColors.ACCENT_ORANGE))
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        }
        headerAccountNameTv = TextView(this).apply {
            text = "Sign In"
            typeface = UiFonts.medium
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
            setTextColor(UiColors.TEXT_PRIMARY)
            maxWidth = dp(112)
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
        }
        headerAccountPill.addView(headerAccountAvatar)
        headerAccountPill.addView(headerAccountIcon)
        headerAccountPill.addView(headerAccountNameTv)

        topHeader.addView(logo)
        topHeader.addView(brandTv)
        topHeader.addView(headerShieldPill)
        topHeader.addView(headerAccountPill)
        root.addView(topHeader)

        // 2. Center Stage FrameLayout (Tab Pages + Floating Glass Mini-Player Dock)
        val centerStage = FrameLayout(this).apply {
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                0,
                1f
            )
        }

        tabContainer = FrameLayout(this).apply {
            layoutParams = FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT
            )
        }
        homeRoot = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            layoutParams = FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT
            )
        }
        searchRoot = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            visibility = View.GONE
            layoutParams = FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT
            )
        }
        libraryRoot = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            visibility = View.GONE
            layoutParams = FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT
            )
        }
        offlineRoot = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            visibility = View.GONE
            layoutParams = FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT
            )
        }
        settingsRoot = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(14), dp(6), dp(14), dp(96))
        }
        settingsScroll = ScrollView(this).apply {
            visibility = View.GONE
            isVerticalScrollBarEnabled = false
            clipToPadding = false
            layoutParams = FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT
            )
            addView(settingsRoot)
        }

        tabContainer.addView(homeRoot)
        tabContainer.addView(searchRoot)
        tabContainer.addView(libraryRoot)
        tabContainer.addView(offlineRoot)
        tabContainer.addView(settingsScroll)
        centerStage.addView(tabContainer)

        // 3. Floating Glass Mini-Player Dock
        miniPlayerCard = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            visibility = View.GONE
            elevation = dpF(10f)
            layoutParams = FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT,
                Gravity.BOTTOM
            ).apply {
                marginStart = dp(10)
                marginEnd = dp(10)
                bottomMargin = dp(8)
            }
            isClickable = true
            isFocusable = true
            setOnClickListener { openNowPlayingDialog() }
        }
        applyMiniPlayerTint(UiColors.ACCENT_ORANGE)

        val miniRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(10), dp(6), dp(4), dp(4))
        }
        miniCover = ImageView(this).apply {
            layoutParams = LinearLayout.LayoutParams(dp(44), dp(44))
            scaleType = ImageView.ScaleType.CENTER_CROP
            setBackgroundColor(UiColors.BG_CARD)
            clipRoundedCorners(10)
            foreground = glassCardBackground(this@MainActivity, Color.TRANSPARENT, 0x20FFFFFF, 10, 1)
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        }
        val miniTextCol = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f).apply {
                marginStart = dp(11)
                marginEnd = dp(4)
            }
        }
        miniTitle = TextView(this).apply {
            typeface = UiFonts.medium
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
            setTextColor(UiColors.TEXT_PRIMARY)
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
        }
        miniSub = TextView(this).apply {
            typeface = UiFonts.regular
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
            setTextColor(UiColors.TEXT_SECONDARY)
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
            setPadding(0, dp(1), 0, 0)
        }
        miniTextCol.addView(miniTitle)
        miniTextCol.addView(miniSub)

        val miniPlayPad = dp(15)
        miniPlayBtn = ImageView(this).apply {
            layoutParams = LinearLayout.LayoutParams(dp(48), dp(48))
            scaleType = ImageView.ScaleType.CENTER_INSIDE
            setPadding(miniPlayPad, miniPlayPad, miniPlayPad, miniPlayPad)
            setImageDrawable(iconDrawable(IconId.PLAY, 18, UiColors.BG_DEEP))
            background = makeMiniPlayCircleRipple()
            contentDescription = "Play or pause"
            isClickable = true
            isFocusable = true
            setOnClickListener { playbackService?.togglePlayPause() }
        }
        miniNextBtn = makeIconButton(
            context = this,
            icon = IconId.SKIP_NEXT,
            sizeDp = 48,
            iconDp = 20,
            tint = UiColors.TEXT_PRIMARY,
            contentDesc = "Next track"
        ) {
            playbackService?.skipToNext(userInitiated = true)
        }

        miniRow.addView(miniCover)
        miniRow.addView(miniTextCol)
        miniRow.addView(miniPlayBtn)
        miniRow.addView(miniNextBtn)

        miniProgress = ProgressBar(this, null, android.R.attr.progressBarStyleHorizontal).apply {
            max = 1000
            progress = 0
            progressDrawable = makeSleekMiniProgressDrawable(UiColors.ACCENT_ORANGE)
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                (dpF(2.5f) + 0.5f).toInt().coerceAtLeast(2)
            ).apply {
                marginStart = dp(12)
                marginEnd = dp(12)
                bottomMargin = dp(4)
            }
        }
        miniPlayerCard.addView(miniRow)
        miniPlayerCard.addView(miniProgress)
        centerStage.addView(miniPlayerCard)
        root.addView(centerStage)

        // 4. Material-3 Pill Bottom Navigation Bar
        root.addView(View(this).apply {
            layoutParams = LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 1)
            setBackgroundColor(UiColors.STROKE_SUBTLE)
        })

        val bottomNav = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setBackgroundColor(UiColors.BG_ELEVATED)
            setPadding(dp(6), dp(6), dp(6), dp(6))
        }
        val tabIcons = listOf(
            IconId.HOME,
            IconId.SEARCH,
            IconId.LIBRARY,
            IconId.OFFLINE,
            IconId.SETTINGS
        )
        navTabs.clear()
        for (i in 0 until 5) {
            val pill = FrameLayout(this).apply {
                layoutParams = LinearLayout.LayoutParams(dp(56), dp(28))
            }
            val iv = ImageView(this).apply {
                layoutParams = FrameLayout.LayoutParams(dp(20), dp(20), Gravity.CENTER)
                setImageDrawable(iconDrawable(tabIcons[i], 20, UiColors.TEXT_SECONDARY))
                importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
            }
            pill.addView(iv)

            val lbl = TextView(this).apply {
                typeface = UiFonts.medium
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 11f)
                setTextColor(UiColors.TEXT_MUTED)
                gravity = Gravity.CENTER
                maxLines = 1
                ellipsize = TextUtils.TruncateAt.END
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply { topMargin = dp(2) }
            }

            val tabRoot = LinearLayout(this).apply {
                orientation = LinearLayout.VERTICAL
                gravity = Gravity.CENTER
                minimumHeight = dp(58)
                setPadding(dp(2), dp(4), dp(2), dp(4))
                background = borderlessRipple(this@MainActivity, cornerDp = 16)
                layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
                isClickable = true
                isFocusable = true
                addView(pill)
                addView(lbl)
                setOnClickListener { switchTab(i) }
            }
            navTabs.add(NavTabHolder(tabRoot, pill, iv, lbl, tabIcons[i]))
            bottomNav.addView(tabRoot)
        }
        root.addView(bottomNav)

        setContentView(root)
        enableDarkEdgeToEdge(topHeader, bottomNav)
        renderAllTabs()
    }

    private fun attachPaginationScrollListener(rv: RecyclerView, onNearEnd: () -> Unit) {
        rv.addOnScrollListener(object : RecyclerView.OnScrollListener() {
            override fun onScrolled(recyclerView: RecyclerView, dx: Int, dy: Int) {
                if (dy <= 0) return
                val lm = recyclerView.layoutManager as? LinearLayoutManager ?: return
                val total = lm.itemCount
                val lastVisible = lm.findLastVisibleItemPosition()
                if (total > 0 && lastVisible >= total - 4) {
                    onNearEnd()
                }
            }
        })
    }

    private fun buildEmptyStateView(
        icon: IconId,
        title: String,
        subtitle: String? = null,
        ctaLabel: String? = null,
        ctaIcon: IconId? = null,
        onCta: (() -> Unit)? = null
    ): LinearLayout = LinearLayout(this).apply {
        orientation = LinearLayout.VERTICAL
        gravity = Gravity.CENTER
        setPadding(dp(28), dp(36), dp(28), dp(96))
        layoutParams = LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f)

        val circle = FrameLayout(this@MainActivity).apply {
            layoutParams = LinearLayout.LayoutParams(dp(64), dp(64)).apply {
                bottomMargin = dp(16)
            }
            background = glassCardBackground(this@MainActivity, UiColors.BG_CARD, UiColors.STROKE_SUBTLE, 999)
            addView(ImageView(this@MainActivity).apply {
                layoutParams = FrameLayout.LayoutParams(dp(28), dp(28), Gravity.CENTER)
                setImageDrawable(iconDrawable(icon, 28, UiColors.ACCENT_ORANGE))
                importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
            })
        }
        addView(circle)

        addView(TextView(this@MainActivity).apply {
            text = title
            typeface = UiFonts.bold
            setTextColor(UiColors.TEXT_PRIMARY)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 16.5f)
            gravity = Gravity.CENTER
        })

        if (!subtitle.isNullOrBlank()) {
            addView(TextView(this@MainActivity).apply {
                text = subtitle
                typeface = UiFonts.regular
                setTextColor(UiColors.TEXT_SECONDARY)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f)
                gravity = Gravity.CENTER
                setLineSpacing(0f, 1.15f)
                setPadding(0, dp(6), 0, if (ctaLabel != null) dp(16) else 0)
            })
        }

        if (ctaLabel != null && onCta != null) {
            addView(makePrimaryButton(this@MainActivity, ctaLabel, leadingIcon = ctaIcon) {
                onCta()
            })
        }
    }

    private fun switchTab(idx: Int) {
        val previousTab = currentTab
        currentTab = idx.coerceIn(0, 4)
        if (previousTab != currentTab) tabContainer.getChildAt(previousTab)?.resetGlassReveal()
        homeRoot.visibility = if (currentTab == 0) View.VISIBLE else View.GONE
        searchRoot.visibility = if (currentTab == 1) View.VISIBLE else View.GONE
        if (currentTab == 1 && searchNeedsRender) renderSearchTab()
        libraryRoot.visibility = if (currentTab == 2) View.VISIBLE else View.GONE
        offlineRoot.visibility = if (currentTab == 3) View.VISIBLE else View.GONE
        settingsScroll.visibility = if (currentTab == 4) View.VISIBLE else View.GONE
        updateNavVisuals()
        if (previousTab != currentTab) tabContainer.getChildAt(currentTab)?.revealGlassSurface()

        if (currentTab == 2 && user != null && likesList.isEmpty() && playlistsList.isEmpty()) {
            syncLibraryFromCloud(quiet = true)
        } else if (currentTab == 3 || currentTab == 4) {
            refreshStorageStatsQuietly()
        }
    }

    private fun updateNavVisuals() {
        val str = StringsI18n.of(isVi)
        val labels = listOf(str.tabHome, str.tabSearch, str.tabLibrary, str.tabOffline, str.tabSettings)
        for (i in navTabs.indices) {
            val active = i == currentTab
            val holder = navTabs[i]
            holder.pill.background = if (active) {
                glassCardBackground(this, UiColors.ACCENT_ORANGE_SOFT, 0, cornerDp = 999, strokePx = 0)
            } else {
                null
            }
            holder.iconView.setImageDrawable(
                iconDrawable(
                    holder.iconId,
                    20,
                    if (active) UiColors.ACCENT_ORANGE else UiColors.TEXT_SECONDARY
                )
            )
            holder.labelView.text = labels[i]
            holder.labelView.typeface = if (active) UiFonts.bold else UiFonts.medium
            holder.labelView.setTextColor(if (active) UiColors.TEXT_PRIMARY else UiColors.TEXT_MUTED)
            holder.root.contentDescription = labels[i]
            holder.root.isSelected = active
        }
    }

    private fun updateHeaderBadges() {
        headerShieldCountTv.text = adblockBlocked.toString()
        headerShieldPill.visibility = if (config.adblockEnabled) View.VISIBLE else View.GONE
        headerShieldPill.contentDescription = "Blocked ads: $adblockBlocked"

        val u = user
        if (u != null) {
            headerAccountAvatar.visibility = View.VISIBLE
            headerAccountIcon.visibility = View.GONE
            headerAccountNameTv.text = u.username
            headerAccountNameTv.setTextColor(if (u.isGoPlus) UiColors.ACCENT_ORANGE else UiColors.TEXT_PRIMARY)
            if (lastLoadedAvatarUrl != u.avatarUrl) {
                lastLoadedAvatarUrl = u.avatarUrl
                ImageLoader.loadInto(headerAccountAvatar, u.avatarUrl, 96, R.drawable.app_logo)
            }
        } else {
            lastLoadedAvatarUrl = null
            headerAccountAvatar.visibility = View.GONE
            headerAccountIcon.visibility = View.VISIBLE
            headerAccountNameTv.text = if (isVi) "Đăng nhập" else "Sign In"
            headerAccountNameTv.setTextColor(UiColors.TEXT_PRIMARY)
        }
    }

    private fun runInitialBootstrap() {
        uiScope.launch {
            try {
                val boot = MotlyCore.bootstrap()
                config = boot.config
                searchSource = config.searchSource
                user = boot.user
                tasteSummary = boot.tasteSummary
                chartGenres = boot.chartGenres
                adblockBlocked = boot.adblockBlocked
                historyEntries = boot.history
                playlistsList = boot.playlists
                importedPlaylists = boot.importedPlaylists
                offlineEntries = boot.offlineEntries
                offlineBytes = boot.offlineBytes

                playbackService?.applyConfig(config)
                boot.session?.let { sess ->
                    val svc = playbackService
                    if (svc != null) {
                        svc.restoreSessionQuietly(
                            sess.queue,
                            sess.queueIndex,
                            sess.positionSecs,
                            sess.shuffle,
                            sess.repeat
                        )
                    } else {
                        pendingSessionRestore = sess
                    }
                }

                syncPinnedIdsToAdapters()
                renderAllTabs()
                loadHomeFeed(reset = true)

                if (config.hasDirectToken || config.hasOAuthSession) {
                    launch {
                        try {
                            val verified = MotlyCore.verifySession()
                            if (verified != null) {
                                user = verified
                                updateHeaderBadges()
                                syncLibraryFromCloud(quiet = true)
                            }
                        } catch (_: Throwable) {
                        }
                    }
                }
            } catch (e: Throwable) {
                toast(e.message ?: "Bootstrap error")
            }
        }
    }

    private fun renderAllTabs() {
        updateHeaderBadges()
        updateNavVisuals()
        renderHomeTab()
        renderSearchTab()
        renderLibraryTab()
        renderOfflineTab()
        renderSettingsTab()
    }

    // ── TAB 0: HOME ──────────────────────────────────────────────────────────

    private fun renderHomeTab() {
        val str = StringsI18n.of(isVi)
        homeRoot.removeAllViews()

        val padBox = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(14), dp(4), dp(14), dp(4))
        }

        // Flagship Bento Hero Card ("Smart Radio For You")
        val heroCard = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(18), dp(16), dp(18), dp(16))
            background = heroGradientBackground(this@MainActivity, 20)
        }
        val microPill = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(9), dp(3), dp(9), dp(3))
            background = glassCardBackground(this@MainActivity, UiColors.ACCENT_ORANGE_SOFT, UiColors.STROKE_ACTIVE, 999)
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            ).apply { bottomMargin = dp(8) }
        }
        microPill.addView(ImageView(this).apply {
            layoutParams = LinearLayout.LayoutParams(dp(12), dp(12)).apply {
                marginEnd = dp(5)
            }
            setImageDrawable(iconDrawable(IconId.SPARKLES, 12, UiColors.ACCENT_ORANGE))
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        })
        microPill.addView(TextView(this).apply {
            text = "SMART RADIO"
            typeface = UiFonts.bold
            letterSpacing = 0.06f
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 9.5f)
            setTextColor(UiColors.ACCENT_ORANGE)
        })
        heroCard.addView(microPill)

        heroCard.addView(TextView(this).apply {
            text = str.smartRadioTitle
            typeface = UiFonts.bold
            setTextColor(UiColors.TEXT_PRIMARY)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 19f)
        })
        heroCard.addView(TextView(this).apply {
            text = tasteSummary.heroSubtitle.ifEmpty { str.smartRadioSubDefault }
            typeface = UiFonts.regular
            setTextColor(UiColors.TEXT_SECONDARY)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f)
            setLineSpacing(0f, 1.15f)
            setPadding(0, dp(4), 0, dp(12))
        })
        heroCard.addView(makePrimaryButton(this, str.startSmartMix, leadingIcon = IconId.PLAY) {
            launchSmartMix()
        }.apply {
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            )
        })
        padBox.addView(heroCard)

        // Section Chips: Charts | Stream | Spotify & YT Import
        val secScroll = HorizontalScrollView(this).apply {
            isHorizontalScrollBarEnabled = false
            setPadding(0, dp(10), 0, dp(6))
        }
        val secRow = LinearLayout(this).apply { orientation = LinearLayout.HORIZONTAL }
        val secSpecs = listOf(
            str.homeCharts to IconId.SPARKLES,
            str.homeStream to IconId.RADIO,
            str.homeImport to IconId.LINK
        )
        secSpecs.forEachIndexed { idx, (label, icon) ->
            secRow.addView(makeChipTextView(this, label, homeSection == idx, leadingIcon = icon) {
                homeSection = idx
                renderHomeTab()
                if (idx == 0 || idx == 1) loadHomeFeed(reset = true)
            }.apply {
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply { marginEnd = dp(8) }
            })
        }
        secScroll.addView(secRow)
        padBox.addView(secScroll)

        if (homeSection == 0) {
            val filterScroll = HorizontalScrollView(this).apply {
                isHorizontalScrollBarEnabled = false
                setPadding(0, 0, 0, dp(6))
            }
            val filterRow = LinearLayout(this).apply { orientation = LinearLayout.HORIZONTAL }
            filterRow.addView(makeChipTextView(this, str.chartTrending, chartKind == "trending") {
                chartKind = "trending"
                renderHomeTab()
                loadHomeFeed(reset = true)
            }.apply {
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply { marginEnd = dp(6) }
            })
            filterRow.addView(makeChipTextView(this, str.chartNewest, chartKind == "newest") {
                chartKind = "newest"
                renderHomeTab()
                loadHomeFeed(reset = true)
            }.apply {
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply { marginEnd = dp(10) }
            })
            chartGenres.forEach { g ->
                filterRow.addView(makeChipTextView(this, g.label, chartGenre == g.index) {
                    chartGenre = g.index
                    renderHomeTab()
                    loadHomeFeed(reset = true)
                }.apply {
                    layoutParams = LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.WRAP_CONTENT,
                        ViewGroup.LayoutParams.WRAP_CONTENT
                    ).apply { marginEnd = dp(6) }
                })
            }
            filterScroll.addView(filterRow)
            padBox.addView(filterScroll)
        }

        homeRoot.addView(padBox)

        if (homeSection == 2) {
            // Keyless Spotify & YouTube Importer View
            val impBox = LinearLayout(this).apply {
                orientation = LinearLayout.VERTICAL
                setPadding(dp(14), dp(2), dp(14), 0)
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT,
                    0,
                    1f
                )
            }
            val impCard = LinearLayout(this).apply {
                orientation = LinearLayout.VERTICAL
                setPadding(dp(16), dp(14), dp(16), dp(14))
                background = glassCardBackground(this@MainActivity, UiColors.BG_CARD, UiColors.STROKE_SUBTLE, 18)
            }
            val impHeader = LinearLayout(this).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
            }
            impHeader.addView(ImageView(this).apply {
                layoutParams = LinearLayout.LayoutParams(dp(18), dp(18)).apply { marginEnd = dp(8) }
                setImageDrawable(iconDrawable(IconId.LINK, 18, UiColors.ACCENT_EMERALD))
                importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
            })
            impHeader.addView(TextView(this).apply {
                text = str.importCardTitle
                typeface = UiFonts.bold
                setTextColor(UiColors.TEXT_PRIMARY)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 15.5f)
            })
            impCard.addView(impHeader)

            impCard.addView(TextView(this).apply {
                text = str.importCardSub
                typeface = UiFonts.regular
                setTextColor(UiColors.TEXT_SECONDARY)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 12.5f)
                setLineSpacing(0f, 1.15f)
                setPadding(0, dp(6), 0, dp(10))
            })

            val urlWell = LinearLayout(this).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
                minimumHeight = dp(48)
                setPadding(dp(12), 0, dp(12), 0)
                background = glassCardBackground(this@MainActivity, UiColors.BG_SURFACE, UiColors.STROKE_STRONG, 14)
            }
            urlWell.addView(ImageView(this).apply {
                layoutParams = LinearLayout.LayoutParams(dp(18), dp(18)).apply { marginEnd = dp(10) }
                setImageDrawable(iconDrawable(IconId.LINK, 18, UiColors.TEXT_MUTED))
                importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
            })
            val urlInput = EditText(this).apply {
                hint = str.importHint
                typeface = UiFonts.regular
                setHintTextColor(UiColors.TEXT_MUTED)
                setTextColor(UiColors.TEXT_PRIMARY)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
                setSingleLine(true)
                background = null
                minimumHeight = dp(48)
                layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
            }
            urlWell.addView(urlInput)
            impCard.addView(urlWell)

            impCard.addView(makePrimaryButton(this, str.pasteAndImport, leadingIcon = IconId.CLIPBOARD) {
                var text = urlInput.text?.toString()?.trim().orEmpty()
                if (text.isEmpty()) {
                    text = readClipboardText()
                    urlInput.setText(text)
                }
                if (text.isNotEmpty()) {
                    hideKeyboard(urlInput)
                    resolveAndOpenMusicLink(text)
                } else {
                    toast(str.importHint)
                }
            }.apply {
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply { topMargin = dp(10) }
            })
            impBox.addView(impCard)

            impBox.addView(TextView(this).apply {
                text = str.savedImportsTitle
                typeface = UiFonts.bold
                setTextColor(UiColors.TEXT_PRIMARY)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 15f)
                setPadding(dp(2), dp(14), dp(2), dp(8))
            })

            if (importedPlaylists.isEmpty()) {
                impBox.addView(TextView(this).apply {
                    text = str.noSavedImports
                    typeface = UiFonts.regular
                    setTextColor(UiColors.TEXT_SECONDARY)
                    setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f)
                    setPadding(dp(4), dp(8), dp(4), dp(88))
                })
            } else {
                homeImportedAdapter.submit(importedPlaylists)
                val rv = RecyclerView(this).apply {
                    layoutManager = LinearLayoutManager(this@MainActivity)
                    adapter = homeImportedAdapter
                    clipToPadding = false
                    setPadding(0, 0, 0, dp(88))
                    if (ImageLoader.lowSpecMode) itemAnimator = null
                    layoutParams = LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT,
                        0,
                        1f
                    )
                }
                impBox.addView(rv)
            }
            homeRoot.addView(impBox)
            return
        }

        if (homeTracks.isEmpty() && homeLoading) {
            homeRoot.addView(buildEmptyStateView(IconId.SPARKLES, str.loading))
            return
        }

        homeTrackAdapter.submit(
            homeTracks,
            playbackService?.state?.value?.currentTrack?.id ?: 0L,
            pinnedIds
        )
        val rv = RecyclerView(this).apply {
            layoutManager = LinearLayoutManager(this@MainActivity)
            adapter = homeTrackAdapter
            if (ImageLoader.lowSpecMode) itemAnimator = null
            setPadding(dp(12), 0, dp(12), dp(88))
            clipToPadding = false
            layoutParams = LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f)
        }
        attachPaginationScrollListener(rv) {
            if (!homeLoading && homeNextHref != null) {
                loadHomeFeed(reset = false)
            }
        }
        homeRoot.addView(rv)
    }

    private fun loadHomeFeed(reset: Boolean) {
        if (homeLoading) return
        val secStr = if (homeSection == 1) "stream" else "charts"
        val next = if (reset) null else homeNextHref
        if (reset) {
            homeTracks = emptyList()
            homeNextHref = null
        }
        homeLoading = true
        if (currentTab == 0) renderHomeTab()

        uiScope.launch {
            try {
                val (tracks, nextHref) = MotlyCore.fetchHome(secStr, chartGenre, chartKind, next)
                homeTracks = if (reset) tracks else (homeTracks + tracks)
                homeNextHref = nextHref
            } catch (e: Throwable) {
                if (homeSection == 1 && !config.hasDirectToken) {
                    toast(
                        if (isVi) "Bảng tin Stream cần oauth_token trực tiếp — hãy dùng Bảng xếp hạng!"
                        else "Stream requires a direct oauth_token — try Charts!"
                    )
                } else {
                    toast(e.message ?: "Failed to load Home feed")
                }
            } finally {
                homeLoading = false
                if (currentTab == 0) renderHomeTab()
            }
        }
    }

    private fun launchSmartMix() {
        toast(if (isVi) "Đang phối Đài phát Thông minh…" else "Building your Smart Mix…")
        uiScope.launch {
            try {
                val (tracks, msg) = MotlyCore.startSmartMix()
                if (tracks.isNotEmpty()) {
                    playTrackBatch(tracks, 0, singleSmartRadio = false)
                    if (msg.isNotEmpty()) toast(msg)
                } else {
                    toast("No tracks returned")
                }
            } catch (e: Throwable) {
                toast(e.message ?: "Smart Mix failed")
            }
        }
    }

    // ── TAB 1: SEARCH ────────────────────────────────────────────────────────

    private fun renderSearchTab() {
        searchNeedsRender = currentTab != 1
        if (searchNeedsRender) return
        val str = StringsI18n.of(isVi)
        searchRoot.removeAllViews()

        val topBox = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(14), dp(4), dp(14), dp(6))
        }

        // Recessed 48dp Search Bar (`SEARCH` icon + Vietnamese IME EditText + live `CLOSE` + `CLIPBOARD` paste)
        val barRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            minimumHeight = dp(48)
            background = glassCardBackground(this@MainActivity, UiColors.BG_SURFACE, UiColors.STROKE_STRONG, 14)
            setPadding(dp(14), 0, dp(2), 0)
        }
        barRow.addView(ImageView(this).apply {
            layoutParams = LinearLayout.LayoutParams(dp(20), dp(20)).apply { marginEnd = dp(10) }
            setImageDrawable(iconDrawable(IconId.SEARCH, 20, UiColors.TEXT_SECONDARY))
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        })

        var clearBtn: ImageView? = null
        val searchInput = EditText(this).apply {
            setText(searchQuery)
            setSelection(searchQuery.length)
            hint = str.searchHint
            typeface = UiFonts.regular
            setHintTextColor(UiColors.TEXT_MUTED)
            setTextColor(UiColors.TEXT_PRIMARY)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 14.5f)
            inputType = InputType.TYPE_CLASS_TEXT
            imeOptions = EditorInfo.IME_ACTION_SEARCH
            background = null
            minimumHeight = dp(48)
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
            setOnEditorActionListener { v, actionId, _ ->
                if (actionId == EditorInfo.IME_ACTION_SEARCH || actionId == EditorInfo.IME_ACTION_DONE) {
                    searchQuery = text?.toString()?.trim().orEmpty()
                    hideKeyboard(v)
                    triggerSearchOrLink(reset = true)
                    true
                } else false
            }
            addTextChangedListener(object : TextWatcher {
                override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) {}
                override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) {}
                override fun afterTextChanged(s: Editable?) {
                    searchQuery = s?.toString().orEmpty()
                    clearBtn?.visibility = if (s.isNullOrEmpty()) View.GONE else View.VISIBLE
                }
            })
        }

        val clearBtnView = makeIconButton(
            context = this,
            icon = IconId.CLOSE,
            sizeDp = 48,
            iconDp = 18,
            tint = UiColors.TEXT_SECONDARY,
            contentDesc = if (isVi) "Xóa từ khóa" else "Clear search"
        ) {
            searchQuery = ""
            searchJob?.cancel()
            searchLoading = false
            searchTracksList = emptyList()
            searchPlaylistsList = emptyList()
            searchUsersList = emptyList()
            searchHasMore = false
            renderSearchTab()
        }.apply {
            visibility = if (searchQuery.isEmpty()) View.GONE else View.VISIBLE
        }
        clearBtn = clearBtnView

        val pasteBtn = makeIconButton(
            context = this,
            icon = IconId.CLIPBOARD,
            sizeDp = 48,
            iconDp = 19,
            tint = UiColors.ACCENT_ORANGE,
            contentDesc = str.pasteLink
        ) {
            val clip = readClipboardText()
            if (clip.isNotEmpty()) {
                searchQuery = clip
                searchInput.setText(clip)
                hideKeyboard(searchInput)
                triggerSearchOrLink(reset = true)
            } else {
                toast(str.searchHint)
            }
        }

        barRow.addView(searchInput)
        barRow.addView(clearBtnView)
        barRow.addView(pasteBtn)
        topBox.addView(barRow)

        // Source & Mode Chips
        val chipsScroll = HorizontalScrollView(this).apply {
            isHorizontalScrollBarEnabled = false
            setPadding(0, dp(8), 0, dp(4))
        }
        val chipsRow = LinearLayout(this).apply { orientation = LinearLayout.HORIZONTAL }

        if (searchMode != 2) {
            if (searchMode == 0) chipsRow.addView(makeChipTextView(this, "Spotify", searchSource == "spotify") {
                searchSource = "spotify"
                if (searchQuery.isNotBlank()) triggerSearchOrLink(reset = true) else renderSearchTab()
            })
            chipsRow.addView(makeChipTextView(this, str.sourceYtm, searchSource == "yt_music") {
                searchSource = "yt_music"
                saveConfigPatchQuiet(JSONObject().put("search_source", "yt_music"))
                renderSearchTab()
                if (searchQuery.isNotEmpty()) triggerSearchOrLink(reset = true)
            }.apply {
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply { marginEnd = dp(6) }
            })
            chipsRow.addView(makeChipTextView(this, str.sourceSc, searchSource == "soundcloud") {
                searchSource = "soundcloud"
                saveConfigPatchQuiet(JSONObject().put("search_source", "soundcloud"))
                renderSearchTab()
                if (searchQuery.isNotEmpty()) triggerSearchOrLink(reset = true)
            }.apply {
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply { marginEnd = dp(12) }
            })
        }

        val modeSpecs = listOf(
            str.modeTracks to IconId.MUSIC_NOTE,
            str.modePlaylists to IconId.QUEUE_LIST,
            str.modeArtists to IconId.USER
        )
        modeSpecs.forEachIndexed { idx, (lbl, ic) ->
            chipsRow.addView(makeChipTextView(this, lbl, searchMode == idx, leadingIcon = ic) {
                searchMode = idx
                if (idx != 0 && searchSource == "spotify") searchSource = "yt_music"
                renderSearchTab()
                if (searchQuery.isNotEmpty()) triggerSearchOrLink(reset = true)
            }.apply {
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply { marginEnd = dp(6) }
            })
        }
        chipsScroll.addView(chipsRow)
        topBox.addView(chipsScroll)
        if (searchMode == 0 && searchSource == "spotify") {
            topBox.addView(TextView(this).apply {
                text = if (isVi) {
                    "Tìm bài hát Spotify hoặc dán link bài. Tự động phát bản đầy đủ qua SoundCloud (dự phòng Audius / Wikimedia Commons)."
                } else {
                    "Search Spotify tracks or paste a track link. Resolves full recordings via SoundCloud (with Audius / Wikimedia Commons fallback)."
                }
                setTextColor(UiColors.TEXT_SECONDARY)
            })
        }
        searchRoot.addView(topBox)

        val isEmptyResult = when (searchMode) {
            0 -> searchTracksList.isEmpty()
            1 -> searchPlaylistsList.isEmpty()
            else -> searchUsersList.isEmpty()
        }

        if (isEmptyResult) {
            searchRoot.addView(
                buildEmptyStateView(
                    icon = if (searchLoading) IconId.SPARKLES else IconId.SEARCH,
                    title = if (searchLoading) str.loading else str.searchEmptyTitle,
                    subtitle = if (searchLoading) null else str.searchEmptySub
                )
            )
            return
        }

        val rv = RecyclerView(this).apply {
            layoutManager = LinearLayoutManager(this@MainActivity)
            if (ImageLoader.lowSpecMode) itemAnimator = null
            setPadding(dp(12), 0, dp(12), dp(88))
            clipToPadding = false
            layoutParams = LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f)
        }
        when (searchMode) {
            0 -> {
                searchTrackAdapter.submit(
                    searchTracksList,
                    playbackService?.state?.value?.currentTrack?.id ?: 0L,
                    pinnedIds
                )
                rv.adapter = searchTrackAdapter
            }
            1 -> {
                searchPlaylistAdapter.submit(searchPlaylistsList)
                rv.adapter = searchPlaylistAdapter
            }
            else -> {
                searchArtistAdapter.submit(searchUsersList)
                rv.adapter = searchArtistAdapter
            }
        }
        attachPaginationScrollListener(rv) {
            if (!searchLoading && searchHasMore) {
                triggerSearchOrLink(reset = false)
            }
        }
        searchRoot.addView(rv)
    }

    private fun triggerSearchOrLink(reset: Boolean) {
        val q = searchQuery.trim()
        if (q.isEmpty()) return
        if (reset) {
            searchJob?.cancel()
            searchLoading = false
        }
        if (reset && MotlyCore.looksLikeMusicUrl(q)) {
            resolveAndOpenMusicLink(q)
            return
        }
        if (searchLoading) return
        searchLoading = true
        if (reset) {
            searchTracksList = emptyList()
            searchPlaylistsList = emptyList()
            searchUsersList = emptyList()
            searchHasMore = false
        }
        renderSearchTab()

        searchJob = uiScope.launch {
            try {
                when (searchMode) {
                    0 -> {
                        if (searchSource == "spotify") {
                            searchTracksList = MotlyCore.searchCatalog(q, searchSource, isVi)
                            searchHasMore = false
                            return@launch
                        }
                        val offset = if (reset) 0 else searchTracksList.size
                        val (tracks, hasMore, blocked) =
                            MotlyCore.searchTracks(q, searchSource, offset, 20)
                        adblockBlocked = blocked
                        updateHeaderBadges()
                        searchTracksList = if (reset) tracks else (searchTracksList + tracks)
                        searchHasMore = hasMore
                    }
                    1 -> {
                        val offset = if (reset) 0 else searchPlaylistsList.size
                        val (pls, hasMore) = MotlyCore.searchPlaylists(q, searchSource, offset)
                        searchPlaylistsList = if (reset) pls else (searchPlaylistsList + pls)
                        searchHasMore = hasMore
                    }
                    else -> {
                        val offset = if (reset) 0 else searchUsersList.size
                        val (users, hasMore) = MotlyCore.searchUsers(q, offset)
                        searchUsersList = if (reset) users else (searchUsersList + users)
                        searchHasMore = hasMore
                    }
                }
            } catch (cancel: kotlinx.coroutines.CancellationException) {
                throw cancel
            } catch (e: Throwable) {
                toast(e.message ?: "Search failed")
            } finally {
                if (isActive) {
                    searchLoading = false
                    renderSearchTab()
                }
            }
        }
    }

    private fun resolveAndOpenMusicLink(url: String) {
        toast(if (isVi) "Đang giải mã liên kết nhạc…" else "Resolving music link…")
        uiScope.launch {
            try {
                when (val res = MotlyCore.resolveUrl(url, autoSave = true)) {
                    is ResolvedUrlResult.Track -> {
                        playTrackBatch(listOf(res.track), 0, singleSmartRadio = true)
                    }
                    is ResolvedUrlResult.Playlist -> {
                        res.importedList?.let { importedPlaylists = it }
                        if (currentTab == 0) renderHomeTab()
                        if (currentTab == 2) renderLibraryTab()
                        openPlaylistDetail(res.playlist)
                    }
                    is ResolvedUrlResult.User -> {
                        openArtistSheet(res.userId)
                    }
                }
            } catch (e: Throwable) {
                toast(e.message ?: "Unsupported or unreachable link")
            }
        }
    }

    // ── TAB 2: LIBRARY ───────────────────────────────────────────────────────

    private fun filteredLikes(): List<TrackModel> {
        val f = likesFilter.trim().lowercase()
        if (f.isEmpty()) return likesList
        return likesList.filter {
            it.title.lowercase().contains(f) || it.artist.lowercase().contains(f)
        }
    }

    private fun renderLibraryTab() {
        val str = StringsI18n.of(isVi)
        libraryRoot.removeAllViews()

        val headerBox = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(14), dp(4), dp(14), dp(6))
        }

        val subRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }
        subRow.addView(
            makeChipTextView(
                this,
                "${str.libLikes} (${likesList.size})",
                librarySubTab == 0,
                leadingIcon = IconId.HEART_FILLED
            ) {
                librarySubTab = 0
                renderLibraryTab()
            }.apply {
                tabularNums()
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply { marginEnd = dp(8) }
            }
        )
        subRow.addView(
            makeChipTextView(
                this,
                "${str.libPlaylists} (${playlistsList.size + importedPlaylists.size})",
                librarySubTab == 1,
                leadingIcon = IconId.LIBRARY
            ) {
                librarySubTab = 1
                renderLibraryTab()
            }.apply {
                tabularNums()
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply { marginEnd = dp(8) }
            }
        )
        subRow.addView(View(this).apply {
            layoutParams = LinearLayout.LayoutParams(0, 1, 1f)
        })
        subRow.addView(
            makeIconButton(
                context = this,
                icon = IconId.REFRESH,
                sizeDp = 48,
                iconDp = 19,
                tint = UiColors.TEXT_SECONDARY,
                bgFill = UiColors.BG_SURFACE,
                strokeColor = UiColors.STROKE_SUBTLE,
                strokePx = 1,
                contentDesc = str.syncLibraryBtn
            ) {
                syncLibraryFromCloud(quiet = false)
            }
        )
        headerBox.addView(subRow)

        if (librarySubTab == 0) {
            if (user == null && likesList.isEmpty()) {
                libraryRoot.addView(headerBox)
                libraryRoot.addView(
                    buildEmptyStateView(
                        icon = IconId.USER,
                        title = str.signInPromptTitle,
                        subtitle = str.signInPromptSub,
                        ctaLabel = str.signInBrowserBtn,
                        ctaIcon = IconId.USER
                    ) {
                        switchTab(4)
                        beginBrowserOAuthLogin(fallbackOnly = false)
                    }
                )
                return
            }

            val filterWell = LinearLayout(this).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
                minimumHeight = dp(48)
                setPadding(dp(14), 0, dp(12), 0)
                background = glassCardBackground(this@MainActivity, UiColors.BG_SURFACE, UiColors.STROKE_SUBTLE, 14)
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply { topMargin = dp(8) }
            }
            filterWell.addView(ImageView(this).apply {
                layoutParams = LinearLayout.LayoutParams(dp(18), dp(18)).apply { marginEnd = dp(10) }
                setImageDrawable(iconDrawable(IconId.SEARCH, 18, UiColors.TEXT_MUTED))
                importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
            })
            val filterInput = EditText(this).apply {
                setText(likesFilter)
                setSelection(likesFilter.length)
                hint = str.filterLikesHint
                typeface = UiFonts.regular
                setHintTextColor(UiColors.TEXT_MUTED)
                setTextColor(UiColors.TEXT_PRIMARY)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
                setSingleLine(true)
                background = null
                minimumHeight = dp(48)
                layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
                addTextChangedListener(object : TextWatcher {
                    override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) {}
                    override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) {
                        likesFilter = s?.toString().orEmpty()
                        likesAdapter.submit(
                            filteredLikes(),
                            playbackService?.state?.value?.currentTrack?.id ?: 0L,
                            pinnedIds
                        )
                    }
                    override fun afterTextChanged(s: Editable?) {}
                })
            }
            filterWell.addView(filterInput)
            headerBox.addView(filterWell)

            val actionsScroll = HorizontalScrollView(this).apply {
                isHorizontalScrollBarEnabled = false
                setPadding(0, dp(8), 0, 0)
            }
            val actionsRow = LinearLayout(this).apply { orientation = LinearLayout.HORIZONTAL }
            actionsRow.addView(makeChipTextView(this, str.playAll, true, leadingIcon = IconId.PLAY) {
                val list = filteredLikes()
                if (list.isNotEmpty()) playTrackBatch(list, 0, false)
            }.apply {
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply { marginEnd = dp(6) }
            })
            actionsRow.addView(makeChipTextView(this, str.shuffle, false, leadingIcon = IconId.SHUFFLE) {
                val list = filteredLikes()
                if (list.isNotEmpty()) playTrackBatch(list.shuffled(), 0, false)
            }.apply {
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply { marginEnd = dp(6) }
            })
            actionsRow.addView(makeChipTextView(this, str.downloadAllOffline, false, leadingIcon = IconId.DOWNLOAD) {
                val list = filteredLikes()
                if (list.isNotEmpty()) pinTracksOffline(list)
            })
            actionsScroll.addView(actionsRow)
            headerBox.addView(actionsScroll)
            libraryRoot.addView(headerBox)

            likesAdapter.submit(
                filteredLikes(),
                playbackService?.state?.value?.currentTrack?.id ?: 0L,
                pinnedIds
            )
            val rv = RecyclerView(this).apply {
                layoutManager = LinearLayoutManager(this@MainActivity)
                adapter = likesAdapter
                if (ImageLoader.lowSpecMode) itemAnimator = null
                setPadding(dp(12), 0, dp(12), dp(88))
                clipToPadding = false
                layoutParams = LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f)
            }
            attachPaginationScrollListener(rv) {
                if (likesNextHref != null) {
                    loadMoreLikes()
                }
            }
            libraryRoot.addView(rv)
        } else {
            val btnRow = LinearLayout(this).apply {
                orientation = LinearLayout.HORIZONTAL
                setPadding(0, dp(8), 0, 0)
            }
            btnRow.addView(makeChipTextView(this, str.newPlaylist, true, leadingIcon = IconId.PLUS) {
                if (user == null) {
                    toast(str.signInPromptTitle)
                    switchTab(4)
                } else {
                    SheetsAndDialogs.showCreateOrRenamePlaylistDialog(this, isVi) { title, priv ->
                        uiScope.launch {
                            try {
                                val created = MotlyCore.createPlaylist(title, emptyList(), priv).let { pl ->
                                    val u = user
                                    if (pl.creatorId == null && u != null) {
                                        pl.copy(creatorId = u.id, creator = pl.creator.ifEmpty { u.username })
                                    } else pl
                                }
                                playlistsList = listOf(created) + playlistsList
                                renderLibraryTab()
                            } catch (e: Throwable) {
                                toast(e.message ?: "Create playlist failed")
                            }
                        }
                    }
                }
            })
            headerBox.addView(btnRow)
            libraryRoot.addView(headerBox)

            val combined = importedPlaylists + playlistsList
            if (combined.isEmpty() && user == null) {
                libraryRoot.addView(
                    buildEmptyStateView(
                        icon = IconId.USER,
                        title = str.signInPromptTitle,
                        subtitle = str.signInPromptSub,
                        ctaLabel = str.signInBrowserBtn,
                        ctaIcon = IconId.USER
                    ) {
                        switchTab(4)
                        beginBrowserOAuthLogin(fallbackOnly = false)
                    }
                )
                return
            }

            playlistsAdapter.submit(combined)
            val rv = RecyclerView(this).apply {
                layoutManager = LinearLayoutManager(this@MainActivity)
                adapter = playlistsAdapter
                if (ImageLoader.lowSpecMode) itemAnimator = null
                setPadding(dp(14), 0, dp(14), dp(88))
                clipToPadding = false
                layoutParams = LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f)
            }
            libraryRoot.addView(rv)
        }
    }

    private fun syncLibraryFromCloud(quiet: Boolean) {
        if (user == null) {
            if (!quiet) toast(StringsI18n.of(isVi).signInPromptTitle)
            return
        }
        if (!quiet) toast(if (isVi) "Đang đồng bộ thư viện…" else "Syncing library…")
        uiScope.launch {
            try {
                val (likes, next) = MotlyCore.fetchLikes(null)
                likesList = likes
                likesNextHref = next
            } catch (_: Throwable) {
            }
            try {
                playlistsList = MotlyCore.fetchPlaylists()
            } catch (_: Throwable) {
            }
            if (currentTab == 2) renderLibraryTab()
        }
    }

    private var loadingMoreLikes = false
    private fun loadMoreLikes() {
        if (loadingMoreLikes) return
        val next = likesNextHref ?: return
        loadingMoreLikes = true
        uiScope.launch {
            try {
                val (more, nextHref) = MotlyCore.fetchLikes(next)
                likesList = likesList + more
                likesNextHref = nextHref
                if (currentTab == 2) renderLibraryTab()
            } catch (e: Throwable) {
                toast(e.message ?: "Failed to load more likes")
            } finally {
                loadingMoreLikes = false
            }
        }
    }

    // ── TAB 3: OFFLINE & HISTORY ─────────────────────────────────────────────

    private fun renderOfflineTab() {
        val str = StringsI18n.of(isVi)
        offlineRoot.removeAllViews()

        val topBox = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(14), dp(4), dp(14), dp(6))
        }

        val tabsRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }
        tabsRow.addView(
            makeChipTextView(
                this,
                "${str.offlinePinnedTab} (${offlineEntries.size})",
                offlineSubTab == 0,
                leadingIcon = IconId.OFFLINE
            ) {
                offlineSubTab = 0
                renderOfflineTab()
            }.apply {
                tabularNums()
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply { marginEnd = dp(8) }
            }
        )
        tabsRow.addView(
            makeChipTextView(
                this,
                "${str.historyRecentTab} (${historyEntries.size})",
                offlineSubTab == 1,
                leadingIcon = IconId.MUSIC_NOTE
            ) {
                offlineSubTab = 1
                renderOfflineTab()
            }.apply {
                tabularNums()
            }
        )
        topBox.addView(tabsRow)

        val statsBanner = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(14), dp(10), dp(10), dp(10))
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            ).apply { topMargin = dp(8) }
            background = glassCardBackground(this@MainActivity, UiColors.BG_CARD, UiColors.STROKE_SUBTLE, 16)
        }
        val st = storageStats
        val dlText = if (st?.offlineRunning == true) {
            " · Downloading (${st.offlineWaiting})…"
        } else ""
        statsBanner.addView(TextView(this).apply {
            text = "${offlineEntries.size} tracks · ${StringsI18n.formatMb(offlineBytes)}$dlText"
            typeface = UiFonts.bold
            tabularNums()
            setTextColor(UiColors.ACCENT_EMERALD)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 12.5f)
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
        })

        if (offlineSubTab == 0 && offlineEntries.isNotEmpty()) {
            statsBanner.addView(makeChipTextView(this, str.playAll, true, leadingIcon = IconId.PLAY) {
                playTrackBatch(offlineEntries.map { it.track }, 0, false)
            }.apply {
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply { marginEnd = dp(6) }
            })
            statsBanner.addView(makeChipTextView(this, str.removeAllOffline, false, leadingIcon = IconId.TRASH) {
                uiScope.launch {
                    MotlyCore.unpinAllOffline()
                    offlineEntries = emptyList()
                    offlineBytes = 0L
                    syncPinnedIdsToAdapters()
                    renderOfflineTab()
                }
            })
        } else if (offlineSubTab == 1 && historyEntries.isNotEmpty()) {
            statsBanner.addView(makeChipTextView(this, str.clearHistory, false, leadingIcon = IconId.TRASH) {
                uiScope.launch {
                    MotlyCore.clearHistory()
                    historyEntries = emptyList()
                    renderOfflineTab()
                }
            })
        }
        topBox.addView(statsBanner)
        offlineRoot.addView(topBox)

        if (offlineSubTab == 0) {
            if (offlineEntries.isEmpty()) {
                offlineRoot.addView(
                    buildEmptyStateView(
                        icon = IconId.OFFLINE,
                        title = str.offlineEmptyTitle,
                        subtitle = str.offlineEmptySub
                    )
                )
                return
            }
            offlineTrackAdapter.submit(
                offlineEntries.map { it.track },
                playbackService?.state?.value?.currentTrack?.id ?: 0L,
                pinnedIds
            )
            val rv = RecyclerView(this).apply {
                layoutManager = LinearLayoutManager(this@MainActivity)
                adapter = offlineTrackAdapter
                if (ImageLoader.lowSpecMode) itemAnimator = null
                setPadding(dp(12), 0, dp(12), dp(88))
                clipToPadding = false
                layoutParams = LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f)
            }
            offlineRoot.addView(rv)
        } else {
            if (historyEntries.isEmpty()) {
                offlineRoot.addView(
                    buildEmptyStateView(
                        icon = IconId.MUSIC_NOTE,
                        title = str.historyEmptyTitle
                    )
                )
                return
            }
            historyTrackAdapter.submit(
                historyEntries.map { it.track },
                playbackService?.state?.value?.currentTrack?.id ?: 0L,
                pinnedIds
            )
            val rv = RecyclerView(this).apply {
                layoutManager = LinearLayoutManager(this@MainActivity)
                adapter = historyTrackAdapter
                if (ImageLoader.lowSpecMode) itemAnimator = null
                setPadding(dp(12), 0, dp(12), dp(88))
                clipToPadding = false
                layoutParams = LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f)
            }
            offlineRoot.addView(rv)
        }
    }

    // ── TAB 4: SETTINGS ──────────────────────────────────────────────────────

    private fun renderSettingsTab() {
        val str = StringsI18n.of(isVi)
        settingsRoot.removeAllViews()

        fun makeBentoSection(
            title: String,
            icon: IconId,
            iconTint: Int = UiColors.ACCENT_ORANGE
        ): LinearLayout = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(16), dp(16), dp(16), dp(14))
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            ).apply { bottomMargin = dp(12) }
            background = glassCardBackground(this@MainActivity, UiColors.BG_CARD, UiColors.STROKE_SUBTLE, 18)

            val head = LinearLayout(this@MainActivity).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
                setPadding(0, 0, 0, dp(10))
            }
            head.addView(ImageView(this@MainActivity).apply {
                layoutParams = LinearLayout.LayoutParams(dp(18), dp(18)).apply { marginEnd = dp(9) }
                setImageDrawable(iconDrawable(icon, 18, iconTint))
                importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
            })
            head.addView(TextView(this@MainActivity).apply {
                text = title
                typeface = UiFonts.bold
                setTextColor(UiColors.TEXT_PRIMARY)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 15.5f)
            })
            addView(head)
        }

        // 1. Language Card (Instant Bilingual Switch)
        val langCard = makeBentoSection(str.settingsLangTitle, IconId.SPARKLES, UiColors.ACCENT_SKY)
        val langRow = LinearLayout(this).apply { orientation = LinearLayout.HORIZONTAL }
        langRow.addView(makeChipTextView(this, "English", !isVi) {
            applyAndPersistConfigPatch(JSONObject().put("language", "english"))
        }.apply {
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            ).apply { marginEnd = dp(8) }
        })
        langRow.addView(makeChipTextView(this, "Tiếng Việt", isVi) {
            applyAndPersistConfigPatch(JSONObject().put("language", "vietnamese"))
        })
        langCard.addView(langRow)
        settingsRoot.addView(langCard)

        // 2. SoundCloud Account Card
        val accCard = makeBentoSection(str.settingsAccountTitle, IconId.USER, UiColors.ACCENT_ORANGE)
        val u = user
        if (u != null) {
            val profRow = LinearLayout(this).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
                setPadding(0, dp(2), 0, dp(12))
            }
            val av = ImageView(this).apply {
                layoutParams = LinearLayout.LayoutParams(dp(52), dp(52))
                scaleType = ImageView.ScaleType.CENTER_CROP
                clipRoundedCorners(26)
                foreground = glassCardBackground(this@MainActivity, Color.TRANSPARENT, 0x20FFFFFF, 26, 1)
            }
            ImageLoader.loadInto(av, u.avatarUrl, 160, R.drawable.app_logo)
            val col = LinearLayout(this).apply {
                orientation = LinearLayout.VERTICAL
                layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f).apply {
                    marginStart = dp(12)
                }
            }
            col.addView(TextView(this).apply {
                text = u.username
                typeface = UiFonts.bold
                setTextColor(UiColors.TEXT_PRIMARY)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 15.5f)
            })
            val planText = u.subscriptionPlan ?: if (u.isGoPlus) "SoundCloud Go+" else "Standard"
            val modeText = if (config.hasDirectToken) "Direct api-v2" else (config.oauthApiHost ?: "OAuth")
            col.addView(TextView(this).apply {
                text = "$planText · $modeText"
                typeface = UiFonts.medium
                setTextColor(UiColors.ACCENT_EMERALD)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
                setPadding(0, dp(2), 0, 0)
            })
            profRow.addView(av)
            profRow.addView(col)
            accCard.addView(profRow)

            val btnsRow = LinearLayout(this).apply { orientation = LinearLayout.HORIZONTAL }
            btnsRow.addView(makeChipTextView(this, str.syncLibraryBtn, true, leadingIcon = IconId.REFRESH) {
                syncLibraryFromCloud(quiet = false)
            }.apply {
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply { marginEnd = dp(8) }
            })
            btnsRow.addView(makeChipTextView(this, str.signOutBtn, false, leadingIcon = IconId.CLOSE) {
                uiScope.launch {
                    MotlyCore.logout()
                    user = null
                    likesList = emptyList()
                    playlistsList = emptyList()
                    val boot = MotlyCore.bootstrap()
                    config = boot.config
                    renderAllTabs()
                    toast(if (isVi) "Đã đăng xuất" else "Signed out")
                }
            })
            accCard.addView(btnsRow)
        } else {
            accCard.addView(makePrimaryButton(this, str.signInBrowserBtn, leadingIcon = IconId.USER) {
                beginBrowserOAuthLogin(fallbackOnly = false)
            }.apply {
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply { bottomMargin = dp(8) }
            })

            accCard.addView(makeChipTextView(this, str.signInBackupBtn, false, leadingIcon = IconId.LINK) {
                beginBrowserOAuthLogin(fallbackOnly = true)
            }.apply {
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply { bottomMargin = dp(10) }
            })

            if (pendingOAuth != null) {
                accCard.addView(TextView(this).apply {
                    text = str.waitingBrowser
                    typeface = UiFonts.medium
                    setTextColor(UiColors.ACCENT_SKY)
                    setTextSize(TypedValue.COMPLEX_UNIT_SP, 12.5f)
                    setPadding(0, dp(2), 0, dp(6))
                })
                accCard.addView(makeChipTextView(this, str.checkLoginNow, true, leadingIcon = IconId.REFRESH) {
                    checkPendingOAuthOnce(showPendingToast = true)
                }.apply {
                    layoutParams = LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.WRAP_CONTENT,
                        ViewGroup.LayoutParams.WRAP_CONTENT
                    ).apply { bottomMargin = dp(10) }
                })
            }

            val tokInput = EditText(this).apply {
                hint = str.tokenPasteHint
                typeface = UiFonts.regular
                setHintTextColor(UiColors.TEXT_MUTED)
                setTextColor(UiColors.TEXT_PRIMARY)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 13.5f)
                setSingleLine(true)
                minimumHeight = dp(48)
                background = glassCardBackground(this@MainActivity, UiColors.BG_SURFACE, UiColors.STROKE_STRONG, 12)
                setPadding(dp(14), dp(10), dp(14), dp(10))
            }
            accCard.addView(tokInput)
            accCard.addView(makeChipTextView(this, str.signInTokenBtn, false, leadingIcon = IconId.CHECK) {
                val raw = tokInput.text?.toString()?.trim().orEmpty().ifEmpty { readClipboardText() }
                if (raw.isEmpty()) {
                    toast(str.tokenPasteHint)
                    return@makeChipTextView
                }
                hideKeyboard(tokInput)
                uiScope.launch {
                    try {
                        val verified = MotlyCore.signInToken(raw)
                        user = verified
                        val boot = MotlyCore.bootstrap()
                        config = boot.config
                        renderAllTabs()
                        syncLibraryFromCloud(quiet = false)
                        toast("Signed in as ${verified.username}")
                    } catch (e: Throwable) {
                        toast(e.message ?: "Invalid token")
                    }
                }
            }.apply {
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply { topMargin = dp(8) }
            })
        }
        settingsRoot.addView(accCard)

        // 3. Smart Crossfade, Speed/Pitch & Equalizer Card
        val dspCard = makeBentoSection(str.dspCardTitle, IconId.EQUALIZER, UiColors.ACCENT_ORANGE)
        dspCard.addView(makeStyledSwitch(this, str.smartCrossfadeLabel, checked = config.smartCrossfade) { on ->
            applyAndPersistConfigPatch(JSONObject().put("smart_crossfade", on))
        })

        val xfScroll = HorizontalScrollView(this).apply {
            isHorizontalScrollBarEnabled = false
            setPadding(0, dp(4), 0, dp(8))
        }
        val xfRow = LinearLayout(this).apply { orientation = LinearLayout.HORIZONTAL }
        listOf(
            "Off (0s)" to 0f,
            "2s" to 2f,
            "Auto Smart 5s" to 5f,
            "8s" to 8f
        ).forEach { (lbl, secs) ->
            val selected = kotlin.math.abs(config.crossfadeSecs - secs) < 0.4f
            xfRow.addView(makeChipTextView(this, lbl, selected) {
                val patch = JSONObject().put("crossfade_secs", secs.toDouble())
                if (secs >= 4.5f) patch.put("smart_crossfade", true)
                applyAndPersistConfigPatch(patch)
            }.apply {
                tabularNums()
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply { marginEnd = dp(6) }
            })
        }
        xfScroll.addView(xfRow)
        dspCard.addView(xfScroll)

        val spdScroll = HorizontalScrollView(this).apply {
            isHorizontalScrollBarEnabled = false
            setPadding(0, dp(2), 0, dp(6))
        }
        val spdRow = LinearLayout(this).apply { orientation = LinearLayout.HORIZONTAL }
        listOf(
            "Normal 1.0x" to (1.0f to false),
            "Nightcore 1.25x" to (1.25f to false),
            "Slowed 0.85x" to (0.85f to false)
        ).forEach { (lbl, pair) ->
            val (spd, kp) = pair
            val active = kotlin.math.abs(config.playbackSpeed - spd) < 0.03f
            spdRow.addView(makeChipTextView(this, lbl, active) {
                applyAndPersistConfigPatch(
                    JSONObject()
                        .put("playback_speed", spd.toDouble())
                        .put("keep_pitch", kp)
                )
            }.apply {
                tabularNums()
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply { marginEnd = dp(6) }
            })
        }
        spdScroll.addView(spdRow)
        dspCard.addView(spdScroll)

        dspCard.addView(makeStyledSwitch(this, str.keepPitchLabel, checked = config.keepPitch) { on ->
            applyAndPersistConfigPatch(JSONObject().put("keep_pitch", on))
        })
        dspCard.addView(makeStyledSwitch(this, str.preferHqLabel, checked = config.preferHq) { on ->
            applyAndPersistConfigPatch(JSONObject().put("prefer_hq", on))
        })
        dspCard.addView(makeStyledSwitch(this, str.autoplayRadioLabel, checked = config.autoplayRadio) { on ->
            applyAndPersistConfigPatch(JSONObject().put("autoplay_radio", on))
        })

        val eqBtnScroll = HorizontalScrollView(this).apply {
            isHorizontalScrollBarEnabled = false
            setPadding(0, dp(10), 0, dp(4))
        }
        val eqBtnRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }
        eqBtnRow.addView(makePrimaryButton(this, str.openEqBtn, leadingIcon = IconId.EQUALIZER) {
            openEqualizerSheet()
        }.apply {
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            ).apply { marginEnd = dp(8) }
        })
        eqBtnRow.addView(makeChipTextView(this, str.resetTasteBtn, false, leadingIcon = IconId.REFRESH) {
            uiScope.launch {
                tasteSummary = MotlyCore.resetTaste()
                renderSettingsTab()
                toast("Taste profile reset")
            }
        })
        eqBtnScroll.addView(eqBtnRow)
        dspCard.addView(eqBtnScroll)

        if (tasteSummary.settingsSubtitle.isNotEmpty()) {
            dspCard.addView(TextView(this).apply {
                text = tasteSummary.settingsSubtitle
                typeface = UiFonts.regular
                tabularNums()
                setTextColor(UiColors.TEXT_SECONDARY)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
                setPadding(0, dp(6), 0, 0)
            })
        }
        settingsRoot.addView(dspCard)

        // 4. Native Ad & Promo Shield Card
        val adCard = makeBentoSection(str.adblockCardTitle, IconId.SHIELD, UiColors.ACCENT_EMERALD)
        adCard.addView(TextView(this).apply {
            text = "${str.blockedCountPrefix} $adblockBlocked"
            typeface = UiFonts.bold
            tabularNums()
            setTextColor(UiColors.ACCENT_EMERALD)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f)
            setPadding(0, 0, 0, dp(6))
        })
        adCard.addView(makeStyledSwitch(this, str.adblockEnableLabel, checked = config.adblockEnabled) { on ->
            applyAndPersistConfigPatch(JSONObject().put("adblock_enabled", on))
        })
        adCard.addView(makeStyledSwitch(this, str.hidePreviewsLabel, checked = config.hidePreviewTracks) { on ->
            applyAndPersistConfigPatch(JSONObject().put("hide_preview_tracks", on))
        })
        settingsRoot.addView(adCard)

        // 5. Low-Spec Budget Phone Card
        val lowCard = makeBentoSection(str.lowSpecTitle, IconId.SETTINGS, UiColors.ACCENT_SKY)
        lowCard.addView(
            makeStyledSwitch(
                context = this,
                label = str.lowSpecTitle,
                subtitle = str.lowSpecSub,
                checked = config.lowSpec
            ) { on ->
                applyAndPersistConfigPatch(JSONObject().put("low_spec", on))
                if (on) ImageLoader.onTrimMemory(TRIM_MEMORY_RUNNING_LOW)
            }
        )
        settingsRoot.addView(lowCard)

        // 6. Cache & Storage Card
        val stCard = makeBentoSection(str.storageCardTitle, IconId.OFFLINE, UiColors.ACCENT_EMERALD)
        val cBytes = storageStats?.cacheBytes ?: 0L
        val cTracks = storageStats?.cacheTracks ?: 0
        val stats = storageStats
        stCard.addView(TextView(this).apply {
            val usage = "Streaming Cache: ${StringsI18n.formatMb(cBytes)} ($cTracks tracks) · Offline: ${StringsI18n.formatMb(offlineBytes)} (${offlineEntries.size} tracks)"
            text = if (stats != null && (stats.streamPrepareMs > 0L || stats.hlsRetries > 0L)) {
                val diagnostics = if (isVi) {
                    "Chuẩn bị luồng ${stats.streamPrepareMs} ms · HLS thử lại ${stats.hlsRetries} lần"
                } else {
                    "Stream preparation ${stats.streamPrepareMs} ms · ${stats.hlsRetries} HLS retries"
                }
                "$usage\n$diagnostics"
            } else usage
            typeface = UiFonts.regular
            tabularNums()
            setTextColor(UiColors.TEXT_SECONDARY)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 12.5f)
            setLineSpacing(0f, 1.15f)
            setPadding(0, 0, 0, dp(10))
        })
        val limScroll = HorizontalScrollView(this).apply {
            isHorizontalScrollBarEnabled = false
            setPadding(0, 0, 0, dp(10))
        }
        val limRow = LinearLayout(this).apply { orientation = LinearLayout.HORIZONTAL }
        listOf(100L, 250L, 500L, 1024L).forEach { mb ->
            limRow.addView(makeChipTextView(this, "$mb MB", config.audioCacheLimitMb == mb) {
                applyAndPersistConfigPatch(JSONObject().put("audio_cache_limit_mb", mb))
            }.apply {
                tabularNums()
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply { marginEnd = dp(6) }
            })
        }
        limScroll.addView(limRow)
        stCard.addView(limScroll)

        stCard.addView(makeChipTextView(this, str.clearCacheBtn, false, leadingIcon = IconId.TRASH) {
            uiScope.launch {
                val curId = playbackService?.state?.value?.currentTrack?.id
                MotlyCore.clearCache(curId)
                refreshStorageStatsQuietly()
                toast("Streaming cache cleared")
            }
        })
        settingsRoot.addView(stCard)
    }

    // ── OAuth 1-Click Browser Sign-In (`motlysuana.org`) ─────────────────────

    private fun beginBrowserOAuthLogin(fallbackOnly: Boolean) {
        oauthPollJob?.cancel()
        uiScope.launch {
            try {
                val start = MotlyCore.startOAuthLogin(fallbackOnly)
                pendingOAuth = start
                if (currentTab == 4) renderSettingsTab()
                val intent = Intent(Intent.ACTION_VIEW, Uri.parse(start.authUrl))
                startActivity(intent)
                startBackgroundOAuthPolling(start)
            } catch (e: Throwable) {
                toast(e.message ?: "Could not start browser sign-in")
            }
        }
    }

    private fun startBackgroundOAuthPolling(start: OAuthStartData) {
        oauthPollJob?.cancel()
        oauthPollJob = uiScope.launch {
            val deadline = System.currentTimeMillis() + 180_000L
            while (isActive && System.currentTimeMillis() < deadline && pendingOAuth == start) {
                delay(1800L)
                try {
                    when (val res = MotlyCore.pollOAuthLogin(start.loginRequestId, start.apiHost)) {
                        is OAuthPollResult.Completed -> {
                            onOAuthCompleted(res.user)
                            return@launch
                        }
                        is OAuthPollResult.Failed -> {
                            pendingOAuth = null
                            if (currentTab == 4) renderSettingsTab()
                            toast(res.error)
                            return@launch
                        }
                        OAuthPollResult.Pending -> {}
                    }
                } catch (_: Throwable) {
                }
            }
        }
    }

    private fun checkPendingOAuthOnce(showPendingToast: Boolean) {
        val start = pendingOAuth ?: return
        uiScope.launch {
            try {
                when (val res = MotlyCore.pollOAuthLogin(start.loginRequestId, start.apiHost)) {
                    is OAuthPollResult.Completed -> onOAuthCompleted(res.user)
                    is OAuthPollResult.Failed -> {
                        pendingOAuth = null
                        oauthPollJob?.cancel()
                        if (currentTab == 4) renderSettingsTab()
                        toast(res.error)
                    }
                    OAuthPollResult.Pending -> {
                        if (showPendingToast) toast(StringsI18n.of(isVi).waitingBrowser)
                    }
                }
            } catch (e: Throwable) {
                if (showPendingToast) toast(e.message ?: "Polling error")
            }
        }
    }

    private suspend fun onOAuthCompleted(signedInUser: UserModel) {
        pendingOAuth = null
        oauthPollJob?.cancel()
        user = signedInUser
        val boot = MotlyCore.bootstrap()
        config = boot.config
        renderAllTabs()
        syncLibraryFromCloud(quiet = false)
        toast("Signed in as ${signedInUser.username}")
    }

    // ── Playback & Shared Actions ────────────────────────────────────────────

    private fun playTrackBatch(
        tracks: List<TrackModel>,
        startIndex: Int,
        singleSmartRadio: Boolean
    ) {
        val svc = playbackService
        if (svc == null) {
            bindService(
                Intent(this, MediaPlaybackService::class.java),
                serviceConnection,
                Context.BIND_AUTO_CREATE
            )
            return
        }
        svc.playQueue(tracks, startIndex, prefillSmartRadioForSingle = singleSmartRadio && tracks.firstOrNull()?.catalogSource == null)
    }

    private fun onPlaybackSnapshotChanged(snap: PlaybackSnapshot) {
        val cur = snap.currentTrack
        if (cur == null) {
            miniPlayerCard.visibility = View.GONE
            lastMiniTrackId = 0L
            lastMiniPlayingState = null
        } else {
            miniPlayerCard.visibility = View.VISIBLE
            if (miniTitle.text != cur.title) miniTitle.text = cur.title
            val subtitle = when {
                snap.lastError == "No verified full ad-free recording" -> if (isVi) "Chưa tìm thấy bản đầy đủ không quảng cáo từ nguồn phát" else "Full ad-free copy unavailable from playback sources"
                snap.lastError != null -> snap.lastError
                snap.qualityBadge.isEmpty() -> cur.artist
                else -> "${cur.artist} · ${snap.qualityBadge}"
            }
            if (miniSub.text != subtitle) miniSub.text = subtitle

            if (lastMiniPlayingState != snap.isPlaying) {
                lastMiniPlayingState = snap.isPlaying
                miniPlayBtn.setImageDrawable(
                    iconDrawable(
                        if (snap.isPlaying) IconId.PAUSE else IconId.PLAY,
                        18,
                        UiColors.BG_DEEP
                    )
                )
                miniPlayBtn.contentDescription = if (snap.isPlaying) "Pause" else "Play"
            }

            val prog = if (snap.durationMs > 0L) {
                ((snap.positionMs * 1000L) / snap.durationMs).toInt().coerceIn(0, 1000)
            } else 0
            miniProgress.progress = prog

            if (lastMiniTrackId != cur.id) {
                lastMiniTrackId = cur.id
                ImageLoader.loadInto(miniCover, cur.artworkUrl, 144, R.drawable.app_logo) { col ->
                    if (lastMiniTrackId == cur.id) {
                        applyMiniPlayerTint(col)
                    }
                }
            }
        }

        val activeId = cur?.id ?: 0L
        homeTrackAdapter.updatePlayingTrack(activeId)
        searchTrackAdapter.updatePlayingTrack(activeId)
        likesAdapter.updatePlayingTrack(activeId)
        offlineTrackAdapter.updatePlayingTrack(activeId)
        historyTrackAdapter.updatePlayingTrack(activeId)

        nowPlayingDialog?.takeIf { it.isShowing }?.bindSnapshot(snap)
    }

    private fun openNowPlayingDialog() {
        val svc = playbackService ?: return
        if (svc.state.value.currentTrack == null) return
        nowPlayingDialog?.dismiss()
        val dlg = NowPlayingDialog(
            context = this,
            scope = uiScope,
            isVietnameseProvider = { isVi },
            pinnedIdsProvider = { pinnedIds },
            onTogglePlayPause = { svc.togglePlayPause() },
            onNext = { svc.skipToNext(userInitiated = true) },
            onPrev = { svc.skipToPrevious() },
            onSeekMs = { ms -> svc.seekToMs(ms) },
            onToggleShuffle = { svc.toggleShuffle() },
            onCycleRepeat = { svc.cycleRepeatMode() },
            onToggleLike = { tr -> toggleTrackLike(tr) },
            onTogglePin = { tr -> toggleTrackPin(tr) },
            onAddToPlaylist = { tr -> openAddToPlaylistDialog(tr) },
            onOpenArtist = { uid -> openArtistSheet(uid) },
            onOpenSleepTimer = {
                SheetsAndDialogs.showSleepTimerDialog(this, isVi) { mins, eot ->
                    svc.setSleepTimerMinutes(mins, eot)
                }
            },
            onOpenEqualizer = { openEqualizerSheet() },
            onJumpToQueueIndex = { idx ->
                val q = svc.state.value.queue
                if (idx in q.indices) svc.playQueue(q, idx, false)
            },
            onRemoveQueueIndex = { idx -> svc.removeQueueIndex(idx) },
            onShuffleUpcoming = { svc.shuffleUpcomingQueue() },
            onClearUpcoming = { svc.clearUpcomingQueue() }
        )
        dlg.show()
        dlg.bindSnapshot(svc.state.value)
        nowPlayingDialog = dlg
    }

    private fun openTrackMenu(
        track: TrackModel,
        removeFromPlaylistId: Long? = null,
        onTrackRemoved: ((Long) -> Unit)? = null
    ) {
        val isCatalog = track.catalogSource != null
        val isPinned = !isCatalog && pinnedIds.contains(track.id)
        SheetsAndDialogs.showTrackOptionsSheet(
            context = this,
            track = track,
            isVietnamese = isVi,
            isPinned = isPinned,
            removableLabel = if (removeFromPlaylistId != null) StringsI18n.of(isVi).removeTrackAction else null,
            onPlayNext = { playbackService?.playNext(track) },
            onAddToQueue = { playbackService?.addToQueue(track) },
            onToggleLike = {
                if (isCatalog) {
                    toast(if (isVi) "Bản ghi danh mục ngoài không hỗ trợ Like SoundCloud" else "External catalog item cannot be liked on SoundCloud")
                } else {
                    toggleTrackLike(track)
                }
            },
            onTogglePin = {
                if (isCatalog) {
                    toast(if (isVi) "Bản ghi danh mục ngoài phát trực tiếp, không tải offline" else "External catalog item streams directly")
                } else {
                    toggleTrackPin(track)
                }
            },
            onAddToPlaylist = {
                if (isCatalog) {
                    toast(if (isVi) "Chỉ thêm được bài SoundCloud vào playlist" else "Only SoundCloud tracks can be added to playlists")
                } else {
                    openAddToPlaylistDialog(track)
                }
            },
            onRadioFeedback = { more ->
                uiScope.launch {
                    try {
                        tasteSummary = MotlyCore.setRadioFeedback(track, more)
                        toast(if (isVi) "Đã cập nhật đề xuất Smart Radio" else "Smart Radio preferences updated")
                    } catch (e: Exception) {
                        toast(e.message ?: if (isVi) "Không lưu được đề xuất" else "Could not save radio preference")
                    }
                }
            },
            onOpenArtist = { aid -> openArtistSheet(aid) },
            onRemove = if (removeFromPlaylistId != null) {
                {
                    uiScope.launch {
                        try {
                            val newCount = MotlyCore.removeFromPlaylist(removeFromPlaylistId, track.id)
                            playlistsList = playlistsList.map { pl ->
                                if (pl.id == removeFromPlaylistId) {
                                    pl.copy(
                                        tracks = pl.tracks.filterNot { it.id == track.id },
                                        trackCount = newCount.coerceAtLeast(0)
                                    )
                                } else pl
                            }
                            if (currentTab == 2) renderLibraryTab()
                            onTrackRemoved?.invoke(track.id)
                            syncLibraryFromCloud(quiet = true)
                            toast(if (isVi) "Đã xóa khỏi playlist" else "Removed from playlist")
                        } catch (e: Throwable) {
                            toast(e.message ?: if (isVi) "Xóa bài thất bại" else "Remove failed")
                        }
                    }
                }
            } else null
        )
    }

    private fun toggleTrackLike(track: TrackModel) {
        if (user == null) {
            toast(StringsI18n.of(isVi).signInPromptTitle)
            switchTab(4)
            return
        }
        val targetLiked = !track.liked
        uiScope.launch {
            try {
                val resLiked = MotlyCore.toggleLike(track, targetLiked)
                playbackService?.updateTrackLikedInQueue(track.id, resLiked)
                homeTracks = homeTracks.map { if (it.id == track.id) it.copy(liked = resLiked) else it }
                searchTracksList = searchTracksList.map { if (it.id == track.id) it.copy(liked = resLiked) else it }
                if (resLiked) {
                    if (likesList.none { it.id == track.id }) {
                        likesList = listOf(track.copy(liked = true)) + likesList
                    }
                } else {
                    likesList = likesList.filterNot { it.id == track.id }
                }
                if (currentTab == 0) renderHomeTab()
                renderSearchTab()
                if (currentTab == 2) renderLibraryTab()
            } catch (e: Throwable) {
                toast(e.message ?: "Like toggle failed")
            }
        }
    }

    private fun toggleTrackPin(track: TrackModel) {
        if (pinnedIds.contains(track.id)) {
            uiScope.launch {
                val (entries, bytes) = MotlyCore.unpinOffline(track.id)
                offlineEntries = entries
                offlineBytes = bytes
                syncPinnedIdsToAdapters()
                if (currentTab == 3) renderOfflineTab()
                nowPlayingDialog?.takeIf { it.isShowing }?.let { dlg ->
                    playbackService?.state?.value?.let(dlg::bindSnapshot)
                }
                toast("Removed offline download")
            }
        } else {
            pinTracksOffline(listOf(track))
        }
    }

    private fun pinTracksOffline(tracks: List<TrackModel>) {
        toast(if (isVi) "Đang tải ngoại tuyến ${tracks.size} bài…" else "Downloading ${tracks.size} track(s) offline…")
        uiScope.launch {
            try {
                val (entries, bytes) = MotlyCore.pinOffline(tracks)
                offlineEntries = entries
                offlineBytes = bytes
                syncPinnedIdsToAdapters()
                startOfflineProgressWatch()
            } catch (e: Throwable) {
                toast(e.message ?: "Offline download failed")
            }
        }
    }

    private fun startOfflineProgressWatch() {
        if (offlinePollJob?.isActive == true) return
        offlinePollJob = uiScope.launch {
            repeat(40) {
                delay(1500L)
                val st = try {
                    MotlyCore.getStorageStats()
                } catch (_: Throwable) {
                    return@launch
                }
                storageStats = st
                offlineEntries = st.offlineEntries
                offlineBytes = st.offlineBytes
                adblockBlocked = st.adblockBlocked
                syncPinnedIdsToAdapters()
                updateHeaderBadges()
                if (currentTab == 3) renderOfflineTab()
                if (!st.offlineRunning && st.offlineWaiting == 0) return@launch
            }
        }
    }

    private fun syncPinnedIdsToAdapters() {
        val ids = offlineEntries.mapTo(HashSet()) { it.track.id }
        pinnedIds = ids
        homeTrackAdapter.updatePinnedIds(ids)
        searchTrackAdapter.updatePinnedIds(ids)
        likesAdapter.updatePinnedIds(ids)
        offlineTrackAdapter.updatePinnedIds(ids)
        historyTrackAdapter.updatePinnedIds(ids)
    }

    private fun openAddToPlaylistDialog(track: TrackModel) {
        if (user == null) {
            toast(StringsI18n.of(isVi).signInPromptTitle)
            switchTab(4)
            return
        }
        SheetsAndDialogs.showAddToPlaylistDialog(
            context = this,
            isVietnamese = isVi,
            playlists = playlistsList,
            onPickExisting = { pl ->
                uiScope.launch {
                    try {
                        MotlyCore.addToPlaylist(pl.id, listOf(track.id))
                        toast("Added to ${pl.title}")
                        syncLibraryFromCloud(quiet = true)
                    } catch (e: Throwable) {
                        toast(e.message ?: "Add to playlist failed")
                    }
                }
            },
            onCreateNewWithTrack = {
                SheetsAndDialogs.showCreateOrRenamePlaylistDialog(this, isVi) { title, priv ->
                    uiScope.launch {
                        try {
                            val created = MotlyCore.createPlaylist(title, listOf(track.id), priv).let { pl ->
                                val u = user
                                if (pl.creatorId == null && u != null) {
                                    pl.copy(creatorId = u.id, creator = pl.creator.ifEmpty { u.username })
                                } else pl
                            }
                            playlistsList = listOf(created) + playlistsList
                            if (currentTab == 2) renderLibraryTab()
                            toast("Created ${created.title}")
                        } catch (e: Throwable) {
                            toast(e.message ?: "Create playlist failed")
                        }
                    }
                }
            }
        )
    }

    private fun openPlaylistDetail(playlist: PlaylistModel) {
        val canEdit = playlist.isImported || (user != null && playlist.creatorId != null && playlist.creatorId == user?.id)
        SheetsAndDialogs.showPlaylistDetailSheet(
            context = this,
            scope = uiScope,
            playlist = playlist,
            isVietnamese = isVi,
            activeTrackId = playbackService?.state?.value?.currentTrack?.id ?: 0L,
            pinnedIds = pinnedIds,
            onPlayTracks = { tracks, pos, single -> playTrackBatch(tracks, pos, single) },
            onPinTracks = { tracks -> pinTracksOffline(tracks) },
            onTrackMenu = { tr, remPlId, onTrackRemoved ->
                openTrackMenu(
                    track = tr,
                    removeFromPlaylistId = if (canEdit && !playlist.isImported) remPlId else null,
                    onTrackRemoved = onTrackRemoved
                )
            },
            onSaveImported = if (playlist.isImported) {
                { plToSave ->
                    uiScope.launch {
                        importedPlaylists = MotlyCore.saveImportedPlaylist(plToSave)
                        if (currentTab == 0) renderHomeTab()
                        if (currentTab == 2) renderLibraryTab()
                        toast("Saved imported playlist")
                    }
                }
            } else null,
            onRenamePlaylist = if (canEdit) {
                { pl ->
                    SheetsAndDialogs.showCreateOrRenamePlaylistDialog(
                        this,
                        isVi,
                        initialTitle = pl.title,
                        isRename = true
                    ) { newTitle, _ ->
                        uiScope.launch {
                            try {
                                MotlyCore.renamePlaylist(pl.id, newTitle)
                                if (pl.isImported) {
                                    importedPlaylists = importedPlaylists.map {
                                        if (it.id == pl.id) it.copy(title = newTitle) else it
                                    }
                                } else {
                                    playlistsList = playlistsList.map {
                                        if (it.id == pl.id) it.copy(title = newTitle) else it
                                    }
                                }
                                if (currentTab == 0) renderHomeTab()
                                if (currentTab == 2) renderLibraryTab()
                            } catch (e: Throwable) {
                                toast(e.message ?: "Rename failed")
                            }
                        }
                    }
                }
            } else null,
            onDeletePlaylist = if (canEdit) {
                { pl -> deletePlaylistWithConfirm(pl) }
            } else null
        )
    }

    private fun deletePlaylistWithConfirm(pl: PlaylistModel) {
        if (isFinishing || isDestroyed) return
        val canDelete = pl.isImported || (user != null && pl.creatorId != null && pl.creatorId == user?.id)
        if (!canDelete) {
            toast(
                if (isVi) "Không thể xóa playlist của người khác"
                else "Cannot delete another user's playlist"
            )
            return
        }
        val str = StringsI18n.of(isVi)
        val title = if (isVi) "Xóa playlist?" else "Delete playlist?"
        val message = if (pl.isImported) {
            if (isVi) {
                "Bạn có chắc muốn xóa playlist đã nhập \"${pl.title}\"? Hành động này không thể hoàn tác."
            } else {
                "Remove imported playlist \"${pl.title}\"? This action cannot be undone."
            }
        } else {
            if (isVi) {
                "Bạn có chắc muốn xóa vĩnh viễn \"${pl.title}\" khỏi tài khoản SoundCloud của bạn? Hành động này không thể hoàn tác."
            } else {
                "Permanently delete \"${pl.title}\" from your SoundCloud account? This action cannot be undone."
            }
        }
        SheetsAndDialogs.showConfirmDialog(
            context = this,
            title = title,
            message = message,
            confirmLabel = str.delete,
            cancelLabel = str.cancel,
            destructive = true
        ) {
            uiScope.launch {
                try {
                    val updatedImports = MotlyCore.deletePlaylist(pl.id)
                    if (updatedImports != null) {
                        importedPlaylists = updatedImports
                    } else {
                        playlistsList = playlistsList.filterNot { it.id == pl.id }
                    }
                    if (currentTab == 0) renderHomeTab()
                    if (currentTab == 2) renderLibraryTab()
                    toast(if (isVi) "Đã xóa ${pl.title}" else "Deleted ${pl.title}")
                } catch (e: Throwable) {
                    toast(e.message ?: if (isVi) "Xóa playlist thất bại" else "Delete failed")
                }
            }
        }
    }

    private fun openArtistSheet(userId: Long) {
        SheetsAndDialogs.showArtistProfileSheet(
            context = this,
            scope = uiScope,
            userId = userId,
            isVietnamese = isVi,
            activeTrackId = playbackService?.state?.value?.currentTrack?.id ?: 0L,
            pinnedIds = pinnedIds,
            onPlayTracks = { list, idx -> playTrackBatch(list, idx, false) },
            onOpenPlaylist = { pl -> openPlaylistDetail(pl) },
            onTrackMenu = { tr -> openTrackMenu(tr) },
            onToast = { msg -> toast(msg) }
        )
    }

    private fun openEqualizerSheet() {
        SheetsAndDialogs.showEqualizerSheet(this, config, isVi) { patch ->
            saveConfigPatchQuiet(patch)
        }
    }

    private fun applyAndPersistConfigPatch(patch: JSONObject) {
        uiScope.launch {
            try {
                config = MotlyCore.saveConfigPatch(patch)
                searchSource = config.searchSource
                playbackService?.applyConfig(config)
                val boot = MotlyCore.bootstrap()
                tasteSummary = boot.tasteSummary
                chartGenres = boot.chartGenres
                adblockBlocked = boot.adblockBlocked
                renderAllTabs()
            } catch (e: Throwable) {
                toast(e.message ?: "Failed to save settings")
            }
        }
    }

    private fun saveConfigPatchQuiet(patch: JSONObject) {
        uiScope.launch {
            try {
                config = MotlyCore.saveConfigPatch(patch)
                playbackService?.applyConfig(config)
            } catch (_: Throwable) {
            }
        }
    }

    private fun refreshHistoryAndStatsQuietly() {
        uiScope.launch {
            try {
                val boot = MotlyCore.bootstrap()
                historyEntries = boot.history
                tasteSummary = boot.tasteSummary
                adblockBlocked = boot.adblockBlocked
                updateHeaderBadges()
                if (currentTab == 3) renderOfflineTab()
            } catch (_: Throwable) {
            }
        }
    }

    private fun refreshStorageStatsQuietly() {
        uiScope.launch {
            try {
                val st = MotlyCore.getStorageStats()
                storageStats = st
                offlineEntries = st.offlineEntries
                offlineBytes = st.offlineBytes
                adblockBlocked = st.adblockBlocked
                syncPinnedIdsToAdapters()
                updateHeaderBadges()
                if (currentTab == 3) renderOfflineTab()
                if (currentTab == 4) renderSettingsTab()
            } catch (_: Throwable) {
            }
        }
    }

    private fun readClipboardText(): String {
        val cm = getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager ?: return ""
        val item = cm.primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0) ?: return ""
        return item.coerceToText(this)?.toString()?.trim().orEmpty()
    }

    private fun hideKeyboard(view: View) {
        val imm = getSystemService(Context.INPUT_METHOD_SERVICE) as? InputMethodManager
        imm?.hideSoftInputFromWindow(view.windowToken, 0)
    }

    private fun toast(msg: String) {
        if (msg.isBlank()) return
        Toast.makeText(this, msg, Toast.LENGTH_SHORT).show()
    }
}
