package org.motlysuana.scl.core

import android.app.ActivityManager
import android.content.Context
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.util.concurrent.atomic.AtomicLong

object MotlyCore {
    @JvmStatic
    private external fun nativeInit(filesDir: String, cacheDir: String): String

    @JvmStatic
    private external fun nativeInvoke(reqJson: String): String

    private fun interface NativeCallback {
        fun onComplete(response: String)
    }

    @JvmStatic
    private external fun nativeSubmit(id: Long, reqJson: String, callback: NativeCallback): Boolean

    @JvmStatic
    private external fun nativeCancel(id: Long)

    private val requestIds = AtomicLong()
    @Volatile
    private var appContext: Context? = null

    @Volatile
    private var initialized = false

    @Volatile
    var isDeviceLowRam: Boolean = false
        private set

    fun detectLowRamHardware(context: Context): Boolean {
        val am = context.getSystemService(Context.ACTIVITY_SERVICE) as? ActivityManager ?: return false
        if (am.isLowRamDevice) return true
        val memInfo = ActivityManager.MemoryInfo()
        am.getMemoryInfo(memInfo)
        val threeGb = 3L * 1024L * 1024L * 1024L
        return memInfo.totalMem in 1L until threeGb
    }

    fun attach(context: Context) {
        appContext = context.applicationContext
    }

    internal fun openBufferedSource(trackId: Long, source: LiveMediaSource): Boolean =
        initialized && source.open(trackId)

    @Synchronized
    private fun initialize() {
        if (initialized) return
        val appCtx = checkNotNull(appContext) { "MotlyCore requires an application context" }
        System.loadLibrary("motly_core")
        isDeviceLowRam = detectLowRamHardware(appCtx)
        val cfgExisted = File(appCtx.filesDir, "config.json").exists()
        val raw = nativeInit(appCtx.filesDir.absolutePath, appCtx.cacheDir.absolutePath)
        val parsed = JSONObject(raw)
        if (!parsed.optBoolean("ok", false)) {
            throw IllegalStateException(parsed.optString("error", "MotlyCore init failed"))
        }
        // Auto-enable Low-Spec mode on first launch for < 3 GB RAM / Android Go phones
        if (!cfgExisted && isDeviceLowRam) {
            val patch = JSONObject().put("low_spec", true)
            val req = JSONObject().put("cmd", "save_config").put("patch", patch)
            nativeInvoke(req.toString())
        }
        initialized = true
    }

    private suspend fun invoke(req: JSONObject): JSONObject = withContext(Dispatchers.IO) {
        initialize()
        val timeoutMs = when (req.optString("cmd")) {
            "prepare_track", "resolve_url" -> 180_000L
            else -> 45_000L
        }
        val raw = withTimeout(timeoutMs) {
            suspendCancellableCoroutine<String> { continuation ->
                val id = requestIds.incrementAndGet()
                val submitted = nativeSubmit(id, req.toString()) { response ->
                    continuation.resumeWith(Result.success(response))
                }
                if (submitted) {
                    continuation.invokeOnCancellation { nativeCancel(id) }
                } else {
                    continuation.resumeWith(Result.failure(IllegalStateException("MotlyCore could not queue request")))
                }
            }
        }
        val resp = JSONObject(raw)
        if (!resp.optBoolean("ok", false)) {
            throw RuntimeException(resp.optString("error", "Request failed"))
        }
        resp.optJSONObject("data") ?: JSONObject()
    }

