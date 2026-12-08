package org.motlysuana.scl.core

import org.json.JSONArray
import org.json.JSONObject

data class TrackModel(
    val id: Long,
    val urn: String,
    val title: String,
    val artist: String,
    val artistId: Long?,
    val artistUrn: String?,
    val artistAvatarUrl: String?,
    val durationMs: Long,
    val artworkUrl: String?,
    val permalinkUrl: String?,
    val trackAuthorization: String?,
    val isGoPlus: Boolean,
    val liked: Boolean
) {
    val catalogSource: String? get() = when {
        urn.startsWith("catalog:youtube:") -> "YouTube"
        urn.startsWith("catalog:spotify:") -> "Spotify"
        else -> null
    }

    fun hdArtworkUrl(): String? {
        val raw = artworkUrl?.trim()?.takeIf { it.isNotEmpty() } ?: return null
        for (tok in listOf("-t200x200.", "-large.", "-t300x300.", "-badge.")) {
            if (raw.contains(tok)) {
                return raw.replaceFirst(tok, "-t500x500.")
            }
        }
        return raw
    }

    fun toJson(): JSONObject = JSONObject().apply {
        put("id", id)
        put("urn", urn)
        put("title", title)
        put("artist", artist)
        if (artistId != null) put("artist_id", artistId) else put("artist_id", JSONObject.NULL)
        if (artistUrn != null) put("artist_urn", artistUrn) else put("artist_urn", JSONObject.NULL)
        if (artistAvatarUrl != null) put("artist_avatar_url", artistAvatarUrl) else put("artist_avatar_url", JSONObject.NULL)
        put("duration_ms", durationMs)
        if (artworkUrl != null) put("artwork_url", artworkUrl) else put("artwork_url", JSONObject.NULL)
        if (permalinkUrl != null) put("permalink_url", permalinkUrl) else put("permalink_url", JSONObject.NULL)
        if (trackAuthorization != null) put("track_authorization", trackAuthorization) else put("track_authorization", JSONObject.NULL)
        put("is_go_plus", isGoPlus)
        put("liked", liked)
    }

    companion object {
        fun fromJson(o: JSONObject): TrackModel = TrackModel(
            id = o.optLong("id", 0L),
            urn = o.optString("urn", ""),
            title = o.optString("title", ""),
            artist = o.optString("artist", "Unknown Artist"),
            artistId = o.optNullableLong("artist_id"),
            artistUrn = o.optNullableString("artist_urn"),
            artistAvatarUrl = o.optNullableString("artist_avatar_url"),
            durationMs = o.optLong("duration_ms", 0L),
            artworkUrl = o.optNullableString("artwork_url"),
            permalinkUrl = o.optNullableString("permalink_url"),
            trackAuthorization = o.optNullableString("track_authorization"),
            isGoPlus = o.optBoolean("is_go_plus", false),
            liked = o.optBoolean("liked", false)
        )

        fun listFromJson(arr: JSONArray?): List<TrackModel> {
            if (arr == null) return emptyList()
            val out = ArrayList<TrackModel>(arr.length())
            for (i in 0 until arr.length()) {
                val item = arr.optJSONObject(i) ?: continue
                val t = fromJson(item)
                if (t.id != 0L) out.add(t)
            }
            return out
        }

        fun listToJson(tracks: List<TrackModel>): JSONArray {
            val arr = JSONArray()
            for (t in tracks) arr.put(t.toJson())
            return arr
        }
    }
}

data class PlaylistModel(
    val id: Long,
    val title: String,
    val creator: String,
    val creatorId: Long?,
    val isAlbum: Boolean,
    val artworkUrl: String?,
    val trackCount: Int,
    val tracks: List<TrackModel>
) {
    val isImported: Boolean
        get() {
            val topByte = (id ushr 56) and 0xFFL
            return topByte in 0x51L..0x53L
        }

    fun toJson(): JSONObject = JSONObject().apply {
        put("id", id)
        put("title", title)
        put("creator", creator)
        if (creatorId != null) put("creator_id", creatorId) else put("creator_id", JSONObject.NULL)
        put("is_album", isAlbum)
        if (artworkUrl != null) put("artwork_url", artworkUrl) else put("artwork_url", JSONObject.NULL)
        put("track_count", trackCount)
        put("tracks", TrackModel.listToJson(tracks))
    }

    companion object {
        fun fromJson(o: JSONObject): PlaylistModel {
            val tracks = TrackModel.listFromJson(o.optJSONArray("tracks"))
            return PlaylistModel(
                id = o.optUnsignedLong("id"),
                title = o.optString("title", "Playlist"),
                creator = o.optString("creator", ""),
                creatorId = o.optNullableLong("creator_id"),
                isAlbum = o.optBoolean("is_album", false),
                artworkUrl = o.optNullableString("artwork_url"),
                trackCount = o.optInt("track_count", tracks.size),
                tracks = tracks
            )
        }

        fun listFromJson(arr: JSONArray?): List<PlaylistModel> {
            if (arr == null) return emptyList()
            val out = ArrayList<PlaylistModel>(arr.length())
            for (i in 0 until arr.length()) {
                val item = arr.optJSONObject(i) ?: continue
                out.add(fromJson(item))
            }
            return out
        }
    }
}

