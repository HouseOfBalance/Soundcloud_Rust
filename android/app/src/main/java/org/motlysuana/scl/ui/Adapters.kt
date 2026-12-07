package org.motlysuana.scl.ui

import android.graphics.Color
import android.text.TextUtils
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.TextView
import androidx.recyclerview.widget.DiffUtil
import androidx.recyclerview.widget.RecyclerView
import org.motlysuana.scl.R
import org.motlysuana.scl.core.ImageLoader
import org.motlysuana.scl.core.LyricLineModel
import org.motlysuana.scl.core.PlaylistModel
import org.motlysuana.scl.core.StringsI18n
import org.motlysuana.scl.core.TrackModel
import org.motlysuana.scl.core.UserProfileModel

class TrackListAdapter(
    private val onTrackClick: (TrackModel, Int) -> Unit,
    private val onMoreClick: (TrackModel, Int) -> Unit,
    private val actionIcon: IconId = IconId.MORE_HORIZ,
    private val actionContentDesc: String = "More options"
) : RecyclerView.Adapter<TrackListAdapter.VH>() {

    private var items: List<TrackModel> = emptyList()
    private var playingTrackId: Long = 0L
    private var pinnedIds: Set<Long> = emptySet()

    fun submit(tracks: List<TrackModel>, activeId: Long = playingTrackId, offlineIds: Set<Long> = pinnedIds) {
        if (items === tracks && playingTrackId == activeId && pinnedIds == offlineIds) return
        val oldItems = items
        val oldActive = playingTrackId
        val oldPinned = pinnedIds
        items = tracks
        playingTrackId = activeId
        pinnedIds = offlineIds

        if (oldItems.isEmpty() || tracks.isEmpty()) {
            notifyDataSetChanged()
            return
        }
        val diff = DiffUtil.calculateDiff(object : DiffUtil.Callback() {
            override fun getOldListSize(): Int = oldItems.size
            override fun getNewListSize(): Int = tracks.size

            override fun areItemsTheSame(oldItemPosition: Int, newItemPosition: Int): Boolean =
                oldItems[oldItemPosition].id == tracks[newItemPosition].id

            override fun areContentsTheSame(oldItemPosition: Int, newItemPosition: Int): Boolean {
                val o = oldItems[oldItemPosition]
                val n = tracks[newItemPosition]
                return o == n &&
                    (o.id == oldActive) == (n.id == activeId) &&
                    oldPinned.contains(o.id) == offlineIds.contains(n.id)
            }
        })
        diff.dispatchUpdatesTo(this)
    }

    fun updatePlayingTrack(activeId: Long) {
        if (playingTrackId == activeId) return
        val prevId = playingTrackId
        playingTrackId = activeId
        for (i in items.indices) {
            val id = items[i].id
            if (id == prevId || id == activeId) {
                notifyItemChanged(i)
            }
        }
    }

    fun updatePinnedIds(offlineIds: Set<Long>) {
        if (pinnedIds == offlineIds) return
        val prev = pinnedIds
        pinnedIds = offlineIds
        for (i in items.indices) {
            val id = items[i].id
            if (prev.contains(id) != offlineIds.contains(id)) {
                notifyItemChanged(i)
            }
        }
    }

    fun currentItems(): List<TrackModel> = items

    class VH(
        val root: LinearLayout,
        val activeBar: View,
        val cover: ImageView,
        val titleView: TextView,
        val likedIcon: ImageView,
        val badgeView: TextView,
        val subView: TextView,
        val moreBtn: ImageView
    ) : RecyclerView.ViewHolder(root)

    override fun onCreateViewHolder(parent: ViewGroup, viewType: Int): VH {
        val ctx = parent.context
        val root = LinearLayout(ctx).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            minimumHeight = ctx.dp(64)
            layoutParams = RecyclerView.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            ).apply {
                bottomMargin = ctx.dp(2)
            }
            setPadding(ctx.dp(12), ctx.dp(8), ctx.dp(4), ctx.dp(8))
            isClickable = true
            isFocusable = true
        }

        val activeBar = View(ctx).apply {
            layoutParams = LinearLayout.LayoutParams(ctx.dp(3), ctx.dp(24)).apply {
                marginEnd = ctx.dp(9)
            }
            background = glassCardBackground(ctx, UiColors.ACCENT_ORANGE, 0, cornerDp = 99, strokePx = 0)
            visibility = View.GONE
        }

        val cover = ImageView(ctx).apply {
            layoutParams = LinearLayout.LayoutParams(ctx.dp(50), ctx.dp(50))
            scaleType = ImageView.ScaleType.CENTER_CROP
            setBackgroundColor(UiColors.BG_CARD_ELEVATED)
            clipRoundedCorners(10)
            foreground = glassCardBackground(ctx, Color.TRANSPARENT, 0x18FFFFFF, cornerDp = 10, strokePx = 1)
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        }

        val textCol = LinearLayout(ctx).apply {
            orientation = LinearLayout.VERTICAL
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f).apply {
                marginStart = ctx.dp(12)
                marginEnd = ctx.dp(4)
            }
        }

        val titleView = TextView(ctx).apply {
            typeface = UiFonts.medium
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 15f)
            setTextColor(UiColors.TEXT_PRIMARY)
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
        }

        val metaRow = LinearLayout(ctx).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            ).apply { topMargin = ctx.dp(3) }
        }

        val likedIcon = ImageView(ctx).apply {
            layoutParams = LinearLayout.LayoutParams(ctx.dp(13), ctx.dp(13)).apply {
                marginEnd = ctx.dp(5)
            }
            setImageDrawable(ctx.iconDrawable(IconId.HEART_FILLED, 13, UiColors.ACCENT_ORANGE))
            visibility = View.GONE
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        }

        val badgeView = TextView(ctx).apply {
            typeface = UiFonts.bold
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 9.5f)
            setPadding(ctx.dp(6), ctx.dp(1), ctx.dp(6), ctx.dp(1))
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            ).apply { marginEnd = ctx.dp(6) }
        }

        val subView = TextView(ctx).apply {
            typeface = UiFonts.regular
            tabularNums()
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f)
            setTextColor(UiColors.TEXT_SECONDARY)
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
        }

        metaRow.addView(likedIcon)
        metaRow.addView(badgeView)
        metaRow.addView(subView)
        textCol.addView(titleView)
        textCol.addView(metaRow)

        val moreBtn = makeIconButton(
            context = ctx,
            icon = actionIcon,
            sizeDp = 48,
            iconDp = 20,
            tint = UiColors.TEXT_SECONDARY,
            contentDesc = actionContentDesc
        ) {}

        root.addView(activeBar)
        root.addView(cover)
        root.addView(textCol)
        root.addView(moreBtn)
        return VH(root, activeBar, cover, titleView, likedIcon, badgeView, subView, moreBtn)
    }

    override fun onBindViewHolder(holder: VH, position: Int) {
        val ctx = holder.root.context
        val item = items[position]
        val isPlaying = item.id == playingTrackId
        val isPinned = pinnedIds.contains(item.id)

        holder.activeBar.visibility = if (isPlaying) View.VISIBLE else View.GONE
        holder.root.background = if (isPlaying) {
            rippleBackground(
                context = ctx,
                fillColor = 0x18FF5A1F,
                strokeColor = 0x36FF5A1F,
                cornerDp = 14,
                strokePx = 1,
                rippleColor = 0x28FF5A1F
            )
        } else {
            borderlessRipple(ctx, cornerDp = 12, rippleColor = 0x20FFFFFF)
        }

        holder.titleView.text = item.title
        holder.titleView.typeface = if (isPlaying) UiFonts.bold else UiFonts.medium
        holder.titleView.setTextColor(if (isPlaying) UiColors.ACCENT_ORANGE else UiColors.TEXT_PRIMARY)

        holder.likedIcon.visibility = if (item.liked) View.VISIBLE else View.GONE

        val durStr = StringsI18n.formatDuration(item.durationMs)
        holder.subView.text = "${item.artist} · $durStr"

        when {
            isPinned -> {
                holder.badgeView.visibility = View.VISIBLE
                holder.badgeView.text = "OFFLINE"
                holder.badgeView.setTextColor(UiColors.ACCENT_EMERALD)
                holder.badgeView.background = glassCardBackground(ctx, UiColors.ACCENT_EMERALD_SOFT, 0, 6, 0)
            }
            item.isGoPlus -> {
                holder.badgeView.visibility = View.VISIBLE
                holder.badgeView.text = "GO+"
                holder.badgeView.setTextColor(UiColors.ACCENT_ORANGE)
                holder.badgeView.background = glassCardBackground(ctx, UiColors.ACCENT_ORANGE_SOFT, 0, 6, 0)
            }
            else -> holder.badgeView.visibility = View.GONE
        }

        ImageLoader.loadInto(holder.cover, item.artworkUrl, targetPx = 150, placeholderRes = R.drawable.app_logo)

        holder.root.contentDescription = "${item.title}, ${item.artist}"
        holder.root.setOnClickListener {
            val pos = holder.bindingAdapterPosition
            if (pos in items.indices) onTrackClick(items[pos], pos)
        }
        holder.moreBtn.contentDescription = "$actionContentDesc: ${item.title}"
        holder.moreBtn.setOnClickListener {
            val pos = holder.bindingAdapterPosition
            if (pos in items.indices) onMoreClick(items[pos], pos)
        }
    }

    override fun getItemCount(): Int = items.size
}

