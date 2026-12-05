package org.motlysuana.scl.ui

import android.text.TextUtils
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.TextView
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
    private val onMoreClick: (TrackModel, Int) -> Unit
) : RecyclerView.Adapter<TrackListAdapter.VH>() {

    private var items: List<TrackModel> = emptyList()
    private var playingTrackId: Long = 0L
    private var pinnedIds: Set<Long> = emptySet()

    fun submit(tracks: List<TrackModel>, activeId: Long = playingTrackId, offlineIds: Set<Long> = pinnedIds) {
        items = tracks
        playingTrackId = activeId
        pinnedIds = offlineIds
        notifyDataSetChanged()
    }

    fun updatePlayingTrack(activeId: Long) {
        if (playingTrackId == activeId) return
        playingTrackId = activeId
        notifyDataSetChanged()
    }

    fun updatePinnedIds(offlineIds: Set<Long>) {
        pinnedIds = offlineIds
        notifyDataSetChanged()
    }

    fun currentItems(): List<TrackModel> = items

    class VH(
        val root: LinearLayout,
        val cover: ImageView,
        val titleView: TextView,
        val subView: TextView,
        val badgeView: TextView,
        val moreBtn: TextView
    ) : RecyclerView.ViewHolder(root)

    override fun onCreateViewHolder(parent: ViewGroup, viewType: Int): VH {
        val ctx = parent.context
        val root = LinearLayout(ctx).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            layoutParams = RecyclerView.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            ).apply {
                bottomMargin = ctx.dp(6)
            }
            setPadding(ctx.dp(10), ctx.dp(8), ctx.dp(8), ctx.dp(8))
            background = glassCardBackground(ctx, UiColors.BG_CARD, UiColors.STROKE_SUBTLE, cornerDp = 14)
        }

        val cover = ImageView(ctx).apply {
            layoutParams = LinearLayout.LayoutParams(ctx.dp(48), ctx.dp(48))
            scaleType = ImageView.ScaleType.CENTER_CROP
            setBackgroundColor(UiColors.BG_CARD_ELEVATED)
            clipRoundedCorners(10)
        }

        val textCol = LinearLayout(ctx).apply {
            orientation = LinearLayout.VERTICAL
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f).apply {
                marginStart = ctx.dp(11)
                marginEnd = ctx.dp(6)
            }
        }

        val titleView = TextView(ctx).apply {
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
            setTextColor(UiColors.TEXT_PRIMARY)
            paint.isFakeBoldText = true
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
        }

        val metaRow = LinearLayout(ctx).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            ).apply { topMargin = ctx.dp(2) }
        }

        val badgeView = TextView(ctx).apply {
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 9.5f)
            paint.isFakeBoldText = true
            setPadding(ctx.dp(5), ctx.dp(1), ctx.dp(5), ctx.dp(1))
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            ).apply { marginEnd = ctx.dp(6) }
        }

        val subView = TextView(ctx).apply {
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
            setTextColor(UiColors.TEXT_SECONDARY)
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
        }

        metaRow.addView(badgeView)
        metaRow.addView(subView)
        textCol.addView(titleView)
        textCol.addView(metaRow)

        val moreBtn = TextView(ctx).apply {
            text = "⋯"
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 18f)
            setTextColor(UiColors.TEXT_SECONDARY)
            gravity = Gravity.CENTER
            layoutParams = LinearLayout.LayoutParams(ctx.dp(38), ctx.dp(38))
        }

        root.addView(cover)
        root.addView(textCol)
        root.addView(moreBtn)
        return VH(root, cover, titleView, subView, badgeView, moreBtn)
    }

    override fun onBindViewHolder(holder: VH, position: Int) {
        val ctx = holder.root.context
        val item = items[position]
        val isPlaying = item.id == playingTrackId
        val isPinned = pinnedIds.contains(item.id)

        holder.root.background = glassCardBackground(
            ctx,
            fillColor = if (isPlaying) 0xFF251A1C.toInt() else UiColors.BG_CARD,
            strokeColor = if (isPlaying) UiColors.STROKE_ACTIVE else UiColors.STROKE_SUBTLE,
            cornerDp = 14
        )
        holder.titleView.text = if (item.liked) "♥ ${item.title}" else item.title
        holder.titleView.setTextColor(if (isPlaying) UiColors.ACCENT_ORANGE else UiColors.TEXT_PRIMARY)

        val durStr = StringsI18n.formatDuration(item.durationMs)
        holder.subView.text = "${item.artist} · $durStr"

        when {
            isPinned -> {
                holder.badgeView.visibility = View.VISIBLE
                holder.badgeView.text = "OFFLINE"
                holder.badgeView.setTextColor(UiColors.ACCENT_EMERALD)
                holder.badgeView.background = glassCardBackground(ctx, UiColors.ACCENT_EMERALD_SOFT, 0, 5, 0)
            }
            item.isGoPlus -> {
                holder.badgeView.visibility = View.VISIBLE
                holder.badgeView.text = "GO+"
                holder.badgeView.setTextColor(UiColors.ACCENT_ORANGE)
                holder.badgeView.background = glassCardBackground(ctx, UiColors.ACCENT_ORANGE_SOFT, 0, 5, 0)
            }
            else -> holder.badgeView.visibility = View.GONE
        }

        ImageLoader.loadInto(holder.cover, item.artworkUrl, targetPx = 144, placeholderRes = R.drawable.app_logo)

        holder.root.setOnClickListener {
            val pos = holder.bindingAdapterPosition
            if (pos in items.indices) onTrackClick(items[pos], pos)
        }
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
        items = playlists
        notifyDataSetChanged()
    }

    class VH(
        val root: LinearLayout,
        val cover: ImageView,
        val badge: TextView,
        val title: TextView,
        val subtitle: TextView,
        val menuBtn: TextView
    ) : RecyclerView.ViewHolder(root)

    override fun onCreateViewHolder(parent: ViewGroup, viewType: Int): VH {
        val ctx = parent.context
        val root = LinearLayout(ctx).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            layoutParams = RecyclerView.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            ).apply { bottomMargin = ctx.dp(8) }
            setPadding(ctx.dp(10), ctx.dp(10), ctx.dp(10), ctx.dp(10))
            background = glassCardBackground(ctx, UiColors.BG_CARD, UiColors.STROKE_SUBTLE, cornerDp = 15)
        }

        val cover = ImageView(ctx).apply {
            layoutParams = LinearLayout.LayoutParams(ctx.dp(54), ctx.dp(54))
            scaleType = ImageView.ScaleType.CENTER_CROP
            setBackgroundColor(UiColors.BG_CARD_ELEVATED)
            clipRoundedCorners(11)
        }

        val col = LinearLayout(ctx).apply {
            orientation = LinearLayout.VERTICAL
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f).apply {
                marginStart = ctx.dp(12)
            }
        }

        val badge = TextView(ctx).apply {
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 9.5f)
            paint.isFakeBoldText = true
            setPadding(ctx.dp(6), ctx.dp(1), ctx.dp(6), ctx.dp(1))
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            ).apply { bottomMargin = ctx.dp(2) }
        }

        val title = TextView(ctx).apply {
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 14.5f)
            setTextColor(UiColors.TEXT_PRIMARY)
            paint.isFakeBoldText = true
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
        }

        val subtitle = TextView(ctx).apply {
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
            setTextColor(UiColors.TEXT_SECONDARY)
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
        }

        col.addView(badge)
        col.addView(title)
        col.addView(subtitle)

        val menuBtn = TextView(ctx).apply {
            text = "⋯"
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 18f)
            setTextColor(UiColors.TEXT_SECONDARY)
            gravity = Gravity.CENTER
            layoutParams = LinearLayout.LayoutParams(ctx.dp(36), ctx.dp(36))
        }

        root.addView(cover)
        root.addView(col)
        root.addView(menuBtn)
        return VH(root, cover, badge, title, subtitle, menuBtn)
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
        holder.badge.background = glassCardBackground(ctx, badgeBg, 0, 5, 0)
        holder.title.text = pl.title
        holder.subtitle.text = "${pl.creator.ifEmpty { "MotlySCL" }} · ${pl.trackCount} tracks"

        val art = pl.artworkUrl ?: pl.tracks.firstOrNull()?.artworkUrl
        ImageLoader.loadInto(holder.cover, art, targetPx = 160, placeholderRes = R.drawable.app_logo)

        holder.root.setOnClickListener { onPlaylistClick(pl) }
        if (onPlaylistLongOrMenu != null) {
            holder.menuBtn.visibility = View.VISIBLE
            holder.menuBtn.setOnClickListener { onPlaylistLongOrMenu.invoke(pl) }
        } else {
            holder.menuBtn.visibility = View.GONE
        }
    }

    override fun getItemCount(): Int = items.size
}

