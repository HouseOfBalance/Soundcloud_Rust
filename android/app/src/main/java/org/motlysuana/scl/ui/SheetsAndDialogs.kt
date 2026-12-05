package org.motlysuana.scl.ui

import android.app.AlertDialog
import android.content.Context
import android.graphics.Color
import android.text.TextUtils
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.widget.EditText
import android.widget.HorizontalScrollView
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.SeekBar
import android.widget.Switch
import android.widget.TextView
import androidx.recyclerview.widget.LinearLayoutManager
import androidx.recyclerview.widget.RecyclerView
import com.google.android.material.bottomsheet.BottomSheetDialog
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch
import org.json.JSONArray
import org.json.JSONObject
import org.motlysuana.scl.R
import org.motlysuana.scl.core.ConfigModel
import org.motlysuana.scl.core.CustomEqPresetModel
import org.motlysuana.scl.core.ImageLoader
import org.motlysuana.scl.core.MotlyCore
import org.motlysuana.scl.core.PlaylistModel
import org.motlysuana.scl.core.StringsI18n
import org.motlysuana.scl.core.TrackModel
import org.motlysuana.scl.playback.BuiltInEqPresets

object SheetsAndDialogs {

    fun showTrackOptionsSheet(
        context: Context,
        track: TrackModel,
        isVietnamese: Boolean,
        isPinned: Boolean,
        removableLabel: String? = null,
        onPlayNext: () -> Unit,
        onAddToQueue: () -> Unit,
        onToggleLike: () -> Unit,
        onTogglePin: () -> Unit,
        onAddToPlaylist: () -> Unit,
        onOpenArtist: ((Long) -> Unit)?,
        onRemove: (() -> Unit)? = null
    ) {
        val str = StringsI18n.of(isVietnamese)
        val sheet = BottomSheetDialog(context)
        val root = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            setBackgroundColor(UiColors.BG_SURFACE)
            setPadding(context.dp(18), context.dp(16), context.dp(18), context.dp(24))
        }

