package org.motlysuana.scl.ui

import android.Manifest
import android.content.ClipboardManager
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.ServiceConnection
import android.content.pm.PackageManager
import android.graphics.Color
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
import android.widget.Switch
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
import kotlinx.coroutines.flow.collectLatest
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

    private val uiScope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

    private var playbackService: MediaPlaybackService? = null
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

    // Top-level Views
    private lateinit var headerShieldBadge: TextView
    private lateinit var headerUserPill: TextView
    private lateinit var tabContainer: FrameLayout
    private lateinit var miniPlayerCard: LinearLayout
    private lateinit var miniCover: ImageView
    private lateinit var miniTitle: TextView
    private lateinit var miniSub: TextView
    private lateinit var miniPlayBtn: TextView
    private lateinit var miniNextBtn: TextView
    private lateinit var miniProgress: ProgressBar
    private val navTabViews = ArrayList<TextView>(5)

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
    private val pinnedIds: Set<Long> get() = offlineEntries.map { it.track.id }.toSet()

    private val serviceConnection = object : ServiceConnection {
        override fun onServiceConnected(name: ComponentName?, binder: IBinder?) {
            val svc = (binder as? MediaPlaybackService.LocalBinder)?.service ?: return
            playbackService = svc
            serviceBound = true
            svc.applyConfig(config)
            svc.onHistoryUpdated = { refreshHistoryAndStatsQuietly() }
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
            uiScope.launch {
                svc.state.collectLatest { snap ->
                    onPlaybackSnapshotChanged(snap)
                }
            }
        }

        override fun onServiceDisconnected(name: ComponentName?) {
            serviceBound = false
            playbackService = null
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        MotlyCore.ensureInitialized(applicationContext)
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

    override fun onResume() {
        super.onResume()
        // Immediately check OAuth completion when user returns from browser!
        if (pendingOAuth != null) {
            checkPendingOAuthOnce(showPendingToast = false)
        }
        refreshStorageStatsQuietly()
    }

    override fun onTrimMemory(level: Int) {
        super.onTrimMemory(level)
        ImageLoader.onTrimMemory(level)
    }

    override fun onDestroy() {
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
                // Search track click plays ONLY that 1 song + prefills Anti-Cover Smart Radio!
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

    private fun buildRootHierarchy() {
        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setBackgroundColor(UiColors.BG_DEEP)
            layoutParams = ViewGroup.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT
            )
        }

        // Top App Header
        val topHeader = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(16), dp(12), dp(16), dp(10))
            setBackgroundColor(UiColors.BG_DEEP)
        }
        val logo = ImageView(this).apply {
            setImageResource(R.drawable.app_logo)
            layoutParams = LinearLayout.LayoutParams(dp(30), dp(30))
            scaleType = ImageView.ScaleType.FIT_CENTER
            clipRoundedCorners(8)
        }
        val brandTv = TextView(this).apply {
            text = "MotlySCL"
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 18.5f)
            setTextColor(UiColors.TEXT_PRIMARY)
            paint.isFakeBoldText = true
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f).apply {
                marginStart = dp(10)
            }
        }
        headerShieldBadge = TextView(this).apply {
            text = "🛡 0"
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 11f)
            paint.isFakeBoldText = true
            setTextColor(UiColors.ACCENT_EMERALD)
            setPadding(dp(9), dp(4), dp(9), dp(4))
            background = glassCardBackground(this@MainActivity, UiColors.ACCENT_EMERALD_SOFT, 0, 999, 0)
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            ).apply { marginEnd = dp(8) }
            setOnClickListener { switchTab(4) }
        }
        headerUserPill = TextView(this).apply {
            text = "Sign In"
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 11.5f)
            paint.isFakeBoldText = true
            setTextColor(UiColors.TEXT_PRIMARY)
            setPadding(dp(11), dp(5), dp(11), dp(5))
            background = glassCardBackground(this@MainActivity, UiColors.BG_CARD, UiColors.STROKE_SUBTLE, 999)
            setOnClickListener { switchTab(4) }
        }
        topHeader.addView(logo)
        topHeader.addView(brandTv)
        topHeader.addView(headerShieldBadge)
        topHeader.addView(headerUserPill)
        root.addView(topHeader)

        // Center Tab Host
        tabContainer = FrameLayout(this).apply {
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                0,
                1f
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
            setPadding(dp(14), dp(6), dp(14), dp(24))
        }
        settingsScroll = ScrollView(this).apply {
            visibility = View.GONE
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
        root.addView(tabContainer)

        // Floating Mini-Player Bar
        miniPlayerCard = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            visibility = View.GONE
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            ).apply {
                marginStart = dp(10)
                marginEnd = dp(10)
                bottomMargin = dp(6)
            }
            background = glassCardBackground(this@MainActivity, UiColors.BG_GLASS, UiColors.STROKE_ACTIVE, 16)
            setOnClickListener { openNowPlayingDialog() }
        }
        val miniRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(10), dp(8), dp(8), dp(6))
        }
        miniCover = ImageView(this).apply {
            layoutParams = LinearLayout.LayoutParams(dp(44), dp(44))
            scaleType = ImageView.ScaleType.CENTER_CROP
            setBackgroundColor(UiColors.BG_CARD_ELEVATED)
            clipRoundedCorners(10)
        }
        val miniTextCol = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f).apply {
                marginStart = dp(10)
                marginEnd = dp(6)
            }
        }
        miniTitle = TextView(this).apply {
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 13.5f)
            setTextColor(UiColors.TEXT_PRIMARY)
            paint.isFakeBoldText = true
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
        }
        miniSub = TextView(this).apply {
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 11.5f)
            setTextColor(UiColors.TEXT_SECONDARY)
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
        }
        miniTextCol.addView(miniTitle)
        miniTextCol.addView(miniSub)

        miniPlayBtn = TextView(this).apply {
            text = "▶"
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 18f)
            setTextColor(Color.WHITE)
            gravity = Gravity.CENTER
            layoutParams = LinearLayout.LayoutParams(dp(38), dp(38)).apply { marginEnd = dp(4) }
            background = solidAccentButtonBg(this@MainActivity, UiColors.ACCENT_ORANGE, 999)
            setOnClickListener { playbackService?.togglePlayPause() }
        }
        miniNextBtn = TextView(this).apply {
            text = "⏭"
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 18f)
            setTextColor(UiColors.TEXT_PRIMARY)
            gravity = Gravity.CENTER
            layoutParams = LinearLayout.LayoutParams(dp(38), dp(38))
            setOnClickListener { playbackService?.skipToNext(userInitiated = true) }
        }

        miniRow.addView(miniCover)
        miniRow.addView(miniTextCol)
        miniRow.addView(miniPlayBtn)
        miniRow.addView(miniNextBtn)

        miniProgress = ProgressBar(this, null, android.R.attr.progressBarStyleHorizontal).apply {
            max = 1000
            progress = 0
            layoutParams = LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(3)).apply {
                marginStart = dp(12)
                marginEnd = dp(12)
                bottomMargin = dp(2)
            }
        }
        miniPlayerCard.addView(miniRow)
        miniPlayerCard.addView(miniProgress)
        root.addView(miniPlayerCard)

        // Bottom 5-Tab Navigation Bar
        val bottomNav = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setBackgroundColor(0xFF0E111A.toInt())
            setPadding(dp(4), dp(6), dp(4), dp(8))
        }
        val icons = listOf("⌂", "⌕", "♫", "⬇", "⚙")
        for (i in 0 until 5) {
            val itemTv = TextView(this).apply {
                gravity = Gravity.CENTER
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 11.5f)
                layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
                setPadding(dp(4), dp(4), dp(4), dp(4))
                text = icons[i]
                setOnClickListener { switchTab(i) }
            }
            navTabViews.add(itemTv)
            bottomNav.addView(itemTv)
        }
        root.addView(bottomNav)

        setContentView(root)
        renderAllTabs()
    }

    private fun switchTab(idx: Int) {
        currentTab = idx.coerceIn(0, 4)
        homeRoot.visibility = if (currentTab == 0) View.VISIBLE else View.GONE
        searchRoot.visibility = if (currentTab == 1) View.VISIBLE else View.GONE
        libraryRoot.visibility = if (currentTab == 2) View.VISIBLE else View.GONE
        offlineRoot.visibility = if (currentTab == 3) View.VISIBLE else View.GONE
        settingsScroll.visibility = if (currentTab == 4) View.VISIBLE else View.GONE
        updateNavVisuals()

        if (currentTab == 2 && user != null && likesList.isEmpty() && playlistsList.isEmpty()) {
            syncLibraryFromCloud(quiet = true)
        } else if (currentTab == 3 || currentTab == 4) {
            refreshStorageStatsQuietly()
        }
    }

    private fun updateNavVisuals() {
        val str = StringsI18n.of(isVi)
        val labels = listOf(str.tabHome, str.tabSearch, str.tabLibrary, str.tabOffline, str.tabSettings)
        val icons = listOf("⌂", "⌕", "♫", "⬇", "⚙")
        for (i in 0 until navTabViews.size) {
            val active = i == currentTab
            navTabViews[i].apply {
                text = "${icons[i]}\n${labels[i]}"
                setTextColor(if (active) UiColors.ACCENT_ORANGE else UiColors.TEXT_SECONDARY)
                paint.isFakeBoldText = active
            }
        }
    }

    private fun updateHeaderBadges() {
        headerShieldBadge.text = "🛡 $adblockBlocked"
        headerShieldBadge.visibility = if (config.adblockEnabled) View.VISIBLE else View.GONE
        val u = user
        if (u != null) {
            headerUserPill.text = if (u.isGoPlus) "★ ${u.username}" else u.username
            headerUserPill.setTextColor(UiColors.ACCENT_ORANGE)
        } else {
            headerUserPill.text = if (isVi) "Đăng nhập" else "Sign In"
            headerUserPill.setTextColor(UiColors.TEXT_PRIMARY)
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
            setPadding(dp(14), dp(4), dp(14), dp(6))
        }

        // Smart Radio For You Hero Card
        val heroCard = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(16), dp(14), dp(16), dp(14))
            background = heroGradientBackground(this@MainActivity, 18)
        }
        heroCard.addView(TextView(this).apply {
            text = "✦ ${str.smartRadioTitle}"
            setTextColor(UiColors.TEXT_PRIMARY)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 17.5f)
            paint.isFakeBoldText = true
        })
        heroCard.addView(TextView(this).apply {
            text = tasteSummary.heroSubtitle.ifEmpty { str.smartRadioSubDefault }
            setTextColor(UiColors.TEXT_SECONDARY)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 12.5f)
            setPadding(0, dp(4), 0, dp(10))
        })
        heroCard.addView(makePrimaryButton(this, str.startSmartMix) {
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
        listOf(str.homeCharts, str.homeStream, str.homeImport).forEachIndexed { idx, label ->
            secRow.addView(makeChipTextView(this, label, homeSection == idx) {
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
            // Trending | Newest + Genre selector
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
            // Spotify & YouTube Importer View
            val impBox = LinearLayout(this).apply {
                orientation = LinearLayout.VERTICAL
                setPadding(dp(14), dp(2), dp(14), dp(10))
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT,
                    0,
                    1f
                )
            }
            val impCard = LinearLayout(this).apply {
                orientation = LinearLayout.VERTICAL
                setPadding(dp(14), dp(12), dp(14), dp(12))
                background = glassCardBackground(this@MainActivity, UiColors.BG_CARD, UiColors.STROKE_SUBTLE, 16)
            }
            impCard.addView(TextView(this).apply {
                text = str.importCardTitle
                setTextColor(UiColors.TEXT_PRIMARY)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 15f)
                paint.isFakeBoldText = true
            })
            impCard.addView(TextView(this).apply {
                text = str.importCardSub
                setTextColor(UiColors.TEXT_SECONDARY)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
                setPadding(0, dp(4), 0, dp(8))
            })
            val urlInput = EditText(this).apply {
                hint = str.importHint
                setHintTextColor(UiColors.TEXT_MUTED)
                setTextColor(UiColors.TEXT_PRIMARY)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 13.5f)
                setSingleLine(true)
                background = glassCardBackground(this@MainActivity, UiColors.BG_SURFACE, UiColors.STROKE_SUBTLE, 12)
                setPadding(dp(12), dp(10), dp(12), dp(10))
            }
            impCard.addView(urlInput)
            impCard.addView(makePrimaryButton(this, str.pasteAndImport) {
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
                ).apply { topMargin = dp(8) }
            })
            impBox.addView(impCard)

            impBox.addView(TextView(this).apply {
                text = str.savedImportsTitle
                setTextColor(UiColors.TEXT_PRIMARY)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 14.5f)
                paint.isFakeBoldText = true
                setPadding(dp(2), dp(12), dp(2), dp(6))
            })

            if (importedPlaylists.isEmpty()) {
                impBox.addView(TextView(this).apply {
                    text = str.noSavedImports
                    setTextColor(UiColors.TEXT_SECONDARY)
                    setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f)
                    setPadding(dp(4), dp(8), dp(4), dp(8))
                })
            } else {
                homeImportedAdapter.submit(importedPlaylists)
                val rv = RecyclerView(this).apply {
                    layoutManager = LinearLayoutManager(this@MainActivity)
                    adapter = homeImportedAdapter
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

        // Charts / Stream Track List
        homeTrackAdapter.submit(
            homeTracks,
            playbackService?.state?.value?.currentTrack?.id ?: 0L,
            pinnedIds
        )
        val rv = RecyclerView(this).apply {
            layoutManager = LinearLayoutManager(this@MainActivity)
            adapter = homeTrackAdapter
            if (ImageLoader.lowSpecMode) itemAnimator = null
            setPadding(dp(14), 0, dp(14), dp(6))
            clipToPadding = false
            layoutParams = LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f)
        }
        homeRoot.addView(rv)

        if (homeLoading || homeNextHref != null) {
            val moreBtn = makeChipTextView(
                this,
                if (homeLoading) str.loading else str.loadMore,
                false
            ) {
                if (!homeLoading && homeNextHref != null) loadHomeFeed(reset = false)
            }.apply {
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply {
                    gravity = Gravity.CENTER_HORIZONTAL
                    bottomMargin = dp(6)
                }
            }
            homeRoot.addView(moreBtn)
        }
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
        val str = StringsI18n.of(isVi)
        searchRoot.removeAllViews()

        val topBox = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(14), dp(4), dp(14), dp(6))
        }

        // Vietnamese IME Search Input + Paste Link
        val barRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            background = glassCardBackground(this@MainActivity, UiColors.BG_CARD, UiColors.STROKE_SUBTLE, 14)
            setPadding(dp(12), dp(4), dp(6), dp(4))
        }
        val searchInput = EditText(this).apply {
            setText(searchQuery)
            setSelection(searchQuery.length)
            hint = str.searchHint
            setHintTextColor(UiColors.TEXT_MUTED)
            setTextColor(UiColors.TEXT_PRIMARY)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
            inputType = InputType.TYPE_CLASS_TEXT
            imeOptions = EditorInfo.IME_ACTION_SEARCH
            background = null
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
            setOnEditorActionListener { v, actionId, _ ->
                if (actionId == EditorInfo.IME_ACTION_SEARCH || actionId == EditorInfo.IME_ACTION_DONE) {
                    searchQuery = text?.toString()?.trim().orEmpty()
                    hideKeyboard(v)
                    triggerSearchOrLink(reset = true)
                    true
                } else false
            }
        }
        val pasteBtn = makeChipTextView(this, str.pasteLink, false) {
            val clip = readClipboardText()
            if (clip.isNotEmpty()) {
                searchQuery = clip
                searchInput.setText(clip)
                hideKeyboard(searchInput)
                triggerSearchOrLink(reset = true)
            }
        }.apply {
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            ).apply { marginEnd = dp(4) }
        }
        val goBtn = TextView(this).apply {
            text = "⌕"
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 18f)
            setTextColor(Color.WHITE)
            gravity = Gravity.CENTER
            layoutParams = LinearLayout.LayoutParams(dp(36), dp(36))
            background = solidAccentButtonBg(this@MainActivity, UiColors.ACCENT_ORANGE, 10)
            setOnClickListener {
                searchQuery = searchInput.text?.toString()?.trim().orEmpty()
                hideKeyboard(searchInput)
                triggerSearchOrLink(reset = true)
            }
        }
        barRow.addView(searchInput)
        barRow.addView(pasteBtn)
        barRow.addView(goBtn)
        topBox.addView(barRow)

        // Source & Mode Chips
        val chipsScroll = HorizontalScrollView(this).apply {
            isHorizontalScrollBarEnabled = false
            setPadding(0, dp(8), 0, dp(4))
        }
        val chipsRow = LinearLayout(this).apply { orientation = LinearLayout.HORIZONTAL }

        if (searchMode != 2) {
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

        listOf(str.modeTracks, str.modePlaylists, str.modeArtists).forEachIndexed { idx, lbl ->
            chipsRow.addView(makeChipTextView(this, lbl, searchMode == idx) {
                searchMode = idx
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
        searchRoot.addView(topBox)

        val isEmptyResult = when (searchMode) {
            0 -> searchTracksList.isEmpty()
            1 -> searchPlaylistsList.isEmpty()
            else -> searchUsersList.isEmpty()
        }

        if (isEmptyResult) {
            val emptyCol = LinearLayout(this).apply {
                orientation = LinearLayout.VERTICAL
                gravity = Gravity.CENTER
                setPadding(dp(28), dp(40), dp(28), dp(40))
                layoutParams = LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f)
            }
            emptyCol.addView(TextView(this).apply {
                text = if (searchLoading) str.loading else str.searchEmptyTitle
                setTextColor(UiColors.TEXT_PRIMARY)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 16.5f)
                paint.isFakeBoldText = true
                gravity = Gravity.CENTER
            })
            if (!searchLoading) {
                emptyCol.addView(TextView(this).apply {
                    text = str.searchEmptySub
                    setTextColor(UiColors.TEXT_SECONDARY)
                    setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f)
                    gravity = Gravity.CENTER
                    setPadding(0, dp(6), 0, 0)
                })
            }
            searchRoot.addView(emptyCol)
            return
        }

        val rv = RecyclerView(this).apply {
            layoutManager = LinearLayoutManager(this@MainActivity)
            if (ImageLoader.lowSpecMode) itemAnimator = null
            setPadding(dp(14), 0, dp(14), dp(6))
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
        searchRoot.addView(rv)

        if (searchLoading || searchHasMore) {
            searchRoot.addView(makeChipTextView(
                this,
                if (searchLoading) str.loading else str.loadMore,
                false
            ) {
                if (!searchLoading && searchHasMore) triggerSearchOrLink(reset = false)
            }.apply {
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply {
                    gravity = Gravity.CENTER_HORIZONTAL
                    bottomMargin = dp(6)
                }
            })
        }
    }

    private fun triggerSearchOrLink(reset: Boolean) {
        val q = searchQuery.trim()
        if (q.isEmpty()) return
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
        if (currentTab == 1) renderSearchTab()

        uiScope.launch {
            try {
                when (searchMode) {
                    0 -> {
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
            } catch (e: Throwable) {
                toast(e.message ?: "Search failed")
            } finally {
                searchLoading = false
                if (currentTab == 1) renderSearchTab()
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
            setPadding(dp(14), dp(4), dp(14), dp(8))
        }

        val subRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }
        subRow.addView(makeChipTextView(this, "${str.libLikes} (${likesList.size})", librarySubTab == 0) {
            librarySubTab = 0
            renderLibraryTab()
        }.apply {
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            ).apply { marginEnd = dp(8) }
        })
        subRow.addView(makeChipTextView(
            this,
            "${str.libPlaylists} (${playlistsList.size + importedPlaylists.size})",
            librarySubTab == 1
        ) {
            librarySubTab = 1
            renderLibraryTab()
        }.apply {
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            ).apply { marginEnd = dp(8) }
        })
        val spacer = View(this).apply {
            layoutParams = LinearLayout.LayoutParams(0, 1, 1f)
        }
        subRow.addView(spacer)
        subRow.addView(makeChipTextView(this, "↻", false) {
            syncLibraryFromCloud(quiet = false)
        })
        headerBox.addView(subRow)

        if (librarySubTab == 0) {
            if (user == null && likesList.isEmpty()) {
                libraryRoot.addView(headerBox)
                libraryRoot.addView(buildSignInBanner(str.signInPromptTitle, str.signInPromptSub))
                return
            }

            val filterInput = EditText(this).apply {
                setText(likesFilter)
                setSelection(likesFilter.length)
                hint = str.filterLikesHint
                setHintTextColor(UiColors.TEXT_MUTED)
                setTextColor(UiColors.TEXT_PRIMARY)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 13.5f)
                setSingleLine(true)
                background = glassCardBackground(this@MainActivity, UiColors.BG_CARD, UiColors.STROKE_SUBTLE, 12)
                setPadding(dp(12), dp(8), dp(12), dp(8))
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply { topMargin = dp(8) }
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
            headerBox.addView(filterInput)

            val actionsRow = LinearLayout(this).apply {
                orientation = LinearLayout.HORIZONTAL
                setPadding(0, dp(8), 0, 0)
            }
            actionsRow.addView(makeChipTextView(this, "▶ ${str.playAll}", true) {
                val list = filteredLikes()
                if (list.isNotEmpty()) playTrackBatch(list, 0, false)
            }.apply {
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply { marginEnd = dp(6) }
            })
            actionsRow.addView(makeChipTextView(this, "⇄ ${str.shuffle}", false) {
                val list = filteredLikes()
                if (list.isNotEmpty()) playTrackBatch(list.shuffled(), 0, false)
            }.apply {
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply { marginEnd = dp(6) }
            })
            actionsRow.addView(makeChipTextView(this, "⬇ ${str.downloadAllOffline}", false) {
                val list = filteredLikes()
                if (list.isNotEmpty()) pinTracksOffline(list)
            })
            headerBox.addView(actionsRow)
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
                setPadding(dp(14), 0, dp(14), dp(8))
                clipToPadding = false
                layoutParams = LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f)
            }
            libraryRoot.addView(rv)

            if (likesNextHref != null) {
                libraryRoot.addView(makeChipTextView(this, str.loadMore, false) {
                    loadMoreLikes()
                }.apply {
                    layoutParams = LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.WRAP_CONTENT,
                        ViewGroup.LayoutParams.WRAP_CONTENT
                    ).apply {
                        gravity = Gravity.CENTER_HORIZONTAL
                        bottomMargin = dp(6)
                    }
                })
            }
        } else {
            // Playlists sub-tab
            val btnRow = LinearLayout(this).apply {
                orientation = LinearLayout.HORIZONTAL
                setPadding(0, dp(8), 0, 0)
            }
            btnRow.addView(makeChipTextView(this, str.newPlaylist, true) {
                if (user == null) {
                    toast(str.signInPromptTitle)
                    switchTab(4)
                } else {
                    SheetsAndDialogs.showCreateOrRenamePlaylistDialog(this, isVi) { title, priv ->
                        uiScope.launch {
                            try {
                                val created = MotlyCore.createPlaylist(title, emptyList(), priv)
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
                libraryRoot.addView(buildSignInBanner(str.signInPromptTitle, str.signInPromptSub))
                return
            }

            playlistsAdapter.submit(combined)
            val rv = RecyclerView(this).apply {
                layoutManager = LinearLayoutManager(this@MainActivity)
                adapter = playlistsAdapter
                if (ImageLoader.lowSpecMode) itemAnimator = null
                setPadding(dp(14), 0, dp(14), dp(8))
                clipToPadding = false
                layoutParams = LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f)
            }
            libraryRoot.addView(rv)
        }
    }

    private fun buildSignInBanner(title: String, sub: String): View = LinearLayout(this).apply {
        orientation = LinearLayout.VERTICAL
        gravity = Gravity.CENTER
        setPadding(dp(28), dp(36), dp(28), dp(36))
        addView(TextView(this@MainActivity).apply {
            text = title
            setTextColor(UiColors.TEXT_PRIMARY)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 16f)
            paint.isFakeBoldText = true
            gravity = Gravity.CENTER
        })
        addView(TextView(this@MainActivity).apply {
            text = sub
            setTextColor(UiColors.TEXT_SECONDARY)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f)
            gravity = Gravity.CENTER
            setPadding(0, dp(6), 0, dp(14))
        })
        addView(makePrimaryButton(this@MainActivity, StringsI18n.of(isVi).signInBrowserBtn) {
            switchTab(4)
            beginBrowserOAuthLogin(fallbackOnly = false)
        })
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

    private fun loadMoreLikes() {
        val next = likesNextHref ?: return
        uiScope.launch {
            try {
                val (more, nextHref) = MotlyCore.fetchLikes(next)
                likesList = likesList + more
                likesNextHref = nextHref
                if (currentTab == 2) renderLibraryTab()
            } catch (e: Throwable) {
                toast(e.message ?: "Failed to load more likes")
            }
        }
    }

    // ── TAB 3: OFFLINE & HISTORY ─────────────────────────────────────────────

    private fun renderOfflineTab() {
        val str = StringsI18n.of(isVi)
        offlineRoot.removeAllViews()

        val topBox = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(14), dp(4), dp(14), dp(8))
        }

        val tabsRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }
        tabsRow.addView(makeChipTextView(
            this,
            "${str.offlinePinnedTab} (${offlineEntries.size})",
            offlineSubTab == 0
        ) {
            offlineSubTab = 0
            renderOfflineTab()
        }.apply {
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            ).apply { marginEnd = dp(8) }
        })
        tabsRow.addView(makeChipTextView(
            this,
            "${str.historyRecentTab} (${historyEntries.size})",
            offlineSubTab == 1
        ) {
            offlineSubTab = 1
            renderOfflineTab()
        })
        topBox.addView(tabsRow)

        val statsBanner = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(12), dp(10), dp(12), dp(10))
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            ).apply { topMargin = dp(8) }
            background = glassCardBackground(this@MainActivity, UiColors.BG_CARD, UiColors.STROKE_SUBTLE, 14)
        }
        val st = storageStats
        val dlText = if (st?.offlineRunning == true) {
            " · Downloading (${st.offlineWaiting} queued)…"
        } else ""
        statsBanner.addView(TextView(this).apply {
            text = "${offlineEntries.size} tracks · ${StringsI18n.formatMb(offlineBytes)}$dlText"
            setTextColor(UiColors.ACCENT_EMERALD)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 12.5f)
            paint.isFakeBoldText = true
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
        })

        if (offlineSubTab == 0 && offlineEntries.isNotEmpty()) {
            statsBanner.addView(makeChipTextView(this, "▶ ${str.playAll}", true) {
                playTrackBatch(offlineEntries.map { it.track }, 0, false)
            }.apply {
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply { marginEnd = dp(6) }
            })
            statsBanner.addView(makeChipTextView(this, str.removeAllOffline, false) {
                uiScope.launch {
                    MotlyCore.unpinAllOffline()
                    offlineEntries = emptyList()
                    offlineBytes = 0L
                    syncPinnedIdsToAdapters()
                    renderOfflineTab()
                }
            })
        } else if (offlineSubTab == 1 && historyEntries.isNotEmpty()) {
            statsBanner.addView(makeChipTextView(this, str.clearHistory, false) {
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
                val empty = LinearLayout(this).apply {
                    orientation = LinearLayout.VERTICAL
                    gravity = Gravity.CENTER
                    setPadding(dp(28), dp(40), dp(28), dp(40))
                }
                empty.addView(TextView(this).apply {
                    text = str.offlineEmptyTitle
                    setTextColor(UiColors.TEXT_PRIMARY)
                    setTextSize(TypedValue.COMPLEX_UNIT_SP, 16f)
                    paint.isFakeBoldText = true
                    gravity = Gravity.CENTER
                })
                empty.addView(TextView(this).apply {
                    text = str.offlineEmptySub
                    setTextColor(UiColors.TEXT_SECONDARY)
                    setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f)
                    gravity = Gravity.CENTER
                    setPadding(0, dp(6), 0, 0)
                })
                offlineRoot.addView(empty)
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
                setPadding(dp(14), 0, dp(14), dp(8))
                clipToPadding = false
                layoutParams = LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f)
            }
            offlineRoot.addView(rv)
        } else {
            if (historyEntries.isEmpty()) {
                offlineRoot.addView(TextView(this).apply {
                    text = str.historyEmptyTitle
                    setTextColor(UiColors.TEXT_SECONDARY)
                    setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
                    gravity = Gravity.CENTER
                    setPadding(dp(24), dp(40), dp(24), dp(40))
                })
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
                setPadding(dp(14), 0, dp(14), dp(8))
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

        fun makeCard(title: String): LinearLayout = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(16), dp(14), dp(16), dp(14))
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            ).apply { bottomMargin = dp(10) }
            background = glassCardBackground(this@MainActivity, UiColors.BG_CARD, UiColors.STROKE_SUBTLE, 16)
            addView(TextView(this@MainActivity).apply {
                text = title
                setTextColor(UiColors.TEXT_PRIMARY)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 15.5f)
                paint.isFakeBoldText = true
                setPadding(0, 0, 0, dp(8))
            })
        }

        fun makeSwitchRow(label: String, checked: Boolean, onChange: (Boolean) -> Unit): Switch =
            Switch(this).apply {
                text = label
                setTextColor(UiColors.TEXT_PRIMARY)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 13.5f)
                isChecked = checked
                setPadding(0, dp(6), 0, dp(6))
                setOnCheckedChangeListener { _, isChecked -> onChange(isChecked) }
            }

        // 1. Language Card (Instant Bilingual Switch)
        val langCard = makeCard(str.settingsLangTitle)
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
        val accCard = makeCard(str.settingsAccountTitle)
        val u = user
        if (u != null) {
            val profRow = LinearLayout(this).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
                setPadding(0, dp(4), 0, dp(10))
            }
            val av = ImageView(this).apply {
                layoutParams = LinearLayout.LayoutParams(dp(48), dp(48))
                scaleType = ImageView.ScaleType.CENTER_CROP
                clipRoundedCorners(24)
            }
            ImageLoader.loadInto(av, u.avatarUrl, 144, R.drawable.app_logo)
            val col = LinearLayout(this).apply {
                orientation = LinearLayout.VERTICAL
                layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f).apply {
                    marginStart = dp(12)
                }
            }
            col.addView(TextView(this).apply {
                text = u.username
                setTextColor(UiColors.TEXT_PRIMARY)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 15f)
                paint.isFakeBoldText = true
            })
            val planText = u.subscriptionPlan ?: if (u.isGoPlus) "SoundCloud Go+" else "Standard"
            val modeText = if (config.hasDirectToken) "Direct api-v2" else (config.oauthApiHost ?: "OAuth")
            col.addView(TextView(this).apply {
                text = "$planText · $modeText"
                setTextColor(UiColors.ACCENT_EMERALD)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
            })
            profRow.addView(av)
            profRow.addView(col)
            accCard.addView(profRow)

            val btnsRow = LinearLayout(this).apply { orientation = LinearLayout.HORIZONTAL }
            btnsRow.addView(makeChipTextView(this, str.syncLibraryBtn, true) {
                syncLibraryFromCloud(quiet = false)
            }.apply {
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply { marginEnd = dp(8) }
            })
            btnsRow.addView(makeChipTextView(this, str.signOutBtn, false) {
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
            accCard.addView(makePrimaryButton(this, str.signInBrowserBtn) {
                beginBrowserOAuthLogin(fallbackOnly = false)
            }.apply {
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply { bottomMargin = dp(8) }
            })

            accCard.addView(makeChipTextView(this, str.signInBackupBtn, false) {
                beginBrowserOAuthLogin(fallbackOnly = true)
            }.apply {
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply { bottomMargin = dp(8) }
            })

            if (pendingOAuth != null) {
                accCard.addView(TextView(this).apply {
                    text = str.waitingBrowser
                    setTextColor(UiColors.ACCENT_SKY)
                    setTextSize(TypedValue.COMPLEX_UNIT_SP, 12.5f)
                    setPadding(0, dp(2), 0, dp(6))
                })
                accCard.addView(makeChipTextView(this, str.checkLoginNow, true) {
                    checkPendingOAuthOnce(showPendingToast = true)
                }.apply {
                    layoutParams = LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.WRAP_CONTENT,
                        ViewGroup.LayoutParams.WRAP_CONTENT
                    ).apply { bottomMargin = dp(8) }
                })
            }

            val tokInput = EditText(this).apply {
                hint = str.tokenPasteHint
                setHintTextColor(UiColors.TEXT_MUTED)
                setTextColor(UiColors.TEXT_PRIMARY)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f)
                setSingleLine(true)
                background = glassCardBackground(this@MainActivity, UiColors.BG_SURFACE, UiColors.STROKE_SUBTLE, 10)
                setPadding(dp(12), dp(9), dp(12), dp(9))
            }
            accCard.addView(tokInput)
            accCard.addView(makeChipTextView(this, str.signInTokenBtn, false) {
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
                ).apply { topMargin = dp(6) }
            })
        }
        settingsRoot.addView(accCard)

        // 3. Smart Crossfade, Speed/Pitch & Equalizer Card
        val dspCard = makeCard(str.dspCardTitle)
        dspCard.addView(makeSwitchRow(str.smartCrossfadeLabel, config.smartCrossfade) { on ->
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
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply { marginEnd = dp(6) }
            })
        }
        xfScroll.addView(xfRow)
        dspCard.addView(xfScroll)

        // Speed & Pitch Presets
        val spdRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(0, dp(2), 0, dp(6))
        }
        listOf(
            "Normal 1.0×" to (1.0f to false),
            "Nightcore 1.25×" to (1.25f to false),
            "Slowed 0.85×" to (0.85f to false)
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
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply { marginEnd = dp(6) }
            })
        }
        dspCard.addView(spdRow)

        dspCard.addView(makeSwitchRow(str.keepPitchLabel, config.keepPitch) { on ->
            applyAndPersistConfigPatch(JSONObject().put("keep_pitch", on))
        })
        dspCard.addView(makeSwitchRow(str.preferHqLabel, config.preferHq) { on ->
            applyAndPersistConfigPatch(JSONObject().put("prefer_hq", on))
        })
        dspCard.addView(makeSwitchRow(str.autoplayRadioLabel, config.autoplayRadio) { on ->
            applyAndPersistConfigPatch(JSONObject().put("autoplay_radio", on))
        })

        val eqBtnRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(0, dp(8), 0, dp(4))
        }
        eqBtnRow.addView(makePrimaryButton(this, str.openEqBtn) {
            openEqualizerSheet()
        }.apply {
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            ).apply { marginEnd = dp(8) }
        })
        eqBtnRow.addView(makeChipTextView(this, str.resetTasteBtn, false) {
            uiScope.launch {
                tasteSummary = MotlyCore.resetTaste()
                renderSettingsTab()
                toast("Taste profile reset")
            }
        })
        dspCard.addView(eqBtnRow)

        if (tasteSummary.settingsSubtitle.isNotEmpty()) {
            dspCard.addView(TextView(this).apply {
                text = tasteSummary.settingsSubtitle
                setTextColor(UiColors.TEXT_SECONDARY)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
                setPadding(0, dp(4), 0, 0)
            })
        }
        settingsRoot.addView(dspCard)

        // 4. Native Ad & Promo Shield Card
        val adCard = makeCard(str.adblockCardTitle)
        adCard.addView(TextView(this).apply {
            text = "${str.blockedCountPrefix} $adblockBlocked"
            setTextColor(UiColors.ACCENT_EMERALD)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f)
            paint.isFakeBoldText = true
            setPadding(0, 0, 0, dp(4))
        })
        adCard.addView(makeSwitchRow(str.adblockEnableLabel, config.adblockEnabled) { on ->
            applyAndPersistConfigPatch(JSONObject().put("adblock_enabled", on))
        })
        adCard.addView(makeSwitchRow(str.hidePreviewsLabel, config.hidePreviewTracks) { on ->
            applyAndPersistConfigPatch(JSONObject().put("hide_preview_tracks", on))
        })
        settingsRoot.addView(adCard)

        // 5. Low-Spec Budget Phone Card
        val lowCard = makeCard(str.lowSpecTitle)
        lowCard.addView(TextView(this).apply {
            text = str.lowSpecSub
            setTextColor(UiColors.TEXT_SECONDARY)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
        })
        lowCard.addView(makeSwitchRow(str.lowSpecTitle, config.lowSpec) { on ->
            applyAndPersistConfigPatch(JSONObject().put("low_spec", on))
            if (on) ImageLoader.onTrimMemory(TRIM_MEMORY_RUNNING_LOW)
        })
        settingsRoot.addView(lowCard)

        // 6. Cache & Storage Card
        val stCard = makeCard(str.storageCardTitle)
        val cBytes = storageStats?.cacheBytes ?: 0L
        val cTracks = storageStats?.cacheTracks ?: 0
        stCard.addView(TextView(this).apply {
            text = "Streaming Cache: ${StringsI18n.formatMb(cBytes)} ($cTracks tracks) · Offline: ${StringsI18n.formatMb(offlineBytes)} (${offlineEntries.size} tracks)"
            setTextColor(UiColors.TEXT_SECONDARY)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 12.5f)
            setPadding(0, 0, 0, dp(8))
        })
        val limRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(0, 0, 0, dp(8))
        }
        listOf(100L, 250L, 500L, 1024L).forEach { mb ->
            limRow.addView(makeChipTextView(this, "$mb MB", config.audioCacheLimitMb == mb) {
                applyAndPersistConfigPatch(JSONObject().put("audio_cache_limit_mb", mb))
            }.apply {
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply { marginEnd = dp(6) }
            })
        }
        stCard.addView(limRow)
        stCard.addView(makeChipTextView(this, str.clearCacheBtn, false) {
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
        svc.playQueue(tracks, startIndex, prefillSmartRadioForSingle = singleSmartRadio)
    }

    private fun onPlaybackSnapshotChanged(snap: PlaybackSnapshot) {
        val cur = snap.currentTrack
        if (cur == null) {
            miniPlayerCard.visibility = View.GONE
        } else {
            miniPlayerCard.visibility = View.VISIBLE
            miniTitle.text = cur.title
            val badge = snap.qualityBadge.takeIf { it.isNotEmpty() }?.let { " · $it" } ?: ""
            miniSub.text = "${cur.artist}$badge"
            miniPlayBtn.text = if (snap.isPlaying) "⏸" else "▶"
            val prog = if (snap.durationMs > 0L) {
                ((snap.positionMs * 1000L) / snap.durationMs).toInt().coerceIn(0, 1000)
            } else 0
            miniProgress.progress = prog
            ImageLoader.loadInto(miniCover, cur.artworkUrl, 128, R.drawable.app_logo)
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

    private fun openTrackMenu(track: TrackModel, removeFromPlaylistId: Long? = null) {
        val isPinned = pinnedIds.contains(track.id)
        SheetsAndDialogs.showTrackOptionsSheet(
            context = this,
            track = track,
            isVietnamese = isVi,
            isPinned = isPinned,
            removableLabel = if (removeFromPlaylistId != null) StringsI18n.of(isVi).removeTrackAction else null,
            onPlayNext = { playbackService?.playNext(track) },
            onAddToQueue = { playbackService?.addToQueue(track) },
            onToggleLike = { toggleTrackLike(track) },
            onTogglePin = { toggleTrackPin(track) },
            onAddToPlaylist = { openAddToPlaylistDialog(track) },
            onOpenArtist = { aid -> openArtistSheet(aid) },
            onRemove = if (removeFromPlaylistId != null) {
                {
                    uiScope.launch {
                        try {
                            MotlyCore.removeFromPlaylist(removeFromPlaylistId, track.id)
                            syncLibraryFromCloud(quiet = true)
                            toast("Removed from playlist")
                        } catch (e: Throwable) {
                            toast(e.message ?: "Remove failed")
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
                if (currentTab == 1) renderSearchTab()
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
        val ids = pinnedIds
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
                            val created = MotlyCore.createPlaylist(title, listOf(track.id), priv)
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
        val canEdit = playlist.isImported || user != null
        SheetsAndDialogs.showPlaylistDetailSheet(
            context = this,
            scope = uiScope,
            playlist = playlist,
            isVietnamese = isVi,
            activeTrackId = playbackService?.state?.value?.currentTrack?.id ?: 0L,
            pinnedIds = pinnedIds,
            onPlayTracks = { tracks, pos, single -> playTrackBatch(tracks, pos, single) },
            onPinTracks = { tracks -> pinTracksOffline(tracks) },
            onTrackMenu = { tr, remPlId -> openTrackMenu(tr, remPlId) },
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
                toast("Deleted ${pl.title}")
            } catch (e: Throwable) {
                toast(e.message ?: "Delete failed")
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