data class UserModel(
    val id: Long,
    val urn: String?,
    val username: String,
    val avatarUrl: String?,
    val permalinkUrl: String?,
    val subscriptionPlan: String?,
    val isGoPlus: Boolean
) {
    companion object {
        fun fromJson(o: JSONObject?): UserModel? {
            if (o == null) return null
            val id = o.optLong("id", 0L)
            if (id == 0L) return null
            return UserModel(
                id = id,
                urn = o.optNullableString("urn"),
                username = o.optString("username", "User"),
                avatarUrl = o.optNullableString("avatar_url"),
                permalinkUrl = o.optNullableString("permalink_url"),
                subscriptionPlan = o.optNullableString("subscription_plan"),
                isGoPlus = o.optBoolean("is_go_plus", false)
            )
        }
    }
}

data class UserProfileModel(
    val id: Long,
    val urn: String,
    val username: String,
    val fullName: String,
    val description: String?,
    val city: String?,
    val countryCode: String?,
    val avatarUrl: String?,
    val bannerUrl: String?,
    val permalinkUrl: String?,
    val followersCount: Long,
    val followingsCount: Long,
    val trackCount: Long,
    val playlistCount: Long,
    val likesCount: Long,
    val verified: Boolean,
    val isFollowing: Boolean
) {
    companion object {
        fun fromJson(o: JSONObject): UserProfileModel = UserProfileModel(
            id = o.optLong("id", 0L),
            urn = o.optString("urn", ""),
            username = o.optString("username", ""),
            fullName = o.optString("full_name", ""),
            description = o.optNullableString("description"),
            city = o.optNullableString("city"),
            countryCode = o.optNullableString("country_code"),
            avatarUrl = o.optNullableString("avatar_url"),
            bannerUrl = o.optNullableString("banner_url"),
            permalinkUrl = o.optNullableString("permalink_url"),
            followersCount = o.optLong("followers_count", 0L),
            followingsCount = o.optLong("followings_count", 0L),
            trackCount = o.optLong("track_count", 0L),
            playlistCount = o.optLong("playlist_count", 0L),
            likesCount = o.optLong("likes_count", 0L),
            verified = o.optBoolean("verified", false),
            isFollowing = o.optBoolean("is_following", false)
        )

        fun listFromJson(arr: JSONArray?): List<UserProfileModel> {
            if (arr == null) return emptyList()
            val out = ArrayList<UserProfileModel>(arr.length())
            for (i in 0 until arr.length()) {
                val item = arr.optJSONObject(i) ?: continue
                out.add(fromJson(item))
            }
            return out
        }
    }
}

data class HistoryEntryModel(
    val track: TrackModel,
    val playedAt: Long
) {
    companion object {
        fun listFromJson(arr: JSONArray?): List<HistoryEntryModel> {
            if (arr == null) return emptyList()
            val out = ArrayList<HistoryEntryModel>(arr.length())
            for (i in 0 until arr.length()) {
                val item = arr.optJSONObject(i) ?: continue
                val tObj = item.optJSONObject("track") ?: continue
                out.add(HistoryEntryModel(TrackModel.fromJson(tObj), item.optLong("played_at", 0L)))
            }
            return out
        }
    }
}

data class PinnedEntryModel(
    val track: TrackModel,
    val bytes: Long,
    val quality: String,
    val pinnedAt: Long
) {
    companion object {
        fun listFromJson(arr: JSONArray?): List<PinnedEntryModel> {
            if (arr == null) return emptyList()
            val out = ArrayList<PinnedEntryModel>(arr.length())
            for (i in 0 until arr.length()) {
                val item = arr.optJSONObject(i) ?: continue
                val tObj = item.optJSONObject("track") ?: continue
                out.add(
                    PinnedEntryModel(
                        track = TrackModel.fromJson(tObj),
                        bytes = item.optLong("bytes", 0L),
                        quality = item.optString("quality", "sq"),
                        pinnedAt = item.optLong("pinned_at", 0L)
                    )
                )
            }
            return out
        }
    }
}