    suspend fun bootstrap(): BootstrapData {
        val data = invoke(JSONObject().put("cmd", "bootstrap"))
        val cfg = ConfigModel.fromJson(data.optJSONObject("config"))
        ImageLoader.lowSpecMode = cfg.lowSpec || isDeviceLowRam
        return BootstrapData(
            config = cfg,
            user = UserModel.fromJson(data.optJSONObject("user")),
            session = SessionRestoreModel.fromJson(data.optJSONObject("session")),
            history = HistoryEntryModel.listFromJson(data.optJSONArray("history")),
            playlists = PlaylistModel.listFromJson(data.optJSONArray("playlists")),
            importedPlaylists = PlaylistModel.listFromJson(data.optJSONArray("imported_playlists")),
            offlineEntries = PinnedEntryModel.listFromJson(data.optJSONArray("offline_entries")),
            offlineBytes = data.optLong("offline_bytes", 0L),
            cacheBytes = data.optLong("cache_bytes", 0L),
            cacheTracks = data.optInt("cache_tracks", 0),
            adblockBlocked = data.optLong("adblock_blocked", 0L),
            tasteSummary = TasteSummaryModel.fromJson(data.optJSONObject("taste_summary")),
            chartGenres = ChartGenreModel.listFromJson(data.optJSONArray("chart_genres"))
        )
    }

    suspend fun verifySession(): UserModel? {
        val data = invoke(JSONObject().put("cmd", "verify_session"))
        return UserModel.fromJson(data.optJSONObject("user"))
    }

    suspend fun searchCatalog(query: String, source: String, vi: Boolean): List<TrackModel> {
        val data = invoke(JSONObject().put("cmd", "search_catalog").put("query", query)
            .put("source", source).put("hl", if (vi) "vi" else "en"))
        return TrackModel.listFromJson(data.optJSONArray("tracks"))
    }

    suspend fun searchTracks(
        query: String,
        source: String,
        offset: Int = 0,
        limit: Int = 20
    ): Triple<List<TrackModel>, Boolean, Long> {
        val req = JSONObject()
            .put("cmd", "search_tracks")
            .put("query", query)
            .put("source", source)
            .put("offset", offset)
            .put("limit", limit)
        val data = invoke(req)
        return Triple(
            TrackModel.listFromJson(data.optJSONArray("tracks")),
            data.optBoolean("has_more", false),
            data.optLong("adblock_blocked", 0L)
        )
    }

    suspend fun searchPlaylists(
        query: String,
        source: String,
        offset: Int = 0
    ): Pair<List<PlaylistModel>, Boolean> {
        val req = JSONObject()
            .put("cmd", "search_playlists")
            .put("query", query)
            .put("source", source)
            .put("offset", offset)
        val data = invoke(req)
        return Pair(
            PlaylistModel.listFromJson(data.optJSONArray("playlists")),
            data.optBoolean("has_more", false)
        )
    }

    suspend fun searchUsers(query: String, offset: Int = 0): Pair<List<UserProfileModel>, Boolean> {
        val req = JSONObject()
            .put("cmd", "search_users")
            .put("query", query)
            .put("offset", offset)
        val data = invoke(req)
        return Pair(
            UserProfileModel.listFromJson(data.optJSONArray("users")),
            data.optBoolean("has_more", false)
        )
    }

    suspend fun resolveUrl(url: String, autoSave: Boolean = true): ResolvedUrlResult {
        val req = JSONObject()
            .put("cmd", "resolve_url")
            .put("url", url)
            .put("auto_save", autoSave)
        val data = invoke(req)
        return when (data.optString("kind", "")) {
            "track" -> {
                val tr = TrackModel.fromJson(data.getJSONObject("track"))
                ResolvedUrlResult.Track(tr)
            }
            "playlist" -> {
                val pl = PlaylistModel.fromJson(data.getJSONObject("playlist"))
                val isImp = data.optBoolean("is_imported", pl.isImported)
                val saved = data.optJSONArray("imported_playlists")?.let { PlaylistModel.listFromJson(it) }
                ResolvedUrlResult.Playlist(pl, isImp, saved)
            }
            "user" -> ResolvedUrlResult.User(data.optLong("user_id", 0L))
            else -> throw RuntimeException("Unsupported music URL")
        }
    }

    suspend fun fetchHome(
        section: String,
        genre: Int = 0,
        kind: String = "trending",
        nextHref: String? = null
    ): Pair<List<TrackModel>, String?> {
        val req = JSONObject()
            .put("cmd", "fetch_home")
            .put("section", section)
            .put("genre", genre)
            .put("kind", kind)
        if (!nextHref.isNullOrEmpty()) req.put("next_href", nextHref)
        val data = invoke(req)
        return Pair(
            TrackModel.listFromJson(data.optJSONArray("tracks")),
            data.optNullableString("next_href")
        )
    }