class PlaylistListAdapter(
    private val onPlaylistClick: (PlaylistModel) -> Unit,
    private val onPlaylistLongOrMenu: ((PlaylistModel) -> Unit)? = null
) : RecyclerView.Adapter<PlaylistListAdapter.VH>() {

    private var items: List<PlaylistModel> = emptyList()

    fun submit(playlists: List<PlaylistModel>) {
        val old = items
        items = playlists
        if (old.isEmpty() || playlists.isEmpty()) {
            notifyDataSetChanged()
            return
        }
        val diff = DiffUtil.calculateDiff(object : DiffUtil.Callback() {
            override fun getOldListSize(): Int = old.size
            override fun getNewListSize(): Int = playlists.size
            override fun areItemsTheSame(oldItemPosition: Int, newItemPosition: Int): Boolean =
                old[oldItemPosition].id == playlists[newItemPosition].id
            override fun areContentsTheSame(oldItemPosition: Int, newItemPosition: Int): Boolean =
                old[oldItemPosition] == playlists[newItemPosition]
        })
        diff.dispatchUpdatesTo(this)
    }

    class VH(
        val root: LinearLayout,
        val cover: ImageView,
        val badge: TextView,
        val title: TextView,
        val subtitle: TextView,
        val menuBtn: ImageView,
        val chevronView: ImageView
    ) : RecyclerView.ViewHolder(root)

    override fun onCreateViewHolder(parent: ViewGroup, viewType: Int): VH {
        val ctx = parent.context
        val root = LinearLayout(ctx).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            minimumHeight = ctx.dp(72)
            layoutParams = RecyclerView.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            ).apply { bottomMargin = ctx.dp(8) }
            setPadding(ctx.dp(12), ctx.dp(10), ctx.dp(6), ctx.dp(10))
            background = rippleBackground(ctx, UiColors.BG_CARD, UiColors.STROKE_SUBTLE, cornerDp = 16)
            isClickable = true
            isFocusable = true
        }

        val cover = ImageView(ctx).apply {
            layoutParams = LinearLayout.LayoutParams(ctx.dp(56), ctx.dp(56))
            scaleType = ImageView.ScaleType.CENTER_CROP
            setBackgroundColor(UiColors.BG_CARD_ELEVATED)
            clipRoundedCorners(12)
            foreground = glassCardBackground(ctx, Color.TRANSPARENT, 0x1AFFFFFF, cornerDp = 12, strokePx = 1)
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        }

        val col = LinearLayout(ctx).apply {
            orientation = LinearLayout.VERTICAL
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f).apply {
                marginStart = ctx.dp(12)
                marginEnd = ctx.dp(6)
            }
        }

        val badge = TextView(ctx).apply {
            typeface = UiFonts.bold
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 9.5f)
            setPadding(ctx.dp(6), ctx.dp(1), ctx.dp(6), ctx.dp(1))
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            ).apply { bottomMargin = ctx.dp(3) }
        }

        val title = TextView(ctx).apply {
            typeface = UiFonts.medium
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 15f)
            setTextColor(UiColors.TEXT_PRIMARY)
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
        }

        val subtitle = TextView(ctx).apply {
            typeface = UiFonts.regular
            tabularNums()
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 12.5f)
            setTextColor(UiColors.TEXT_SECONDARY)
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
            setPadding(0, ctx.dp(1), 0, 0)
        }

        col.addView(badge)
        col.addView(title)
        col.addView(subtitle)

        val menuBtn = makeIconButton(
            context = ctx,
            icon = IconId.TRASH,
            sizeDp = 48,
            iconDp = 19,
            tint = UiColors.TEXT_SECONDARY,
            contentDesc = "Delete playlist"
        ) {}

        val chevronView = ImageView(ctx).apply {
            layoutParams = LinearLayout.LayoutParams(ctx.dp(32), ctx.dp(32)).apply {
                marginEnd = ctx.dp(4)
            }
            scaleType = ImageView.ScaleType.CENTER_INSIDE
            setImageDrawable(ctx.iconDrawable(IconId.CHEVRON_RIGHT, 18, UiColors.TEXT_MUTED))
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        }

        root.addView(cover)
        root.addView(col)
        root.addView(menuBtn)
        root.addView(chevronView)
        return VH(root, cover, badge, title, subtitle, menuBtn, chevronView)
    }

    override fun onBindViewHolder(holder: VH, position: Int) {
        val ctx = holder.root.context
        val pl = items[position]
        val topByte = (pl.id ushr 56) and 0xFFL
        val (badgeLabel, badgeFg, badgeBg) = when (topByte) {
            0x51L -> Triple("SPOTIFY", UiColors.ACCENT_EMERALD, UiColors.ACCENT_EMERALD_SOFT)
            0x52L -> Triple("YT MUSIC", UiColors.ACCENT_SKY, UiColors.ACCENT_SKY_SOFT)
            0x53L -> Triple("YOUTUBE", UiColors.ACCENT_ORANGE, UiColors.ACCENT_ORANGE_SOFT)
            else -> if (pl.isAlbum) {
                Triple("ALBUM", UiColors.ACCENT_SKY, UiColors.ACCENT_SKY_SOFT)
            } else {
                Triple("PLAYLIST", UiColors.ACCENT_ORANGE, UiColors.ACCENT_ORANGE_SOFT)
            }
        }
        holder.badge.text = badgeLabel
        holder.badge.setTextColor(badgeFg)
        holder.badge.background = glassCardBackground(ctx, badgeBg, 0, 6, 0)
        holder.title.text = pl.title
        holder.subtitle.text = "${pl.creator.ifEmpty { "MotlySCL" }} · ${pl.trackCount} tracks"

        val art = pl.artworkUrl ?: pl.tracks.firstOrNull()?.artworkUrl
        ImageLoader.loadInto(holder.cover, art, targetPx = 160, placeholderRes = R.drawable.app_logo)

        holder.root.contentDescription = "${pl.title}, ${pl.trackCount} tracks"
        holder.root.setOnClickListener {
            val pos = holder.bindingAdapterPosition
            if (pos in items.indices) onPlaylistClick(items[pos])
        }
        if (onPlaylistLongOrMenu != null) {
            holder.menuBtn.visibility = View.VISIBLE
            holder.chevronView.visibility = View.GONE
            holder.menuBtn.contentDescription = "Delete ${pl.title}"
            holder.menuBtn.setOnClickListener {
                val pos = holder.bindingAdapterPosition
                if (pos in items.indices) onPlaylistLongOrMenu.invoke(items[pos])
            }
        } else {
            holder.menuBtn.visibility = View.GONE
            holder.chevronView.visibility = View.VISIBLE
        }
    }

    override fun getItemCount(): Int = items.size
}