data class CustomEqPresetModel(
    val name: String,
    val gains: FloatArray
) {
    fun toJson(): JSONObject = JSONObject().apply {
        put("name", name)
        val arr = JSONArray()
        for (i in 0 until 10) {
            arr.put((gains.getOrNull(i) ?: 0f).toDouble())
        }
        put("gains", arr)
    }

    companion object {
        fun fromJson(o: JSONObject): CustomEqPresetModel {
            val arr = o.optJSONArray("gains")
            val gains = FloatArray(10) { idx ->
                arr?.optDouble(idx, 0.0)?.toFloat() ?: 0f
            }
            return CustomEqPresetModel(o.optString("name", "Preset"), gains)
        }
    }
}

data class ConfigModel(
    val language: String = "english",
    val preferHq: Boolean = true,
    val audioCacheLimitMb: Long = 250L,
    val playbackSpeed: Float = 1.0f,
    val keepPitch: Boolean = false,
    val eqEnabled: Boolean = false,
    val eqGains: FloatArray = FloatArray(10),
    val eqCustomPresets: List<CustomEqPresetModel> = emptyList(),
    val crossfadeSecs: Float = 0.0f,
    val smartCrossfade: Boolean = true,
    val autoplayRadio: Boolean = true,
    val smartRadio: Boolean = true,
    val lowSpec: Boolean = false,
    val searchSource: String = "yt_music",
    val adblockEnabled: Boolean = true,
    val hidePreviewTracks: Boolean = false,
    val oauthApiHost: String? = null,
    val hasDirectToken: Boolean = false,
    val hasOAuthSession: Boolean = false
) {
    val isVietnamese: Boolean
        get() = language.equals("vietnamese", ignoreCase = true)

    companion object {
        fun fromJson(o: JSONObject?): ConfigModel {
            if (o == null) return ConfigModel()
            val gainsArr = o.optJSONArray("eq_gains")
            val gains = FloatArray(10) { i ->
                gainsArr?.optDouble(i, 0.0)?.toFloat() ?: 0f
            }
            val presetsArr = o.optJSONArray("eq_custom_presets")
            val presets = ArrayList<CustomEqPresetModel>()
            if (presetsArr != null) {
                for (i in 0 until presetsArr.length()) {
                    presetsArr.optJSONObject(i)?.let { presets.add(CustomEqPresetModel.fromJson(it)) }
                }
            }
            return ConfigModel(
                language = o.optString("language", "english"),
                preferHq = o.optBoolean("prefer_hq", true),
                audioCacheLimitMb = o.optLong("audio_cache_limit_mb", 250L),
                playbackSpeed = o.optDouble("playback_speed", 1.0).toFloat(),
                keepPitch = o.optBoolean("keep_pitch", false),
                eqEnabled = o.optBoolean("eq_enabled", false),
                eqGains = gains,
                eqCustomPresets = presets,
                crossfadeSecs = o.optDouble("crossfade_secs", 0.0).toFloat(),
                smartCrossfade = o.optBoolean("smart_crossfade", true),
                autoplayRadio = o.optBoolean("autoplay_radio", true),
                smartRadio = o.optBoolean("smart_radio", true),
                lowSpec = o.optBoolean("low_spec", false),
                searchSource = o.optString("search_source", "yt_music"),
                adblockEnabled = o.optBoolean("adblock_enabled", true),
                hidePreviewTracks = o.optBoolean("hide_preview_tracks", false),
                oauthApiHost = o.optNullableString("oauth_api_host"),
                hasDirectToken = !o.optNullableString("oauth_token").isNullOrEmpty(),
                hasOAuthSession = !o.optNullableString("oauth_session_id").isNullOrEmpty()
            )
        }
    }
}

data class TasteSummaryModel(
    val favoriteArtists: Int = 0,
    val totalArtists: Int = 0,
    val completedTracks: Int = 0,
    val totalFastSkips: Int = 0,
    val heroSubtitle: String = "",
    val settingsSubtitle: String = ""
) {
    companion object {
        fun fromJson(o: JSONObject?): TasteSummaryModel {
            if (o == null) return TasteSummaryModel()
            return TasteSummaryModel(
                favoriteArtists = o.optInt("favorite_artists", 0),
                totalArtists = o.optInt("total_artists", 0),
                completedTracks = o.optInt("completed_tracks", 0),
                totalFastSkips = o.optInt("total_fast_skips", 0),
                heroSubtitle = o.optString("hero_subtitle", ""),
                settingsSubtitle = o.optString("settings_subtitle", "")
            )
        }
    }
}