    suspend fun startSmartMix(): Pair<List<TrackModel>, String> {
        val data = invoke(JSONObject().put("cmd", "start_smart_mix"))
        return Pair(
            TrackModel.listFromJson(data.optJSONArray("tracks")),
            data.optString("toast", "")
        )
    }

    suspend fun fetchSmartRadio(
        queue: List<TrackModel>,
        queueIndex: Int?,
        seedTrack: TrackModel? = null
    ): List<TrackModel> {
        val anchor = queueIndex?.takeIf { it in queue.indices } ?: queue.lastIndex
        val start = (anchor - 25).coerceAtLeast(0)
        val end = (anchor + 26).coerceAtMost(queue.size)
        val ids = JSONArray().apply { queue.forEach { put(it.id) } }
        val req = JSONObject()
            .put("cmd", "fetch_smart_radio")
            .put("queue_ids", ids)
            .put("queue", TrackModel.listToJson(queue.subList(start, end)))
        (seedTrack ?: queue.getOrNull(anchor))?.let { req.put("seed_track", it.toJson()) }
        val data = invoke(req)
        return TrackModel.listFromJson(data.optJSONArray("tracks"))
    }

    suspend fun recordListen(
        track: TrackModel,
        listenedSecs: Double,
        completed: Boolean
    ): TasteSummaryModel {
        val req = JSONObject()
            .put("cmd", "record_listen")
            .put("track", track.toJson())
            .put("listened_secs", listenedSecs)
            .put("completed", completed)
        val data = invoke(req)
        return TasteSummaryModel.fromJson(data.optJSONObject("taste_summary"))
    }

    suspend fun setRadioFeedback(track: TrackModel, more: Boolean): TasteSummaryModel {
        val data = invoke(JSONObject().put("cmd", "radio_feedback").put("track", track.toJson()).put("more", more))
        return TasteSummaryModel.fromJson(data.optJSONObject("taste_summary"))
    }

    suspend fun resetTaste(): TasteSummaryModel {
        val data = invoke(JSONObject().put("cmd", "reset_taste"))
        return TasteSummaryModel.fromJson(data.optJSONObject("taste_summary"))
    }

    suspend fun prepareTrack(
        track: TrackModel,
        preferHq: Boolean? = null
    ): PreparedTrack {
        if (track.catalogSource != null) {
            val audio = invoke(track.toJson().put("cmd", "catalog_audio"))
            return PreparedTrack(audio.getString("url"), audio.getString("source"), false,
                audio.getLong("duration_ms"), false, 0L)
        }
        val req = JSONObject()
            .put("cmd", "prepare_track")
            .put("track_id", track.id)
            .put("duration_ms", track.durationMs)
        if (preferHq != null) req.put("prefer_hq", preferHq)
        val data = invoke(req)
        return PreparedTrack(
            localPath = data.getString("local_path"),
            quality = data.optString("quality", "SQ"),
            isPreview = data.optBoolean("is_preview", false),
            resolvedDurationMs = data.optNullableLong("resolved_duration_ms"),
            cached = data.optBoolean("cached", false),
            adblockBlocked = data.optLong("adblock_blocked", 0L)
        )
    }

    suspend fun fetchLyrics(track: TrackModel): LyricsData {
        val req = JSONObject()
            .put("cmd", "fetch_lyrics")
            .put("track", track.toJson())
        val data = invoke(req)
        val kind = data.optString("kind", "not_found")
        val arr = data.optJSONArray("lines")
        return when (kind) {
            "synced" -> {
                val lines = ArrayList<LyricLineModel>()
                if (arr != null) {
                    for (i in 0 until arr.length()) {
                        val item = arr.optJSONObject(i) ?: continue
                        lines.add(
                            LyricLineModel(
                                timeSecs = item.optDouble("time_secs", 0.0),
                                text = item.optString("text", "")
                            )
                        )
                    }
                }
                LyricsData(kind = "synced", syncedLines = lines)
            }
            "plain" -> {
                val lines = ArrayList<String>()
                if (arr != null) {
                    for (i in 0 until arr.length()) {
                        lines.add(arr.optString(i, ""))
                    }
                }
                LyricsData(kind = "plain", plainLines = lines)
            }
            else -> LyricsData(kind = kind)
        }
    }