class ArtistListAdapter(
    private val onArtistClick: (UserProfileModel) -> Unit
) : RecyclerView.Adapter<ArtistListAdapter.VH>() {

    private var items: List<UserProfileModel> = emptyList()

    fun submit(users: List<UserProfileModel>) {
        val old = items
        items = users
        if (old.isEmpty() || users.isEmpty()) {
            notifyDataSetChanged()
            return
        }
        val diff = DiffUtil.calculateDiff(object : DiffUtil.Callback() {
            override fun getOldListSize(): Int = old.size
            override fun getNewListSize(): Int = users.size
            override fun areItemsTheSame(oldItemPosition: Int, newItemPosition: Int): Boolean =
                old[oldItemPosition].id == users[newItemPosition].id
            override fun areContentsTheSame(oldItemPosition: Int, newItemPosition: Int): Boolean =
                old[oldItemPosition] == users[newItemPosition]
        })
        diff.dispatchUpdatesTo(this)
    }

    class VH(
        val root: LinearLayout,
        val avatar: ImageView,
        val name: TextView,
        val verifiedIcon: ImageView,
        val sub: TextView
    ) : RecyclerView.ViewHolder(root)

    override fun onCreateViewHolder(parent: ViewGroup, viewType: Int): VH {
        val ctx = parent.context
        val root = LinearLayout(ctx).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            minimumHeight = ctx.dp(68)
            layoutParams = RecyclerView.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            ).apply { bottomMargin = ctx.dp(8) }
            setPadding(ctx.dp(12), ctx.dp(10), ctx.dp(12), ctx.dp(10))
            background = rippleBackground(ctx, UiColors.BG_CARD, UiColors.STROKE_SUBTLE, cornerDp = 16)
            isClickable = true
            isFocusable = true
        }
        val avatar = ImageView(ctx).apply {
            layoutParams = LinearLayout.LayoutParams(ctx.dp(52), ctx.dp(52))
            scaleType = ImageView.ScaleType.CENTER_CROP
            setBackgroundColor(UiColors.BG_CARD_ELEVATED)
            clipRoundedCorners(26)
            foreground = glassCardBackground(ctx, Color.TRANSPARENT, 0x1AFFFFFF, cornerDp = 26, strokePx = 1)
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        }
        val col = LinearLayout(ctx).apply {
            orientation = LinearLayout.VERTICAL
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f).apply {
                marginStart = ctx.dp(12)
                marginEnd = ctx.dp(8)
            }
        }
        val nameRow = LinearLayout(ctx).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }
        val name = TextView(ctx).apply {
            typeface = UiFonts.medium
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 15f)
            setTextColor(UiColors.TEXT_PRIMARY)
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
        }
        val verifiedIcon = ImageView(ctx).apply {
            layoutParams = LinearLayout.LayoutParams(ctx.dp(15), ctx.dp(15)).apply {
                marginStart = ctx.dp(5)
            }
            setImageDrawable(ctx.iconDrawable(IconId.VERIFIED, 15, UiColors.ACCENT_SKY))
            visibility = View.GONE
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        }
        nameRow.addView(name)
        nameRow.addView(verifiedIcon)

        val sub = TextView(ctx).apply {
            typeface = UiFonts.regular
            tabularNums()
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 12.5f)
            setTextColor(UiColors.TEXT_SECONDARY)
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
            setPadding(0, ctx.dp(2), 0, 0)
        }
        col.addView(nameRow)
        col.addView(sub)

        val chevron = ImageView(ctx).apply {
            layoutParams = LinearLayout.LayoutParams(ctx.dp(24), ctx.dp(24))
            scaleType = ImageView.ScaleType.CENTER_INSIDE
            setImageDrawable(ctx.iconDrawable(IconId.CHEVRON_RIGHT, 18, UiColors.TEXT_MUTED))
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        }

        root.addView(avatar)
        root.addView(col)
        root.addView(chevron)
        return VH(root, avatar, name, verifiedIcon, sub)
    }

    override fun onBindViewHolder(holder: VH, position: Int) {
        val u = items[position]
        holder.name.text = u.username
        holder.verifiedIcon.visibility = if (u.verified) View.VISIBLE else View.GONE
        holder.sub.text = "${u.followersCount} followers · ${u.trackCount} tracks"
        ImageLoader.loadInto(holder.avatar, u.avatarUrl, targetPx = 160, placeholderRes = R.drawable.app_logo)
        holder.root.contentDescription = u.username
        holder.root.setOnClickListener {
            val pos = holder.bindingAdapterPosition
            if (pos in items.indices) onArtistClick(items[pos])
        }
    }

    override fun getItemCount(): Int = items.size
}

