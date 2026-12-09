package org.motlysuana.scl.ui

import android.app.Dialog
import android.content.Context
import android.content.res.ColorStateList
import android.graphics.Color
import android.graphics.drawable.GradientDrawable
import android.text.TextUtils
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.view.WindowManager
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.HorizontalScrollView
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.SeekBar
import android.widget.TextView
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.widget.NestedScrollView
import androidx.recyclerview.widget.LinearLayoutManager
import androidx.recyclerview.widget.RecyclerView
import com.google.android.material.bottomsheet.BottomSheetBehavior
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

    private fun topRoundedSheetDrawable(context: Context): GradientDrawable =
        GradientDrawable().apply {
            shape = GradientDrawable.RECTANGLE
            val r = context.dpF(24f)
            cornerRadii = floatArrayOf(r, r, r, r, 0f, 0f, 0f, 0f)
            setColor(UiColors.BG_ELEVATED)
            setStroke(1, UiColors.STROKE_STRONG)
        }

    private fun createStudioBottomSheet(
        context: Context,
        expandImmediately: Boolean = false
    ): Pair<BottomSheetDialog, LinearLayout> {
        val sheet = BottomSheetDialog(context, R.style.Theme_MotlySCL_BottomSheet)
        val container = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            background = topRoundedSheetDrawable(context)
            setPadding(context.dp(18), context.dp(10), context.dp(18), context.dp(20))
        }

        val handle = View(context).apply {
            layoutParams = LinearLayout.LayoutParams(context.dp(36), context.dp(4)).apply {
                gravity = Gravity.CENTER_HORIZONTAL
                bottomMargin = context.dp(14)
            }
            background = glassCardBackground(context, 0x33FFFFFF, 0, cornerDp = 99, strokePx = 0)
        }
        container.addView(handle)

        val baseBottom = container.paddingBottom
        ViewCompat.setOnApplyWindowInsetsListener(container) { v, insets ->
            val nav = insets.getInsets(WindowInsetsCompat.Type.systemBars())
            v.setPadding(v.paddingLeft, v.paddingTop, v.paddingRight, baseBottom + nav.bottom)
            insets
        }

        sheet.setOnShowListener {
            val rawSheet = sheet.findViewById<FrameLayout>(com.google.android.material.R.id.design_bottom_sheet)
            rawSheet?.setBackgroundColor(Color.TRANSPARENT)
            if (expandImmediately && rawSheet != null) {
                BottomSheetBehavior.from(rawSheet).apply {
                    state = BottomSheetBehavior.STATE_EXPANDED
                    skipCollapsed = true
                }
            }
        }
        return sheet to container
    }

    private fun makeSheetOptionRow(
        context: Context,
        icon: IconId,
        label: String,
        subtitle: String? = null,
        tint: Int = UiColors.TEXT_PRIMARY,
        iconTint: Int = tint,
        trailingIcon: IconId? = null,
        onClick: () -> Unit
    ): LinearLayout = LinearLayout(context).apply {
        orientation = LinearLayout.HORIZONTAL
        gravity = Gravity.CENTER_VERTICAL
        minimumHeight = context.dp(50)
        setPadding(context.dp(12), context.dp(10), context.dp(12), context.dp(10))
        layoutParams = LinearLayout.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT,
            ViewGroup.LayoutParams.WRAP_CONTENT
        ).apply { bottomMargin = context.dp(4) }
        background = borderlessRipple(context, cornerDp = 14, rippleColor = 0x22FFFFFF)
        contentDescription = label
        isClickable = true
        isFocusable = true

        val iconBadge = FrameLayout(context).apply {
            layoutParams = LinearLayout.LayoutParams(context.dp(36), context.dp(36)).apply {
                marginEnd = context.dp(14)
            }
            background = glassCardBackground(context, UiColors.BG_SURFACE, UiColors.STROKE_SUBTLE, 10)
            addView(ImageView(context).apply {
                layoutParams = FrameLayout.LayoutParams(context.dp(19), context.dp(19), Gravity.CENTER)
                setImageDrawable(context.iconDrawable(icon, 19, iconTint))
                importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
            })
        }
        addView(iconBadge)

        val textCol = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
        }
        textCol.addView(TextView(context).apply {
            text = label
            typeface = UiFonts.medium
            setTextColor(tint)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 15f)
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
        })
        if (!subtitle.isNullOrBlank()) {
            textCol.addView(TextView(context).apply {
                text = subtitle
                typeface = UiFonts.regular
                tabularNums()
                setTextColor(UiColors.TEXT_SECONDARY)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
                maxLines = 1
                ellipsize = TextUtils.TruncateAt.END
            })
        }
        addView(textCol)

        if (trailingIcon != null) {
            addView(ImageView(context).apply {
                layoutParams = LinearLayout.LayoutParams(context.dp(18), context.dp(18)).apply {
                    marginStart = context.dp(8)
                }
                setImageDrawable(context.iconDrawable(trailingIcon, 18, UiColors.TEXT_MUTED))
                importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
            })
        }

        setOnClickListener { onClick() }
    }

    private fun makeHairlineDivider(context: Context): View = View(context).apply {
        layoutParams = LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 1).apply {
            topMargin = context.dp(6)
            bottomMargin = context.dp(8)
        }
        setBackgroundColor(UiColors.STROKE_SUBTLE)
    }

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
        onRadioFeedback: (Boolean) -> Unit,
        onOpenArtist: ((Long) -> Unit)?,
        onRemove: (() -> Unit)? = null
    ) {
        val str = StringsI18n.of(isVietnamese)
        val (sheet, root) = createStudioBottomSheet(context)

        val header = LinearLayout(context).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(context.dp(4), 0, context.dp(4), context.dp(10))
        }
        val cover = ImageView(context).apply {
            layoutParams = LinearLayout.LayoutParams(context.dp(52), context.dp(52))
            scaleType = ImageView.ScaleType.CENTER_CROP
            setBackgroundColor(UiColors.BG_CARD_ELEVATED)
            clipRoundedCorners(12)
            foreground = glassCardBackground(context, Color.TRANSPARENT, 0x1AFFFFFF, 12, 1)
        }
        ImageLoader.loadInto(cover, track.artworkUrl, 160, R.drawable.app_logo)

        val titleCol = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f).apply {
                marginStart = context.dp(14)
            }
        }
        titleCol.addView(TextView(context).apply {
            text = track.title
            typeface = UiFonts.bold
            setTextColor(UiColors.TEXT_PRIMARY)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 15.5f)
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
        })
        titleCol.addView(TextView(context).apply {
            text = "${track.artist} · ${StringsI18n.formatDuration(track.durationMs)}"
            typeface = UiFonts.regular
            tabularNums()
            setTextColor(UiColors.TEXT_SECONDARY)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 12.5f)
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
            setPadding(0, context.dp(2), 0, 0)
        })
        header.addView(cover)
        header.addView(titleCol)
        root.addView(header)
        root.addView(makeHairlineDivider(context))

        root.addView(makeSheetOptionRow(context, IconId.PLAY_NEXT, str.playNextAction, iconTint = UiColors.ACCENT_ORANGE) {
            sheet.dismiss()
            onPlayNext()
        })
        root.addView(makeSheetOptionRow(context, IconId.QUEUE_LIST, str.addToQueueAction) {
            sheet.dismiss()
            onAddToQueue()
        })
        val more = if (isVietnamese) "Gợi ý thêm bài tương tự" else "More like this"
        val less = if (isVietnamese) "Ẩn khỏi Smart Radio" else "Hide from Smart Radio"
        root.addView(makeSheetOptionRow(context, IconId.SPARKLES, more) {
            sheet.dismiss()
            onRadioFeedback(true)
        })
        root.addView(makeSheetOptionRow(context, IconId.CLOSE, less) {
            sheet.dismiss()
            onRadioFeedback(false)
        })
        root.addView(
            makeSheetOptionRow(
                context = context,
                icon = if (track.liked) IconId.HEART_FILLED else IconId.HEART_OUTLINE,
                label = if (track.liked) {
                    if (isVietnamese) "Bỏ thích" else "Remove from Likes"
                } else {
                    if (isVietnamese) "Thích bài hát" else "Save to Likes"
                },
                tint = if (track.liked) UiColors.ACCENT_ORANGE else UiColors.TEXT_PRIMARY,
                iconTint = if (track.liked) UiColors.ACCENT_ORANGE else UiColors.TEXT_PRIMARY
            ) {
                sheet.dismiss()
                onToggleLike()
            }
        )
        root.addView(
            makeSheetOptionRow(
                context = context,
                icon = if (isPinned) IconId.CHECK else IconId.DOWNLOAD,
                label = if (isPinned) str.unpinOfflineAction else str.pinOfflineAction,
                tint = if (isPinned) UiColors.ACCENT_EMERALD else UiColors.TEXT_PRIMARY,
                iconTint = if (isPinned) UiColors.ACCENT_EMERALD else UiColors.TEXT_PRIMARY
            ) {
                sheet.dismiss()
                onTogglePin()
            }
        )
        root.addView(makeSheetOptionRow(context, IconId.PLUS, str.addToPlaylistAction) {
            sheet.dismiss()
            onAddToPlaylist()
        })
        val aid = track.artistId
        if (aid != null && aid > 0L && onOpenArtist != null) {
            root.addView(makeSheetOptionRow(context, IconId.USER, str.viewArtistAction, trailingIcon = IconId.CHEVRON_RIGHT) {
                sheet.dismiss()
                onOpenArtist(aid)
            })
        }
        if (removableLabel != null && onRemove != null) {
            root.addView(makeHairlineDivider(context))
            root.addView(makeSheetOptionRow(context, IconId.TRASH, removableLabel, tint = UiColors.DANGER, iconTint = UiColors.DANGER) {
                sheet.dismiss()
                onRemove()
            })
        }

        sheet.setContentView(NestedScrollView(context).apply { addView(root) })
        sheet.show()
    }

    fun showSleepTimerDialog(
        context: Context,
        isVietnamese: Boolean,
        onSelect: (minutes: Int?, endOfTrack: Boolean) -> Unit
    ) {
        val str = StringsI18n.of(isVietnamese)
        val (sheet, root) = createStudioBottomSheet(context)

        val titleRow = LinearLayout(context).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(context.dp(4), 0, context.dp(4), context.dp(8))
        }
        titleRow.addView(ImageView(context).apply {
            layoutParams = LinearLayout.LayoutParams(context.dp(22), context.dp(22)).apply {
                marginEnd = context.dp(10)
            }
            setImageDrawable(context.iconDrawable(IconId.MOON, 22, UiColors.ACCENT_SKY))
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        })
        titleRow.addView(TextView(context).apply {
            text = str.sleepTimerTitle
            typeface = UiFonts.bold
            setTextColor(UiColors.TEXT_PRIMARY)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 17f)
        })
        root.addView(titleRow)
        root.addView(makeHairlineDivider(context))

        val options = listOf<Triple<String, Int?, Boolean>>(
            Triple(str.sleepOff, null, false),
            Triple(if (isVietnamese) "15 phút" else "15 minutes", 15, false),
            Triple(if (isVietnamese) "30 phút" else "30 minutes", 30, false),
            Triple(if (isVietnamese) "45 phút" else "45 minutes", 45, false),
            Triple(if (isVietnamese) "60 phút" else "60 minutes", 60, false),
            Triple(str.sleepEndOfTrack, null, true)
        )
        for ((lbl, mins, eot) in options) {
            val isOff = mins == null && !eot
            root.addView(
                makeSheetOptionRow(
                    context = context,
                    icon = if (isOff) IconId.CLOSE else IconId.MOON,
                    label = lbl,
                    iconTint = if (isOff) UiColors.TEXT_SECONDARY else UiColors.ACCENT_SKY
                ) {
                    sheet.dismiss()
                    onSelect(mins, eot)
                }
            )
        }

        sheet.setContentView(root)
        sheet.show()
    }

    private fun showDarkModalDialog(
        context: Context,
        title: String,
        bodyContent: View,
        confirmLabel: String,
        cancelLabel: String,
        confirmBgColor: Int = UiColors.ACCENT_ORANGE,
        confirmIcon: IconId? = null,
        onConfirm: () -> Unit
    ): Dialog {
        val dlg = Dialog(context, R.style.Theme_MotlySCL_ModalDialog)
        val card = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(context.dp(22), context.dp(20), context.dp(22), context.dp(18))
            background = glassCardBackground(context, UiColors.BG_ELEVATED, UiColors.STROKE_STRONG, cornerDp = 22)
        }
        card.addView(TextView(context).apply {
            text = title
            typeface = UiFonts.bold
            setTextColor(UiColors.TEXT_PRIMARY)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 18f)
            setPadding(0, 0, 0, context.dp(14))
        })
        card.addView(bodyContent)

        val actionsRow = LinearLayout(context).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.END or Gravity.CENTER_VERTICAL
            setPadding(0, context.dp(16), 0, 0)
        }
        val cancelBtn = makeChipTextView(context, cancelLabel, false) {
            dlg.dismiss()
        }.apply {
            minimumHeight = context.dp(44)
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            ).apply { marginEnd = context.dp(10) }
        }
        val okBtn = makePrimaryButton(
            context = context,
            label = confirmLabel,
            leadingIcon = confirmIcon,
            bgColor = confirmBgColor
        ) {
            dlg.dismiss()
            onConfirm()
        }.apply {
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            )
        }
        actionsRow.addView(cancelBtn)
        actionsRow.addView(okBtn)
        card.addView(actionsRow)

        val outerWrap = FrameLayout(context).apply {
            setPadding(context.dp(24), context.dp(24), context.dp(24), context.dp(24))
            addView(
                card,
                FrameLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                    Gravity.CENTER
                )
            )
        }

        dlg.setContentView(outerWrap)
        dlg.window?.setLayout(
            WindowManager.LayoutParams.MATCH_PARENT,
            WindowManager.LayoutParams.WRAP_CONTENT
        )
        dlg.show()
        return dlg
    }

    fun showConfirmDialog(
        context: Context,
        title: String,
        message: String,
        confirmLabel: String,
        cancelLabel: String,
        destructive: Boolean = true,
        confirmIcon: IconId? = if (destructive) IconId.TRASH else null,
        onConfirm: () -> Unit
    ): Dialog {
        val messageView = TextView(context).apply {
            text = message
            typeface = UiFonts.regular
            setTextColor(UiColors.TEXT_SECONDARY)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 14.5f)
            setLineSpacing(0f, 1.2f)
        }
        return showDarkModalDialog(
            context = context,
            title = title,
            bodyContent = messageView,
            confirmLabel = confirmLabel,
            cancelLabel = cancelLabel,
            confirmBgColor = if (destructive) UiColors.DANGER else UiColors.ACCENT_ORANGE,
            confirmIcon = confirmIcon,
            onConfirm = onConfirm
        )
    }

    fun showCreateOrRenamePlaylistDialog(
        context: Context,
        isVietnamese: Boolean,
        initialTitle: String = "",
        isRename: Boolean = false,
        onConfirm: (title: String, isPrivate: Boolean) -> Unit
    ) {
        val str = StringsI18n.of(isVietnamese)
        var isPrivate = false

        val box = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
        }
        val input = EditText(context).apply {
            setText(initialTitle)
            setSelection(initialTitle.length)
            hint = if (isVietnamese) "Tên playlist…" else "Playlist title…"
            typeface = UiFonts.regular
            setHintTextColor(UiColors.TEXT_MUTED)
            setTextColor(UiColors.TEXT_PRIMARY)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 15f)
            setSingleLine(true)
            minimumHeight = context.dp(48)
            setPadding(context.dp(14), context.dp(12), context.dp(14), context.dp(12))
            background = glassCardBackground(context, UiColors.BG_SURFACE, UiColors.STROKE_STRONG, cornerDp = 14)
        }
        box.addView(input)

        if (!isRename) {
            box.addView(
                makeStyledSwitch(
                    context = context,
                    label = if (isVietnamese) "Playlist riêng tư" else "Private playlist",
                    subtitle = if (isVietnamese) "Chỉ mình bạn nhìn thấy trên SoundCloud" else "Only visible to you on SoundCloud",
                    checked = false
                ) { checked ->
                    isPrivate = checked
                }.apply {
                    layoutParams = LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT,
                        ViewGroup.LayoutParams.WRAP_CONTENT
                    ).apply { topMargin = context.dp(10) }
                }
            )
        }

        showDarkModalDialog(
            context = context,
            title = if (isRename) str.rename else str.newPlaylist,
            bodyContent = box,
            confirmLabel = if (isRename) str.rename else str.create,
            cancelLabel = str.cancel
        ) {
            val t = input.text?.toString()?.trim().orEmpty()
            if (t.isNotEmpty()) onConfirm(t, isPrivate)
        }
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
        val (sheet, root) = createStudioBottomSheet(context)

        root.addView(TextView(context).apply {
            text = str.addToPlaylistAction
            typeface = UiFonts.bold
            setTextColor(UiColors.TEXT_PRIMARY)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 17.5f)
            setPadding(context.dp(4), 0, context.dp(4), context.dp(8))
        })
        root.addView(makeHairlineDivider(context))

        val listCol = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
        }
        listCol.addView(
            makeSheetOptionRow(
                context = context,
                icon = IconId.PLUS,
                label = str.newPlaylist,
                tint = UiColors.ACCENT_ORANGE,
                iconTint = UiColors.ACCENT_ORANGE
            ) {
                sheet.dismiss()
                onCreateNewWithTrack()
            }
        )

        for (pl in ownPlaylists) {
            listCol.addView(
                makeSheetOptionRow(
                    context = context,
                    icon = IconId.MUSIC_NOTE,
                    label = pl.title,
                    subtitle = "${pl.trackCount} tracks",
                    trailingIcon = IconId.PLUS
                ) {
                    sheet.dismiss()
                    onPickExisting(pl)
                }
            )
        }

        val scroll = ScrollView(context).apply {
            isVerticalScrollBarEnabled = false
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            )
            addView(listCol)
        }
        root.addView(scroll)

        sheet.setContentView(root)
        sheet.show()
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
        onTrackMenu: (
            TrackModel,
            removeFromPlaylistId: Long?,
            onTrackRemoved: ((Long) -> Unit)?
        ) -> Unit,
        onSaveImported: ((PlaylistModel) -> Unit)?,
        onRenamePlaylist: ((PlaylistModel) -> Unit)?,
        onDeletePlaylist: ((PlaylistModel) -> Unit)?
    ) {
        val str = StringsI18n.of(isVietnamese)
        val (sheet, root) = createStudioBottomSheet(context, expandImmediately = true)
        val creatorLabel = playlist.creator.ifEmpty { "MotlySCL" }

        val topRow = LinearLayout(context).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }
        val art = ImageView(context).apply {
            layoutParams = LinearLayout.LayoutParams(context.dp(72), context.dp(72))
            scaleType = ImageView.ScaleType.CENTER_CROP
            setBackgroundColor(UiColors.BG_CARD_ELEVATED)
            clipRoundedCorners(14)
            foreground = glassCardBackground(context, Color.TRANSPARENT, 0x1EFFFFFF, 14, 1)
        }
        ImageLoader.loadInto(art, playlist.artworkUrl ?: playlist.tracks.firstOrNull()?.artworkUrl, 220, R.drawable.app_logo)

        val metaCol = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f).apply {
                marginStart = context.dp(14)
            }
        }
        val titleTv = TextView(context).apply {
            text = playlist.title
            typeface = UiFonts.bold
            setTextColor(UiColors.TEXT_PRIMARY)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 17.5f)
            maxLines = 2
            ellipsize = TextUtils.TruncateAt.END
        }
        val subTv = TextView(context).apply {
            text = "$creatorLabel · ${playlist.trackCount} tracks"
            typeface = UiFonts.regular
            tabularNums()
            setTextColor(UiColors.TEXT_SECONDARY)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 12.5f)
            setPadding(0, context.dp(3), 0, 0)
        }
        metaCol.addView(titleTv)
        metaCol.addView(subTv)
        topRow.addView(art)
        topRow.addView(metaCol)
        root.addView(topRow)

        var loadedTracks: List<TrackModel> = playlist.tracks
        var currentTrackCount: Int = playlist.trackCount.coerceAtLeast(loadedTracks.size)

        val actionsScroll = HorizontalScrollView(context).apply {
            isHorizontalScrollBarEnabled = false
            setPadding(0, context.dp(14), 0, context.dp(10))
        }
        val actionsRow = LinearLayout(context).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }

        actionsRow.addView(makePrimaryButton(context, str.playAll, leadingIcon = IconId.PLAY) {
            if (loadedTracks.isNotEmpty()) {
                sheet.dismiss()
                onPlayTracks(loadedTracks, 0, false)
            }
        }.apply {
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            ).apply { marginEnd = context.dp(8) }
        })

        actionsRow.addView(makeChipTextView(context, str.shuffle, false, leadingIcon = IconId.SHUFFLE) {
            if (loadedTracks.isNotEmpty()) {
                sheet.dismiss()
                onPlayTracks(loadedTracks.shuffled(), 0, false)
            }
        }.apply {
            minimumHeight = context.dp(44)
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            ).apply { marginEnd = context.dp(8) }
        })

        actionsRow.addView(makeChipTextView(context, str.downloadAllOffline, false, leadingIcon = IconId.DOWNLOAD) {
            if (loadedTracks.isNotEmpty()) onPinTracks(loadedTracks)
        }.apply {
            minimumHeight = context.dp(44)
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            ).apply { marginEnd = context.dp(8) }
        })

        if (playlist.isImported && onSaveImported != null) {
            actionsRow.addView(makeChipTextView(context, if (isVietnamese) "Lưu" else "Save", false, leadingIcon = IconId.STAR) {
                onSaveImported(playlist.copy(tracks = loadedTracks, trackCount = loadedTracks.size))
            }.apply {
                minimumHeight = context.dp(44)
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply { marginEnd = context.dp(8) }
            })
        }
        if (onRenamePlaylist != null) {
            actionsRow.addView(makeChipTextView(context, str.rename, false, leadingIcon = IconId.EDIT) {
                sheet.dismiss()
                onRenamePlaylist(playlist)
            }.apply {
                minimumHeight = context.dp(44)
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply { marginEnd = context.dp(8) }
            })
        }
        if (onDeletePlaylist != null) {
            val delChip = TextView(context).apply {
                text = str.delete
                typeface = UiFonts.medium
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f)
                setTextColor(UiColors.DANGER)
                gravity = Gravity.CENTER
                minimumHeight = context.dp(44)
                setPadding(context.dp(14), context.dp(8), context.dp(14), context.dp(8))
                setCompoundDrawablesRelativeWithIntrinsicBounds(
                    context.iconDrawable(IconId.TRASH, 15, UiColors.DANGER),
                    null,
                    null,
                    null
                )
                compoundDrawablePadding = context.dp(6)
                background = rippleBackground(context, UiColors.DANGER_SOFT, UiColors.DANGER, 999, 1)
                setOnClickListener {
                    sheet.dismiss()
                    onDeletePlaylist(playlist)
                }
            }
            actionsRow.addView(delChip)
        }

        actionsScroll.addView(actionsRow)
        root.addView(actionsScroll)

        val statusTv = TextView(context).apply {
            text = if (loadedTracks.isEmpty()) str.loading else ""
            visibility = if (loadedTracks.isEmpty()) View.VISIBLE else View.GONE
            typeface = UiFonts.medium
            setTextColor(UiColors.TEXT_SECONDARY)
            setPadding(context.dp(4), context.dp(8), context.dp(4), context.dp(8))
        }
        root.addView(statusTv)

        val canRemoveTracks = !playlist.isImported && (onRenamePlaylist != null || onDeletePlaylist != null)
        var trackAdapter: TrackListAdapter? = null
        val handleTrackRemoved: (Long) -> Unit = { removedTrackId ->
            val prevSize = loadedTracks.size
            loadedTracks = loadedTracks.filterNot { it.id == removedTrackId }
            val removedCount = (prevSize - loadedTracks.size).coerceAtLeast(1)
            currentTrackCount = maxOf(loadedTracks.size, (currentTrackCount - removedCount).coerceAtLeast(0))
            subTv.text = "$creatorLabel · $currentTrackCount tracks"
            if (loadedTracks.isEmpty()) {
                statusTv.text = if (isVietnamese) "Chưa có bài hát nào trong playlist." else "No playable tracks found."
                statusTv.visibility = View.VISIBLE
            } else {
                statusTv.visibility = View.GONE
            }
            trackAdapter?.submit(loadedTracks)
        }

        val adapter = TrackListAdapter(
            onTrackClick = { _, pos ->
                if (loadedTracks.isNotEmpty() && pos in loadedTracks.indices) {
                    sheet.dismiss()
                    onPlayTracks(loadedTracks, pos, false)
                }
            },
            onMoreClick = { tr, _ ->
                val remId = if (canRemoveTracks) playlist.id else null
                onTrackMenu(tr, remId, if (remId != null) handleTrackRemoved else null)
            }
        )
        trackAdapter = adapter
        adapter.submit(loadedTracks, activeTrackId, pinnedIds)

        val rv = RecyclerView(context).apply {
            layoutManager = LinearLayoutManager(context)
            this.adapter = adapter
            clipToPadding = false
            setPadding(0, 0, 0, context.dp(16))
            if (ImageLoader.lowSpecMode) itemAnimator = null
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                (context.resources.displayMetrics.heightPixels * 0.56f).toInt()
            )
        }
        root.addView(rv)

        if (loadedTracks.isEmpty()) {
            scope.launch {
                try {
                    val fetched = MotlyCore.fetchPlaylistTracks(playlist.id)
                    loadedTracks = fetched
                    currentTrackCount = fetched.size
                    statusTv.visibility = if (fetched.isEmpty()) View.VISIBLE else View.GONE
                    if (fetched.isEmpty()) {
                        statusTv.text = if (isVietnamese) "Chưa có bài hát nào trong playlist." else "No playable tracks found."
                    }
                    subTv.text = "$creatorLabel · ${fetched.size} tracks"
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
        val (sheet, root) = createStudioBottomSheet(context, expandImmediately = true)

        val headerRow = LinearLayout(context).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }
        val avatar = ImageView(context).apply {
            layoutParams = LinearLayout.LayoutParams(context.dp(68), context.dp(68))
            scaleType = ImageView.ScaleType.CENTER_CROP
            clipRoundedCorners(34)
            setBackgroundColor(UiColors.BG_CARD_ELEVATED)
            foreground = glassCardBackground(context, Color.TRANSPARENT, 0x20FFFFFF, 34, 1)
        }
        val infoCol = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f).apply {
                marginStart = context.dp(14)
                marginEnd = context.dp(8)
            }
        }
        val nameRow = LinearLayout(context).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }
        val nameTv = TextView(context).apply {
            text = str.loading
            typeface = UiFonts.bold
            setTextColor(UiColors.TEXT_PRIMARY)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 18f)
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
        }
        val verifiedIcon = ImageView(context).apply {
            layoutParams = LinearLayout.LayoutParams(context.dp(16), context.dp(16)).apply {
                marginStart = context.dp(5)
            }
            setImageDrawable(context.iconDrawable(IconId.VERIFIED, 16, UiColors.ACCENT_SKY))
            visibility = View.GONE
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        }
        nameRow.addView(nameTv)
        nameRow.addView(verifiedIcon)

        val statsTv = TextView(context).apply {
            typeface = UiFonts.regular
            tabularNums()
            setTextColor(UiColors.TEXT_SECONDARY)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 12.5f)
            setPadding(0, context.dp(2), 0, 0)
        }
        infoCol.addView(nameRow)
        infoCol.addView(statsTv)

        val followBtn = TextView(context).apply {
            text = str.followBtn
            typeface = UiFonts.bold
            setTextColor(Color.WHITE)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f)
            gravity = Gravity.CENTER
            minimumHeight = context.dp(42)
            setPadding(context.dp(16), context.dp(8), context.dp(16), context.dp(8))
            background = solidAccentButtonBg(context, UiColors.ACCENT_ORANGE, 999)
            visibility = View.GONE
        }

        headerRow.addView(avatar)
        headerRow.addView(infoCol)
        headerRow.addView(followBtn)
        root.addView(headerRow)

        val tabsRow = LinearLayout(context).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(0, context.dp(14), 0, context.dp(10))
        }
        root.addView(tabsRow)

        val rv = RecyclerView(context).apply {
            layoutManager = LinearLayoutManager(context)
            clipToPadding = false
            setPadding(0, 0, 0, context.dp(16))
            if (ImageLoader.lowSpecMode) itemAnimator = null
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                (context.resources.displayMetrics.heightPixels * 0.56f).toInt()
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
                nameTv.text = p.username
                verifiedIcon.visibility = if (p.verified) View.VISIBLE else View.GONE
                statsTv.text = "${p.followersCount} followers · ${p.trackCount} tracks"
                ImageLoader.loadInto(avatar, p.avatarUrl, 200, R.drawable.app_logo)

                var following = p.isFollowing
                fun updateFollowVisual() {
                    followBtn.visibility = View.VISIBLE
                    followBtn.text = if (following) str.followingBtn else str.followBtn
                    followBtn.background = if (following) {
                        rippleBackground(context, UiColors.BG_CARD, UiColors.STROKE_ACTIVE, 999)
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
        val (sheet, outerRoot) = createStudioBottomSheet(context, expandImmediately = true)

        val scroll = ScrollView(context).apply {
            isVerticalScrollBarEnabled = false
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            )
        }
        val root = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
        }
        scroll.addView(root)
        outerRoot.addView(scroll)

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
        header.addView(ImageView(context).apply {
            layoutParams = LinearLayout.LayoutParams(context.dp(22), context.dp(22)).apply {
                marginEnd = context.dp(10)
            }
            setImageDrawable(context.iconDrawable(IconId.EQUALIZER, 22, UiColors.ACCENT_ORANGE))
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        })
        header.addView(TextView(context).apply {
            text = str.eqTitle
            typeface = UiFonts.bold
            setTextColor(UiColors.TEXT_PRIMARY)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 18f)
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
        })
        val enableSwitch = makeSwitchCompat(context, eqEnabled) { checked ->
            eqEnabled = checked
            pushLivePatch()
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
                val chip = makeChipTextView(context, custom.name, true, leadingIcon = IconId.STAR) {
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

        val bandsCard = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(context.dp(12), context.dp(10), context.dp(12), context.dp(10))
            background = glassCardBackground(context, UiColors.BG_SURFACE, UiColors.STROKE_SUBTLE, 16)
        }
        val freqLabels = arrayOf("31Hz", "62Hz", "125Hz", "250Hz", "500Hz", "1kHz", "2kHz", "4kHz", "8kHz", "16kHz")
        val orangeTint = ColorStateList.valueOf(UiColors.ACCENT_ORANGE)
        val trackTint = ColorStateList.valueOf(0x30FFFFFF)
        val thumbTint = ColorStateList.valueOf(Color.WHITE)

        for (band in 0 until 10) {
            val row = LinearLayout(context).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
                minimumHeight = context.dp(40)
            }
            val fTv = TextView(context).apply {
                text = freqLabels[band]
                typeface = UiFonts.medium
                tabularNums()
                setTextColor(UiColors.TEXT_SECONDARY)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
                layoutParams = LinearLayout.LayoutParams(context.dp(48), ViewGroup.LayoutParams.WRAP_CONTENT)
            }
            val valTv = TextView(context).apply {
                text = String.format("%+.1f dB", gains[band])
                typeface = UiFonts.medium
                tabularNums()
                setTextColor(UiColors.TEXT_PRIMARY)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 11.5f)
                gravity = Gravity.END
                layoutParams = LinearLayout.LayoutParams(context.dp(58), ViewGroup.LayoutParams.WRAP_CONTENT)
            }
            val sb = SeekBar(context).apply {
                max = 240
                progress = ((gains[band] + 12f) * 10f).toInt().coerceIn(0, 240)
                progressTintList = orangeTint
                progressBackgroundTintList = trackTint
                thumbTintList = thumbTint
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
            bandsCard.addView(row)
        }
        root.addView(bandsCard)

        val saveBtn = makePrimaryButton(context, str.savePreset, leadingIcon = IconId.STAR) {
            val presetInput = EditText(context).apply {
                hint = if (isVietnamese) "Ví dụ: Bass Căng" else "My Studio Preset"
                typeface = UiFonts.regular
                setHintTextColor(UiColors.TEXT_MUTED)
                setTextColor(UiColors.TEXT_PRIMARY)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 15f)
                setSingleLine(true)
                minimumHeight = context.dp(48)
                setPadding(context.dp(14), context.dp(12), context.dp(14), context.dp(12))
                background = glassCardBackground(context, UiColors.BG_SURFACE, UiColors.STROKE_STRONG, cornerDp = 14)
            }
            showDarkModalDialog(
                context = context,
                title = str.savePreset,
                bodyContent = presetInput,
                confirmLabel = str.create,
                cancelLabel = str.cancel
            ) {
                val name = presetInput.text?.toString()?.trim().orEmpty()
                if (name.isNotEmpty()) {
                    customPresets.removeAll { it.name.equals(name, ignoreCase = true) }
                    customPresets.add(CustomEqPresetModel(name, gains.copyOf()))
                    rebuildPresetChips()
                    pushLivePatch()
                }
            }
        }.apply {
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            ).apply { topMargin = context.dp(14) }
        }
        root.addView(saveBtn)

        sheet.setContentView(outerRoot)
        sheet.show()
    }
}