    suspend fun fetchWaveform(trackId: Long): FloatArray {
        val req = JSONObject()
            .put("cmd", "fetch_waveform")
            .put("track_id", trackId)
        val data = invoke(req)
        val arr = data.optJSONArray("bars") ?: return FloatArray(0)
        return FloatArray(arr.length()) { idx -> arr.optDouble(idx, 0.0).toFloat() }
    }

    suspend fun fetchArtist(userId: Long): ArtistDetailData {
        val req = JSONObject()
            .put("cmd", "fetch_artist")
            .put("user_id", userId)
        val data = invoke(req)
        return ArtistDetailData(
            profile = UserProfileModel.fromJson(data.getJSONObject("profile")),
            popular = TrackModel.listFromJson(data.optJSONArray("popular")),
            tracks = TrackModel.listFromJson(data.optJSONArray("tracks")),
            playlists = PlaylistModel.listFromJson(data.optJSONArray("playlists"))
        )
    }

    suspend fun toggleFollow(userId: Long, follow: Boolean): Boolean {
        val req = JSONObject()
            .put("cmd", "toggle_follow")
            .put("user_id", userId)
            .put("follow", follow)
        val data = invoke(req)
        return data.optBoolean("is_following", follow)
    }

    suspend fun fetchLikes(nextHref: String? = null): Pair<List<TrackModel>, String?> {
        val req = JSONObject().put("cmd", "fetch_likes")
        if (!nextHref.isNullOrEmpty()) req.put("next_href", nextHref)
        val data = invoke(req)
        return Pair(
            TrackModel.listFromJson(data.optJSONArray("tracks")),
            data.optNullableString("next_href")
        )
    }

    suspend fun toggleLike(track: TrackModel, liked: Boolean): Boolean {
        val req = JSONObject()
            .put("cmd", "toggle_like")
            .put("track", track.toJson())
            .put("track_id", track.id)
            .put("liked", liked)
        val data = invoke(req)
        return data.optBoolean("liked", liked)
    }

    suspend fun fetchPlaylists(): List<PlaylistModel> {
        val data = invoke(JSONObject().put("cmd", "fetch_playlists"))
        return PlaylistModel.listFromJson(data.optJSONArray("playlists"))
    }

    suspend fun fetchPlaylistTracks(playlistId: Long): List<TrackModel> {
        val u64Str = java.lang.Long.toUnsignedString(playlistId)
        val rawJson = """{"cmd":"fetch_playlist_tracks","playlist_id":$u64Str}"""
        val data = invokeRaw(rawJson)
        return TrackModel.listFromJson(data.optJSONArray("tracks"))
    }

    private suspend fun invokeRaw(rawReqJson: String): JSONObject = withContext(Dispatchers.IO) {
        val raw = nativeInvoke(rawReqJson)
        val resp = JSONObject(raw)
        if (!resp.optBoolean("ok", false)) {
            throw RuntimeException(resp.optString("error", "Request failed"))
        }
        resp.optJSONObject("data") ?: JSONObject()
    }

    suspend fun createPlaylist(
        title: String,
        trackIds: List<Long> = emptyList(),
        isPrivate: Boolean = false
    ): PlaylistModel {
        val ids = JSONArray()
        trackIds.forEach { ids.put(it) }
        val req = JSONObject()
            .put("cmd", "create_playlist")
            .put("title", title)
            .put("private", isPrivate)
            .put("track_ids", ids)
        val data = invoke(req)
        return PlaylistModel.fromJson(data.getJSONObject("playlist"))
    }