        val header = LinearLayout(context).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(0, 0, 0, context.dp(14))
        }
        val cover = ImageView(context).apply {
            layoutParams = LinearLayout.LayoutParams(context.dp(50), context.dp(50))
            scaleType = ImageView.ScaleType.CENTER_CROP
            clipRoundedCorners(10)
        }
        ImageLoader.loadInto(cover, track.artworkUrl, 160, R.drawable.app_logo)

        val titleCol = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f).apply {
                marginStart = context.dp(12)
            }
        }
        titleCol.addView(TextView(context).apply {
            text = track.title
            setTextColor(UiColors.TEXT_PRIMARY)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 15f)
            paint.isFakeBoldText = true
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
        })
        titleCol.addView(TextView(context).apply {
            text = track.artist
            setTextColor(UiColors.TEXT_SECONDARY)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 12.5f)
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
        })
        header.addView(cover)
        header.addView(titleCol)
        root.addView(header)

        fun addOption(icon: String, label: String, tint: Int = UiColors.TEXT_PRIMARY, action: () -> Unit) {
            val row = TextView(context).apply {
                text = "$icon   $label"
                setTextColor(tint)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 14.5f)
                setPadding(context.dp(14), context.dp(13), context.dp(14), context.dp(13))
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply { bottomMargin = context.dp(6) }
                background = glassCardBackground(context, UiColors.BG_CARD, UiColors.STROKE_SUBTLE, 12)
                setOnClickListener {
                    sheet.dismiss()
                    action()
                }
            }
            root.addView(row)
        }

        addOption("⏭", str.playNextAction, action = onPlayNext)
        addOption("＋", str.addToQueueAction, action = onAddToQueue)
        addOption(
            if (track.liked) "♥" else "♡",
            if (track.liked) (if (isVietnamese) "Bỏ thích" else "Unlike") else (if (isVietnamese) "Thích bài hát" else "Like Track"),
            if (track.liked) UiColors.ACCENT_ORANGE else UiColors.TEXT_PRIMARY,
            action = onToggleLike
        )
        addOption(
            "⬇",
            if (isPinned) str.unpinOfflineAction else str.pinOfflineAction,
            if (isPinned) UiColors.ACCENT_EMERALD else UiColors.TEXT_PRIMARY,
            action = onTogglePin
        )
        addOption("♪", str.addToPlaylistAction, action = onAddToPlaylist)
        val aid = track.artistId
        if (aid != null && aid > 0L && onOpenArtist != null) {
            addOption("👤", str.viewArtistAction) { onOpenArtist(aid) }
        }
        if (removableLabel != null && onRemove != null) {
            addOption("✕", removableLabel, UiColors.DANGER, action = onRemove)
        }

        sheet.setContentView(root)
        sheet.show()
    }

    fun showSleepTimerDialog(
        context: Context,
        isVietnamese: Boolean,
        onSelect: (minutes: Int?, endOfTrack: Boolean) -> Unit
    ) {
        val str = StringsI18n.of(isVietnamese)
        val labels = arrayOf(
            str.sleepOff,
            "15 min",
            "30 min",
            "45 min",
            "60 min",
            str.sleepEndOfTrack
        )
        AlertDialog.Builder(context)
            .setTitle(str.sleepTimerTitle)
            .setItems(labels) { _, which ->
                when (which) {
                    0 -> onSelect(null, false)
                    1 -> onSelect(15, false)
                    2 -> onSelect(30, false)
                    3 -> onSelect(45, false)
                    4 -> onSelect(60, false)
                    5 -> onSelect(null, true)
                }
            }
            .show()
    }

    fun showCreateOrRenamePlaylistDialog(
        context: Context,
        isVietnamese: Boolean,
        initialTitle: String = "",
        isRename: Boolean = false,
        onConfirm: (title: String, isPrivate: Boolean) -> Unit
    ) {
        val str = StringsI18n.of(isVietnamese)
        val box = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(context.dp(20), context.dp(14), context.dp(20), context.dp(8))
        }
        val input = EditText(context).apply {
            setText(initialTitle)
            hint = if (isVietnamese) "Tên playlist…" else "Playlist title…"
            setSingleLine(true)
        }
        box.addView(input)
        val privSwitch = Switch(context).apply {
            text = if (isVietnamese) "Playlist riêng tư" else "Private playlist"
            visibility = if (isRename) View.GONE else View.VISIBLE
        }
        box.addView(privSwitch)

        AlertDialog.Builder(context)
            .setTitle(if (isRename) str.rename else str.newPlaylist)
            .setView(box)
            .setPositiveButton(if (isRename) str.rename else str.create) { _, _ ->
                val t = input.text?.toString()?.trim().orEmpty()
                if (t.isNotEmpty()) onConfirm(t, privSwitch.isChecked)
            }
            .setNegativeButton(str.cancel, null)
            .show()
    }

    fun showAddToPlaylistDialog(
        context: Context,
        isVietnamese: Boolean,
        playlists: List<PlaylistModel>,
        onPickExisting: (PlaylistModel) -> Unit,
        onCreateNewWithTrack: () -> Unit
    ) {
        val str = StringsI18n.of(isVietnamese)
        val ownPlaylists = playlists.filter { !it.isImported }
        val items = ArrayList<String>()
        items.add(str.newPlaylist)
        ownPlaylists.forEach { items.add("${it.title} (${it.trackCount})") }

        AlertDialog.Builder(context)
            .setTitle(str.addToPlaylistAction)
            .setItems(items.toTypedArray()) { _, idx ->
                if (idx == 0) {
                    onCreateNewWithTrack()
                } else {
                    ownPlaylists.getOrNull(idx - 1)?.let(onPickExisting)
                }
            }
            .show()
    }

    fun showPlaylistDetailSheet(
        context: Context,
        scope: CoroutineScope,
        playlist: PlaylistModel,
        isVietnamese: Boolean,
        activeTrackId: Long,
        pinnedIds: Set<Long>,
        onPlayTracks: (List<TrackModel>, Int, Boolean) -> Unit,
        onPinTracks: (List<TrackModel>) -> Unit,
        onTrackMenu: (TrackModel, removeFromPlaylistId: Long?) -> Unit,
        onSaveImported: ((PlaylistModel) -> Unit)?,
        onRenamePlaylist: ((PlaylistModel) -> Unit)?,
        onDeletePlaylist: ((PlaylistModel) -> Unit)?
    ) {
        val str = StringsI18n.of(isVietnamese)
        val sheet = BottomSheetDialog(context)
        val root = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            setBackgroundColor(UiColors.BG_DEEP)
            setPadding(context.dp(16), context.dp(16), context.dp(16), context.dp(16))
            minimumHeight = (context.resources.displayMetrics.heightPixels * 0.78f).toInt()
        }

        val topRow = LinearLayout(context).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }
        val art = ImageView(context).apply {
            layoutParams = LinearLayout.LayoutParams(context.dp(68), context.dp(68))
            scaleType = ImageView.ScaleType.CENTER_CROP
            clipRoundedCorners(14)
        }
        ImageLoader.loadInto(art, playlist.artworkUrl, 200, R.drawable.app_logo)

        val metaCol = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f).apply {
                marginStart = context.dp(12)
            }
        }
        val titleTv = TextView(context).apply {
            text = playlist.title
            setTextColor(UiColors.TEXT_PRIMARY)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 17f)
            paint.isFakeBoldText = true
            maxLines = 2
            ellipsize = TextUtils.TruncateAt.END
        }
        val subTv = TextView(context).apply {
            text = "${playlist.creator.ifEmpty { "MotlySCL" }} · ${playlist.trackCount} tracks"
            setTextColor(UiColors.TEXT_SECONDARY)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 12.5f)
        }
        metaCol.addView(titleTv)
        metaCol.addView(subTv)
        topRow.addView(art)
        topRow.addView(metaCol)
        root.addView(topRow)

        var loadedTracks: List<TrackModel> = playlist.tracks

        val actionsScroll = HorizontalScrollView(context).apply {
            isHorizontalScrollBarEnabled = false
            setPadding(0, context.dp(12), 0, context.dp(10))
        }
        val actionsRow = LinearLayout(context).apply { orientation = LinearLayout.HORIZONTAL }

        fun addActionBtn(label: String, primary: Boolean = false, danger: Boolean = false, onClick: () -> Unit) {
            val btn = TextView(context).apply {
                text = label
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 12.5f)
                paint.isFakeBoldText = true
                setTextColor(if (danger) UiColors.DANGER else Color.WHITE)
                setPadding(context.dp(14), context.dp(8), context.dp(14), context.dp(8))
                background = when {
                    primary -> solidAccentButtonBg(context, UiColors.ACCENT_ORANGE, 12)
                    danger -> glassCardBackground(context, UiColors.BG_CARD, UiColors.DANGER, 12)
                    else -> glassCardBackground(context, UiColors.BG_CARD, UiColors.STROKE_SUBTLE, 12)
                }
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply { marginEnd = context.dp(8) }
                setOnClickListener { onClick() }
            }
            actionsRow.addView(btn)
        }

        addActionBtn("▶ ${str.playAll}", primary = true) {
            if (loadedTracks.isNotEmpty()) {
                sheet.dismiss()
                onPlayTracks(loadedTracks, 0, false)
            }
        }
        addActionBtn("⇄ ${str.shuffle}") {
            if (loadedTracks.isNotEmpty()) {
                sheet.dismiss()
                onPlayTracks(loadedTracks.shuffled(), 0, false)
            }
        }
        addActionBtn("⬇ ${str.downloadAllOffline}") {
            if (loadedTracks.isNotEmpty()) onPinTracks(loadedTracks)
        }
        if (playlist.isImported && onSaveImported != null) {
            addActionBtn("★ Save") {
                onSaveImported(playlist.copy(tracks = loadedTracks, trackCount = loadedTracks.size))
            }
        }
        if (onRenamePlaylist != null) {
            addActionBtn(str.rename) {
                sheet.dismiss()
                onRenamePlaylist(playlist)
            }
        }
        if (onDeletePlaylist != null) {
            addActionBtn(str.delete, danger = true) {
                sheet.dismiss()
                onDeletePlaylist(playlist)
            }
        }

        actionsScroll.addView(actionsRow)
        root.addView(actionsScroll)

        val statusTv = TextView(context).apply {
            text = if (loadedTracks.isEmpty()) str.loading else ""
            visibility = if (loadedTracks.isEmpty()) View.VISIBLE else View.GONE
            setTextColor(UiColors.TEXT_SECONDARY)
            setPadding(context.dp(4), context.dp(8), context.dp(4), context.dp(8))
        }
        root.addView(statusTv)

        val adapter = TrackListAdapter(
            onTrackClick = { _, pos ->
                if (loadedTracks.isNotEmpty()) {
                    sheet.dismiss()
                    onPlayTracks(loadedTracks, pos, false)
                }
            },
            onMoreClick = { tr, _ ->
                onTrackMenu(tr, if (!playlist.isImported) playlist.id else null)
            }
        )
        adapter.submit(loadedTracks, activeTrackId, pinnedIds)

        val rv = RecyclerView(context).apply {
            layoutManager = LinearLayoutManager(context)
            this.adapter = adapter
            if (ImageLoader.lowSpecMode) itemAnimator = null
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                (context.resources.displayMetrics.heightPixels * 0.54f).toInt()
            )
        }
        root.addView(rv)

        if (loadedTracks.isEmpty()) {
            scope.launch {
                try {
                    val fetched = MotlyCore.fetchPlaylistTracks(playlist.id)
                    loadedTracks = fetched
                    statusTv.visibility = if (fetched.isEmpty()) View.VISIBLE else View.GONE
                    if (fetched.isEmpty()) statusTv.text = "No playable tracks found."
                    subTv.text = "${playlist.creator.ifEmpty { "MotlySCL" }} · ${fetched.size} tracks"
                    adapter.submit(fetched, activeTrackId, pinnedIds)
                } catch (e: Throwable) {
                    statusTv.visibility = View.VISIBLE
                    statusTv.text = e.message ?: "Failed to load playlist tracks"
                }
            }
        }

        sheet.setContentView(root)
        sheet.show()
    }

    fun showArtistProfileSheet(
        context: Context,
        scope: CoroutineScope,
        userId: Long,
        isVietnamese: Boolean,
        activeTrackId: Long,
        pinnedIds: Set<Long>,
        onPlayTracks: (List<TrackModel>, Int) -> Unit,
        onOpenPlaylist: (PlaylistModel) -> Unit,
        onTrackMenu: (TrackModel) -> Unit,
        onToast: (String) -> Unit
    ) {
        val str = StringsI18n.of(isVietnamese)
        val sheet = BottomSheetDialog(context)
        val root = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            setBackgroundColor(UiColors.BG_DEEP)
            setPadding(context.dp(16), context.dp(16), context.dp(16), context.dp(16))
            minimumHeight = (context.resources.displayMetrics.heightPixels * 0.78f).toInt()
        }

        val headerRow = LinearLayout(context).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }
        val avatar = ImageView(context).apply {
            layoutParams = LinearLayout.LayoutParams(context.dp(64), context.dp(64))
            scaleType = ImageView.ScaleType.CENTER_CROP
            clipRoundedCorners(32)
            setBackgroundColor(UiColors.BG_CARD_ELEVATED)
        }
        val infoCol = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f).apply {
                marginStart = context.dp(12)
            }
        }
        val nameTv = TextView(context).apply {
            text = str.loading
            setTextColor(UiColors.TEXT_PRIMARY)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 17.5f)
            paint.isFakeBoldText = true
        }
        val statsTv = TextView(context).apply {
            setTextColor(UiColors.TEXT_SECONDARY)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
        }
        infoCol.addView(nameTv)
        infoCol.addView(statsTv)

        val followBtn = TextView(context).apply {
            text = str.followBtn
            setTextColor(Color.WHITE)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 12.5f)
            paint.isFakeBoldText = true
            setPadding(context.dp(14), context.dp(8), context.dp(14), context.dp(8))
            background = solidAccentButtonBg(context, UiColors.ACCENT_ORANGE, 999)
            visibility = View.GONE
        }

        headerRow.addView(avatar)
        headerRow.addView(infoCol)
        headerRow.addView(followBtn)
        root.addView(headerRow)

        val tabsRow = LinearLayout(context).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(0, context.dp(12), 0, context.dp(10))
        }
        root.addView(tabsRow)

        val rv = RecyclerView(context).apply {
            layoutManager = LinearLayoutManager(context)
            if (ImageLoader.lowSpecMode) itemAnimator = null
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                (context.resources.displayMetrics.heightPixels * 0.55f).toInt()
            )
        }
        root.addView(rv)

        var popularList: List<TrackModel> = emptyList()
        var uploadsList: List<TrackModel> = emptyList()
        var playlistsList: List<PlaylistModel> = emptyList()
        var subTab = 0

        val trackAdapter = TrackListAdapter(
            onTrackClick = { _, idx ->
                val list = if (subTab == 0) popularList else uploadsList
                if (list.isNotEmpty()) {
                    sheet.dismiss()
                    onPlayTracks(list, idx)
                }
            },
            onMoreClick = { tr, _ -> onTrackMenu(tr) }
        )
        val plAdapter = PlaylistListAdapter(onPlaylistClick = { pl ->
            sheet.dismiss()
            onOpenPlaylist(pl)
        })

        fun renderSubTab() {
            tabsRow.removeAllViews()
            val labels = listOf(
                if (isVietnamese) "Nổi bật" else "Popular",
                str.modeTracks,
                str.modePlaylists
            )
            labels.forEachIndexed { idx, lbl ->
                val chip = makeChipTextView(context, lbl, subTab == idx) {
                    subTab = idx
                    renderSubTab()
                }.apply {
                    layoutParams = LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.WRAP_CONTENT,
                        ViewGroup.LayoutParams.WRAP_CONTENT
                    ).apply { marginEnd = context.dp(8) }
                }
                tabsRow.addView(chip)
            }
            when (subTab) {
                0 -> {
                    rv.adapter = trackAdapter
                    trackAdapter.submit(popularList, activeTrackId, pinnedIds)
                }
                1 -> {
                    rv.adapter = trackAdapter
                    trackAdapter.submit(uploadsList, activeTrackId, pinnedIds)
                }
                else -> {
                    rv.adapter = plAdapter
                    plAdapter.submit(playlistsList)
                }
            }
        }
        renderSubTab()

        scope.launch {
            try {
                val data = MotlyCore.fetchArtist(userId)
                val p = data.profile
                nameTv.text = if (p.verified) "${p.username} ✓" else p.username
                statsTv.text = "${p.followersCount} followers · ${p.trackCount} tracks"
                ImageLoader.loadInto(avatar, p.avatarUrl, 200, R.drawable.app_logo)

                var following = p.isFollowing
                fun updateFollowVisual() {
                    followBtn.visibility = View.VISIBLE
                    followBtn.text = if (following) str.followingBtn else str.followBtn
                    followBtn.background = if (following) {
                        glassCardBackground(context, UiColors.BG_CARD, UiColors.STROKE_ACTIVE, 999)
                    } else {
                        solidAccentButtonBg(context, UiColors.ACCENT_ORANGE, 999)
                    }
                }
                updateFollowVisual()
                followBtn.setOnClickListener {
                    scope.launch {
                        try {
                            following = MotlyCore.toggleFollow(userId, !following)
                            updateFollowVisual()
                        } catch (e: Throwable) {
                            onToast(e.message ?: "Sign in required")
                        }
                    }
                }

                popularList = data.popular.ifEmpty { data.tracks }
                uploadsList = data.tracks
                playlistsList = data.playlists
                renderSubTab()
            } catch (e: Throwable) {
                nameTv.text = "Artist"
                statsTv.text = e.message ?: "Could not load profile"
            }
        }

        sheet.setContentView(root)
        sheet.show()
    }

    fun showEqualizerSheet(
        context: Context,
        config: ConfigModel,
        isVietnamese: Boolean,
        onPatchConfig: (JSONObject) -> Unit
    ) {
        val str = StringsI18n.of(isVietnamese)
        val sheet = BottomSheetDialog(context)
        val scroll = ScrollView(context).apply {
            setBackgroundColor(UiColors.BG_DEEP)
        }
        val root = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(context.dp(18), context.dp(16), context.dp(18), context.dp(24))
        }
        scroll.addView(root)

        var eqEnabled = config.eqEnabled
        val gains = config.eqGains.copyOf()
        val customPresets = config.eqCustomPresets.toMutableList()
        val sliders = ArrayList<SeekBar>(10)
        val dbLabels = ArrayList<TextView>(10)

        fun pushLivePatch() {
            val arr = JSONArray()
            gains.forEach { arr.put(it.toDouble()) }
            val presetsArr = JSONArray()
            customPresets.forEach { presetsArr.put(it.toJson()) }
            val patch = JSONObject()
                .put("eq_enabled", eqEnabled)
                .put("eq_gains", arr)
                .put("eq_custom_presets", presetsArr)
            onPatchConfig(patch)
        }

        val header = LinearLayout(context).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(0, 0, 0, context.dp(12))
        }
        header.addView(TextView(context).apply {
            text = str.eqTitle
            setTextColor(UiColors.TEXT_PRIMARY)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 18f)
            paint.isFakeBoldText = true
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
        })
        val enableSwitch = Switch(context).apply {
            text = str.eqEnable
            setTextColor(UiColors.TEXT_SECONDARY)
            isChecked = eqEnabled
            setOnCheckedChangeListener { _, checked ->
                eqEnabled = checked
                pushLivePatch()
            }
        }
        header.addView(enableSwitch)
        root.addView(header)

        val presetsScroll = HorizontalScrollView(context).apply {
            isHorizontalScrollBarEnabled = false
            setPadding(0, 0, 0, context.dp(12))
        }
        val presetsRow = LinearLayout(context).apply { orientation = LinearLayout.HORIZONTAL }
        presetsScroll.addView(presetsRow)
        root.addView(presetsScroll)

        fun applyGainsToSliders(curve: FloatArray) {
            for (i in 0 until 10) {
                val g = curve.getOrElse(i) { 0f }.coerceIn(-12f, 12f)
                gains[i] = g
                sliders.getOrNull(i)?.progress = ((g + 12f) * 10f).toInt().coerceIn(0, 240)
                dbLabels.getOrNull(i)?.text = String.format("%+.1f dB", g)
            }
            eqEnabled = true
            enableSwitch.isChecked = true
            pushLivePatch()
        }

        fun rebuildPresetChips() {
            presetsRow.removeAllViews()
            for ((name, curve) in BuiltInEqPresets.PRESETS) {
                val chip = makeChipTextView(context, name, false) {
                    applyGainsToSliders(curve)
                }.apply {
                    layoutParams = LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.WRAP_CONTENT,
                        ViewGroup.LayoutParams.WRAP_CONTENT
                    ).apply { marginEnd = context.dp(8) }
                }
                presetsRow.addView(chip)
            }
            for (custom in customPresets) {
                val chip = makeChipTextView(context, "★ ${custom.name}", true) {
                    applyGainsToSliders(custom.gains)
                }.apply {
                    layoutParams = LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.WRAP_CONTENT,
                        ViewGroup.LayoutParams.WRAP_CONTENT
                    ).apply { marginEnd = context.dp(8) }
                    setOnLongClickListener {
                        customPresets.removeAll { it.name.equals(custom.name, ignoreCase = true) }
                        rebuildPresetChips()
                        pushLivePatch()
                        true
                    }
                }
                presetsRow.addView(chip)
            }
        }
        rebuildPresetChips()

        val freqLabels = arrayOf("31Hz", "62Hz", "125Hz", "250Hz", "500Hz", "1kHz", "2kHz", "4kHz", "8kHz", "16kHz")
        for (band in 0 until 10) {
            val row = LinearLayout(context).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
                setPadding(0, context.dp(4), 0, context.dp(4))
            }
            val fTv = TextView(context).apply {
                text = freqLabels[band]
                setTextColor(UiColors.TEXT_SECONDARY)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
                layoutParams = LinearLayout.LayoutParams(context.dp(48), ViewGroup.LayoutParams.WRAP_CONTENT)
            }
            val valTv = TextView(context).apply {
                text = String.format("%+.1f dB", gains[band])
                setTextColor(UiColors.TEXT_PRIMARY)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 11.5f)
                gravity = Gravity.END
                layoutParams = LinearLayout.LayoutParams(context.dp(58), ViewGroup.LayoutParams.WRAP_CONTENT)
            }
            val sb = SeekBar(context).apply {
                max = 240
                progress = ((gains[band] + 12f) * 10f).toInt().coerceIn(0, 240)
                layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
                setOnSeekBarChangeListener(object : SeekBar.OnSeekBarChangeListener {
                    override fun onProgressChanged(seekBar: SeekBar?, p: Int, fromUser: Boolean) {
                        if (!fromUser) return
                        val db = (p - 120) / 10f
                        gains[band] = db
                        valTv.text = String.format("%+.1f dB", db)
                    }
                    override fun onStartTrackingTouch(seekBar: SeekBar?) {}
                    override fun onStopTrackingTouch(seekBar: SeekBar?) {
                        pushLivePatch()
                    }
                })
            }
            sliders.add(sb)
            dbLabels.add(valTv)
            row.addView(fTv)
            row.addView(sb)
            row.addView(valTv)
            root.addView(row)
        }

        val saveBtn = makePrimaryButton(context, str.savePreset) {
            val input = EditText(context).apply {
                hint = "My Bass Preset"
                setSingleLine(true)
            }
            AlertDialog.Builder(context)
                .setTitle(str.savePreset)
                .setView(input)
                .setPositiveButton(str.create) { _, _ ->
                    val name = input.text?.toString()?.trim().orEmpty()
                    if (name.isNotEmpty()) {
                        customPresets.removeAll { it.name.equals(name, ignoreCase = true) }
                        customPresets.add(CustomEqPresetModel(name, gains.copyOf()))
                        rebuildPresetChips()
                        pushLivePatch()
                    }
                }
                .setNegativeButton(str.cancel, null)
                .show()
        }.apply {
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            ).apply { topMargin = context.dp(14) }
        }
        root.addView(saveBtn)

        sheet.setContentView(scroll)
        sheet.show()
    }
}