data class ChartGenreModel(
    val index: Int,
    val label: String,
    val tag: String
) {
    companion object {
        fun listFromJson(arr: JSONArray?): List<ChartGenreModel> {
            if (arr == null) return emptyList()
            val out = ArrayList<ChartGenreModel>(arr.length())
            for (i in 0 until arr.length()) {
                val item = arr.optJSONObject(i) ?: continue
                out.add(
                    ChartGenreModel(
                        index = item.optInt("index", i),
                        label = item.optString("label", "All"),
                        tag = item.optString("tag", "")
                    )
                )
            }
            return out
        }
    }
}

data class SessionRestoreModel(
    val queue: List<TrackModel>,
    val queueIndex: Int,
    val positionSecs: Double,
    val shuffle: Boolean,
    val repeat: Int
) {
    companion object {
        fun fromJson(o: JSONObject?): SessionRestoreModel? {
            if (o == null) return null
            val q = TrackModel.listFromJson(o.optJSONArray("queue"))
            if (q.isEmpty()) return null
            val idx = o.optInt("queue_index", 0).coerceIn(0, q.lastIndex)
            return SessionRestoreModel(
                queue = q,
                queueIndex = idx,
                positionSecs = o.optDouble("position_secs", 0.0).coerceAtLeast(0.0),
                shuffle = o.optBoolean("shuffle", false),
                repeat = o.optInt("repeat", 0).coerceIn(0, 2)
            )
        }
    }
}

data class BootstrapData(
    val config: ConfigModel,
    val user: UserModel?,
    val session: SessionRestoreModel?,
    val history: List<HistoryEntryModel>,
    val playlists: List<PlaylistModel>,
    val importedPlaylists: List<PlaylistModel>,
    val offlineEntries: List<PinnedEntryModel>,
    val offlineBytes: Long,
    val cacheBytes: Long,
    val cacheTracks: Int,
    val adblockBlocked: Long,
    val tasteSummary: TasteSummaryModel,
    val chartGenres: List<ChartGenreModel>
)

data class PreparedTrack(
    val localPath: String,
    val quality: String,
    val isPreview: Boolean,
    val resolvedDurationMs: Long?,
    val cached: Boolean,
    val adblockBlocked: Long
)

data class LyricLineModel(
    val timeSecs: Double,
    val text: String
)

data class LyricsData(
    val kind: String,
    val syncedLines: List<LyricLineModel> = emptyList(),
    val plainLines: List<String> = emptyList()
)

data class ArtistDetailData(
    val profile: UserProfileModel,
    val popular: List<TrackModel>,
    val tracks: List<TrackModel>,
    val playlists: List<PlaylistModel>
)

data class StorageStatsModel(
    val cacheBytes: Long,
    val cacheTracks: Int,
    val cacheLimitMb: Long,
    val offlineEntries: List<PinnedEntryModel>,
    val offlineBytes: Long,
    val offlineRunning: Boolean,
    val offlineWaiting: Int,
    val adblockBlocked: Long,
    val streamPrepareMs: Long = 0L,
    val hlsRetries: Long = 0L
)

data class OAuthStartData(
    val authUrl: String,
    val loginRequestId: String,
    val apiHost: String
)

sealed class OAuthPollResult {
    object Pending : OAuthPollResult()
    data class Completed(val user: UserModel) : OAuthPollResult()
    data class Failed(val error: String) : OAuthPollResult()
}

sealed class ResolvedUrlResult {
    data class Track(val track: TrackModel) : ResolvedUrlResult()
    data class Playlist(
        val playlist: PlaylistModel,
        val isImported: Boolean,
        val importedList: List<PlaylistModel>?
    ) : ResolvedUrlResult()
    data class User(val userId: Long) : ResolvedUrlResult()
}

internal fun JSONObject.optNullableString(key: String): String? {
    if (isNull(key)) return null
    val s = optString(key, "").trim()
    return s.ifEmpty { null }
}

internal fun JSONObject.optNullableLong(key: String): Long? {
    if (isNull(key) || !has(key)) return null
    val v = optLong(key, 0L)
    return if (v == 0L) null else v
}

internal fun JSONObject.optUnsignedLong(key: String): Long {
    val raw = opt(key) ?: return 0L
    return when (raw) {
        is Long -> raw
        is Int -> raw.toLong()
        is Number -> raw.toString().toULongOrNull()?.toLong() ?: raw.toLong()
        is String -> raw.toULongOrNull()?.toLong() ?: raw.toLongOrNull() ?: 0L
        else -> 0L
    }
}