    suspend fun renamePlaylist(playlistId: Long, title: String) {
        val u64Str = java.lang.Long.toUnsignedString(playlistId)
        val escapedTitle = JSONObject.quote(title)
        invokeRaw("""{"cmd":"rename_playlist","playlist_id":$u64Str,"title":$escapedTitle}""")
    }

    suspend fun deletePlaylist(playlistId: Long): List<PlaylistModel>? {
        val u64Str = java.lang.Long.toUnsignedString(playlistId)
        val data = invokeRaw("""{"cmd":"delete_playlist","playlist_id":$u64Str}""")
        return data.optJSONArray("imported_playlists")?.let { PlaylistModel.listFromJson(it) }
    }

    suspend fun addToPlaylist(playlistId: Long, trackIds: List<Long>): Pair<Int, Int> {
        val arr = JSONArray()
        trackIds.forEach { arr.put(it) }
        val req = JSONObject()
            .put("cmd", "add_to_playlist")
            .put("playlist_id", playlistId)
            .put("track_ids", arr)
        val data = invoke(req)
        return Pair(data.optInt("appended", 0), data.optInt("track_count", 0))
    }

    suspend fun removeFromPlaylist(playlistId: Long, trackId: Long): Int {
        val req = JSONObject()
            .put("cmd", "remove_from_playlist")
            .put("playlist_id", playlistId)
            .put("track_id", trackId)
        val data = invoke(req)
        return data.optInt("track_count", 0)
    }

    suspend fun saveImportedPlaylist(playlist: PlaylistModel): List<PlaylistModel> {
        val u64Str = java.lang.Long.toUnsignedString(playlist.id)
        val plJson = playlist.toJson()
        val tracksJson = plJson.getJSONArray("tracks").toString()
        val raw = buildString {
            append("""{"cmd":"save_imported_playlist","playlist":{""")
            append(""""id":$u64Str,""")
            append(""""title":${JSONObject.quote(playlist.title)},""")
            append(""""creator":${JSONObject.quote(playlist.creator)},""")
            append(""""creator_id":${playlist.creatorId ?: "null"},""")
            append(""""is_album":${playlist.isAlbum},""")
            append(""""artwork_url":${if (playlist.artworkUrl != null) JSONObject.quote(playlist.artworkUrl) else "null"},""")
            append(""""track_count":${playlist.trackCount},""")
            append(""""tracks":$tracksJson}}""")
        }
        val data = invokeRaw(raw)
        return PlaylistModel.listFromJson(data.optJSONArray("imported_playlists"))
    }

    suspend fun recordHistory(track: TrackModel): List<HistoryEntryModel> {
        val req = JSONObject()
            .put("cmd", "record_history")
            .put("track", track.toJson())
        val data = invoke(req)
        return HistoryEntryModel.listFromJson(data.optJSONArray("history"))
    }

    suspend fun clearHistory() {
        invoke(JSONObject().put("cmd", "clear_history"))
    }

    suspend fun saveSession(
        queue: List<TrackModel>,
        queueIndex: Int?,
        positionSecs: Double,
        shuffle: Boolean,
        repeat: Int
    ) {
        val req = JSONObject()
            .put("cmd", "save_session")
            .put("queue", TrackModel.listToJson(queue))
            .put("position_secs", positionSecs)
            .put("shuffle", shuffle)
            .put("repeat", repeat)
        if (queueIndex != null && queueIndex >= 0) req.put("queue_index", queueIndex)
        invoke(req)
    }

    suspend fun pinOffline(tracks: List<TrackModel>): Pair<List<PinnedEntryModel>, Long> {
        val req = JSONObject()
            .put("cmd", "pin_offline")
            .put("tracks", TrackModel.listToJson(tracks))
        val data = invoke(req)
        return Pair(
            PinnedEntryModel.listFromJson(data.optJSONArray("offline_entries")),
            data.optLong("offline_bytes", 0L)
        )
    }

    suspend fun unpinOffline(trackId: Long): Pair<List<PinnedEntryModel>, Long> {
        val req = JSONObject()
            .put("cmd", "unpin_offline")
            .put("track_id", trackId)
        val data = invoke(req)
        return Pair(
            PinnedEntryModel.listFromJson(data.optJSONArray("offline_entries")),
            data.optLong("offline_bytes", 0L)
        )
    }