class SyncedLyricsAdapter(
    private val onLineSeek: (Double) -> Unit
) : RecyclerView.Adapter<SyncedLyricsAdapter.VH>() {

    private var synced: List<LyricLineModel> = emptyList()
    private var plain: List<String> = emptyList()
    private var isSyncedMode: Boolean = false
    private var activeIndex: Int = -1

    fun submitSynced(lines: List<LyricLineModel>) {
        synced = lines
        plain = emptyList()
        isSyncedMode = true
        activeIndex = -1
        notifyDataSetChanged()
    }

    fun submitPlain(lines: List<String>) {
        synced = emptyList()
        plain = lines
        isSyncedMode = false
        activeIndex = -1
        notifyDataSetChanged()
    }

    fun updatePlaybackPosition(posSecs: Double): Int {
        if (!isSyncedMode || synced.isEmpty()) return -1
        var idx = -1
        val target = posSecs + 0.08
        for (i in synced.indices) {
            if (synced[i].timeSecs <= target) idx = i else break
        }
        if (idx != activeIndex) {
            val prev = activeIndex
            activeIndex = idx
            if (prev in synced.indices) notifyItemChanged(prev)
            if (idx in synced.indices) notifyItemChanged(idx)
        }
        return activeIndex
    }

    class VH(val lineView: TextView) : RecyclerView.ViewHolder(lineView)

    override fun onCreateViewHolder(parent: ViewGroup, viewType: Int): VH {
        val ctx = parent.context
        val tv = TextView(ctx).apply {
            layoutParams = RecyclerView.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            ).apply {
                bottomMargin = ctx.dp(4)
            }
            minimumHeight = ctx.dp(48)
            gravity = Gravity.CENTER_VERTICAL
            setPadding(ctx.dp(14), ctx.dp(10), ctx.dp(14), ctx.dp(10))
            setLineSpacing(0f, 1.15f)
        }
        return VH(tv)
    }

    override fun onBindViewHolder(holder: VH, position: Int) {
        val ctx = holder.lineView.context
        if (isSyncedMode) {
            val item = synced[position]
            val active = position == activeIndex
            holder.lineView.text = item.text.ifBlank { "···" }
            holder.lineView.typeface = if (active) UiFonts.bold else UiFonts.medium
            holder.lineView.setTextColor(if (active) UiColors.TEXT_PRIMARY else UiColors.TEXT_MUTED)
            holder.lineView.setTextSize(TypedValue.COMPLEX_UNIT_SP, if (active) 20f else 16.5f)
            holder.lineView.background = if (active) {
                rippleBackground(
                    context = ctx,
                    fillColor = 0x16FFFFFF,
                    strokeColor = 0x24FFFFFF,
                    cornerDp = 14,
                    strokePx = 1,
                    rippleColor = 0x28FFFFFF
                )
            } else {
                borderlessRipple(ctx, cornerDp = 12, rippleColor = 0x20FFFFFF)
            }
            holder.lineView.isClickable = true
            holder.lineView.isFocusable = true
            holder.lineView.setOnClickListener { onLineSeek(item.timeSecs) }
        } else {
            holder.lineView.text = plain[position]
            holder.lineView.typeface = UiFonts.medium
            holder.lineView.setTextColor(UiColors.TEXT_SECONDARY)
            holder.lineView.setTextSize(TypedValue.COMPLEX_UNIT_SP, 16.5f)
            holder.lineView.background = null
            holder.lineView.setOnClickListener(null)
            holder.lineView.isClickable = false
            holder.lineView.isFocusable = false
        }
    }

    override fun getItemCount(): Int = if (isSyncedMode) synced.size else plain.size
}