class ArtistListAdapter(
    private val onArtistClick: (UserProfileModel) -> Unit
) : RecyclerView.Adapter<ArtistListAdapter.VH>() {

    private var items: List<UserProfileModel> = emptyList()

    fun submit(users: List<UserProfileModel>) {
        items = users
        notifyDataSetChanged()
    }

    class VH(
        val root: LinearLayout,
        val avatar: ImageView,
        val name: TextView,
        val sub: TextView
    ) : RecyclerView.ViewHolder(root)

    override fun onCreateViewHolder(parent: ViewGroup, viewType: Int): VH {
        val ctx = parent.context
        val root = LinearLayout(ctx).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            layoutParams = RecyclerView.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            ).apply { bottomMargin = ctx.dp(8) }
            setPadding(ctx.dp(12), ctx.dp(10), ctx.dp(12), ctx.dp(10))
            background = glassCardBackground(ctx, UiColors.BG_CARD, UiColors.STROKE_SUBTLE, cornerDp = 15)
        }
        val avatar = ImageView(ctx).apply {
            layoutParams = LinearLayout.LayoutParams(ctx.dp(50), ctx.dp(50))
            scaleType = ImageView.ScaleType.CENTER_CROP
            setBackgroundColor(UiColors.BG_CARD_ELEVATED)
            clipRoundedCorners(25)
        }
        val col = LinearLayout(ctx).apply {
            orientation = LinearLayout.VERTICAL
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f).apply {
                marginStart = ctx.dp(12)
            }
        }
        val name = TextView(ctx).apply {
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 14.5f)
            setTextColor(UiColors.TEXT_PRIMARY)
            paint.isFakeBoldText = true
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
        }
        val sub = TextView(ctx).apply {
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
            setTextColor(UiColors.TEXT_SECONDARY)
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
        }
        col.addView(name)
        col.addView(sub)
        root.addView(avatar)
        root.addView(col)
        return VH(root, avatar, name, sub)
    }

    override fun onBindViewHolder(holder: VH, position: Int) {
        val u = items[position]
        holder.name.text = if (u.verified) "${u.username} ✓" else u.username
        holder.sub.text = "${u.followersCount} followers · ${u.trackCount} tracks"
        ImageLoader.loadInto(holder.avatar, u.avatarUrl, targetPx = 160, placeholderRes = R.drawable.app_logo)
        holder.root.setOnClickListener { onArtistClick(u) }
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
            )
            setPadding(ctx.dp(14), ctx.dp(9), ctx.dp(14), ctx.dp(9))
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 16f)
        }
        return VH(tv)
    }

    override fun onBindViewHolder(holder: VH, position: Int) {
        if (isSyncedMode) {
            val item = synced[position]
            val active = position == activeIndex
            holder.lineView.text = item.text
            holder.lineView.setTextColor(if (active) UiColors.ACCENT_ORANGE else 0xAAFFFFFF.toInt())
            holder.lineView.setTextSize(TypedValue.COMPLEX_UNIT_SP, if (active) 18.5f else 15.5f)
            holder.lineView.paint.isFakeBoldText = active
            holder.lineView.setOnClickListener { onLineSeek(item.timeSecs) }
        } else {
            holder.lineView.text = plain[position]
            holder.lineView.setTextColor(UiColors.TEXT_PRIMARY)
            holder.lineView.setTextSize(TypedValue.COMPLEX_UNIT_SP, 15.5f)
            holder.lineView.paint.isFakeBoldText = false
            holder.lineView.setOnClickListener(null)
        }
    }

    override fun getItemCount(): Int = if (isSyncedMode) synced.size else plain.size
}