    suspend fun unpinAllOffline() {
        invoke(JSONObject().put("cmd", "unpin_all_offline"))
    }

    suspend fun getStorageStats(): StorageStatsModel {
        val data = invoke(JSONObject().put("cmd", "get_storage_stats"))
        val diagnostics = data.optJSONObject("stream_diagnostics")
        return StorageStatsModel(
            cacheBytes = data.optLong("cache_bytes", 0L),
            cacheTracks = data.optInt("cache_tracks", 0),
            cacheLimitMb = data.optLong("cache_limit_mb", 250L),
            offlineEntries = PinnedEntryModel.listFromJson(data.optJSONArray("offline_entries")),
            offlineBytes = data.optLong("offline_bytes", 0L),
            offlineRunning = data.optBoolean("offline_running", false),
            offlineWaiting = data.optInt("offline_waiting", 0),
            adblockBlocked = data.optLong("adblock_blocked", 0L),
            streamPrepareMs = diagnostics?.optLong("last_startup_ms") ?: 0L,
            hlsRetries = diagnostics?.optLong("hls_retries") ?: 0L
        )
    }

    suspend fun clearCache(protectedTrackId: Long?): Triple<Int, Long, Int> {
        val req = JSONObject().put("cmd", "clear_cache")
        if (protectedTrackId != null && protectedTrackId > 0L) {
            req.put("protected_track_id", protectedTrackId)
        }
        val data = invoke(req)
        return Triple(
            data.optInt("removed", 0),
            data.optLong("cache_bytes", 0L),
            data.optInt("cache_tracks", 0)
        )
    }

    suspend fun startOAuthLogin(fallbackOnly: Boolean = false): OAuthStartData {
        val req = JSONObject()
            .put("cmd", "start_oauth_login")
            .put("fallback_only", fallbackOnly)
        val data = invoke(req)
        return OAuthStartData(
            authUrl = data.getString("auth_url"),
            loginRequestId = data.getString("login_request_id"),
            apiHost = data.getString("api_host")
        )
    }

    suspend fun pollOAuthLogin(loginRequestId: String, apiHost: String): OAuthPollResult {
        val req = JSONObject()
            .put("cmd", "poll_oauth_login")
            .put("login_request_id", loginRequestId)
            .put("api_host", apiHost)
        val data = invoke(req)
        return when (data.optString("status", "pending")) {
            "completed" -> {
                val user = UserModel.fromJson(data.optJSONObject("user"))
                    ?: return OAuthPollResult.Failed("Missing user profile")
                OAuthPollResult.Completed(user)
            }
            "failed", "expired" -> OAuthPollResult.Failed(
                data.optString("error", "Sign-in expired")
            )
            else -> OAuthPollResult.Pending
        }
    }

    suspend fun signInToken(rawToken: String): UserModel {
        val req = JSONObject()
            .put("cmd", "sign_in_token")
            .put("token", rawToken)
        val data = invoke(req)
        return UserModel.fromJson(data.optJSONObject("user"))
            ?: throw RuntimeException("Verification failed")
    }

    suspend fun logout() {
        invoke(JSONObject().put("cmd", "logout"))
    }

    suspend fun saveConfigPatch(patch: JSONObject): ConfigModel {
        val req = JSONObject()
            .put("cmd", "save_config")
            .put("patch", patch)
        val data = invoke(req)
        val cfg = ConfigModel.fromJson(data.optJSONObject("config"))
        ImageLoader.lowSpecMode = cfg.lowSpec || isDeviceLowRam
        return cfg
    }

    fun looksLikeMusicUrl(input: String): Boolean {
        val s = input.trim().lowercase()
        if (s.isEmpty() || s.contains(' ')) return false
        return s.startsWith("spotify:") ||
            s.contains("soundcloud.com/") ||
            s.contains("open.spotify.com/") ||
            s.contains("play.spotify.com/") ||
            s.contains("youtube.com/") ||
            s.contains("youtu.be/")
    }
}
