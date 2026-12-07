package org.motlysuana.scl.core

import android.content.ComponentCallbacks2
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Color
import android.util.LruCache
import android.widget.ImageView
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.ByteArrayOutputStream
import java.net.HttpURLConnection
import java.net.URL

object ImageLoader {
    private const val DEFAULT_ACCENT_COLOR = 0xFFFF5A1F.toInt()
    private const val LOW_SPEC_CACHE_KB = 2 * 1024

    @Volatile
    var lowSpecMode: Boolean = false
        set(value) {
            if (field == value) return
            field = value
            cache.resize(if (value) LOW_SPEC_CACHE_KB else normalCacheKb)
        }

    @OptIn(ExperimentalCoroutinesApi::class)
    private val artworkIo = Dispatchers.IO.limitedParallelism(2)
    private val scope = CoroutineScope(SupervisorJob() + artworkIo)

    private val normalCacheKb: Int by lazy {
        val maxKb = (Runtime.getRuntime().maxMemory() / 1024L).toInt()
        (maxKb / 20).coerceIn(3 * 1024, 12 * 1024)
    }

    private val cache: LruCache<String, Bitmap> by lazy {
        object : LruCache<String, Bitmap>(if (lowSpecMode) LOW_SPEC_CACHE_KB else normalCacheKb) {
            override fun sizeOf(key: String, value: Bitmap): Int =
                (value.allocationByteCount / 1024).coerceAtLeast(1)
        }
    }

    private val colorCache = LruCache<String, Int>(64)

    fun getCached(url: String?, targetPx: Int): Bitmap? {
        if (url.isNullOrBlank()) return null
        val key = cacheKey(url, artworkSize(targetPx), lowSpecMode)
        synchronized(cache) {
            return cache.get(key)
        }
    }

    fun getCachedColor(url: String?): Int {
        val clean = url?.trim()?.takeIf { it.startsWith("https://") || it.startsWith("http://") }
            ?: return DEFAULT_ACCENT_COLOR
        synchronized(colorCache) {
            return colorCache.get(clean) ?: DEFAULT_ACCENT_COLOR
        }
    }

    fun loadInto(
        imageView: ImageView,
        url: String?,
        targetPx: Int = 160,
        placeholderRes: Int = 0,
        onColor: ((Int) -> Unit)? = null
    ) {
        val clean = url?.trim()?.takeIf { it.startsWith("https://") || it.startsWith("http://") }
        imageView.tag = clean
        if (clean == null) {
            if (placeholderRes != 0) imageView.setImageResource(placeholderRes)
            else imageView.setImageDrawable(null)
            onColor?.invoke(DEFAULT_ACCENT_COLOR)
            return
        }
        val key = cacheKey(clean, artworkSize(targetPx), lowSpecMode)
        val hit = synchronized(cache) { cache.get(key) }
        if (hit != null && !hit.isRecycled) {
            imageView.setImageBitmap(hit)
            if (onColor != null) {
                val cachedCol = synchronized(colorCache) { colorCache.get(clean) }
                if (cachedCol != null) {
                    onColor.invoke(cachedCol)
                } else {
                    val computed = extractDominantColor(hit)
                    synchronized(colorCache) { colorCache.put(clean, computed) }
                    onColor.invoke(computed)
                }
            }
            return
        }
        if (placeholderRes != 0) imageView.setImageResource(placeholderRes)
        else imageView.setImageDrawable(null)

        scope.launch {
            val bmp = fetchBitmap(clean, targetPx)
            if (bmp == null) {
                if (onColor != null) {
                    withContext(Dispatchers.Main) {
                        if (imageView.tag == clean) onColor.invoke(DEFAULT_ACCENT_COLOR)
                    }
                }
                return@launch
            }
            val col = getCachedColor(clean)
            withContext(Dispatchers.Main) {
                if (imageView.tag == clean) {
                    imageView.setImageBitmap(bmp)
                    onColor?.invoke(col)
                }
            }
        }
    }

    suspend fun fetchBitmap(url: String?, targetPx: Int = 384): Bitmap? = withContext(artworkIo) {
        val clean = url?.trim()?.takeIf { it.startsWith("https://") || it.startsWith("http://") }
            ?: return@withContext null
        val lowSpec = lowSpecMode
        val size = artworkSize(targetPx)
        val key = cacheKey(clean, size, lowSpec)
        synchronized(cache) { cache.get(key) }?.takeIf { !it.isRecycled }?.let { bmp ->
            if (synchronized(colorCache) { colorCache.get(clean) } == null) {
                val extracted = extractDominantColor(bmp)
                synchronized(colorCache) { colorCache.put(clean, extracted) }
            }
            return@withContext bmp
        }

        var conn: HttpURLConnection? = null
        try {
            conn = (URL(clean).openConnection() as HttpURLConnection).apply {
                connectTimeout = 5000
                readTimeout = 7000
                instanceFollowRedirects = true
                setRequestProperty("User-Agent", "MotlySCL/2.2.0 Android")
            }
            if (conn.responseCode !in 200..299) return@withContext null
            val bytes = conn.inputStream.use { input ->
                val bos = ByteArrayOutputStream(16 * 1024)
                val buf = ByteArray(8 * 1024)
                var total = 0
                while (true) {
                    val n = input.read(buf)
                    if (n <= 0) break
                    total += n
                    if (total > 2 * 1024 * 1024) return@withContext null
                    bos.write(buf, 0, n)
                }
                bos.toByteArray()
            }
            if (bytes.isEmpty()) return@withContext null

            val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
            BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
            if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return@withContext null

            val effectiveMax = if (lowSpec) (size * 3) / 4 else size
            val longestEdge = maxOf(bounds.outWidth, bounds.outHeight)
            var sample = 1
            while (longestEdge / sample / 2 >= effectiveMax) {
                sample *= 2
            }

            val decodeOpts = BitmapFactory.Options().apply {
                inSampleSize = sample
                inPreferredConfig = if (lowSpec) Bitmap.Config.RGB_565 else Bitmap.Config.ARGB_8888
            }
            val decoded = BitmapFactory.decodeByteArray(bytes, 0, bytes.size, decodeOpts)
                ?: return@withContext null
            val extractedColor = extractDominantColor(decoded)
            synchronized(colorCache) {
                colorCache.put(clean, extractedColor)
            }
            synchronized(cache) {
                if (lowSpec == lowSpecMode) cache.put(key, decoded)
            }
            decoded
        } catch (_: Throwable) {
            null
        } finally {
            conn?.disconnect()
        }
    }

    private fun extractDominantColor(bmp: Bitmap): Int {
        if (bmp.isRecycled || bmp.width <= 0 || bmp.height <= 0) return DEFAULT_ACCENT_COLOR
        return try {
            val w = bmp.width
            val h = bmp.height
            val steps = 6
            val hsv = FloatArray(3)
            var rSum = 0f
            var gSum = 0f
            var bSum = 0f
            var wSum = 0f

            for (gy in 0 until steps) {
                val y = ((h * (0.12f + 0.76f * (gy / (steps - 1f)))).toInt()).coerceIn(0, h - 1)
                for (gx in 0 until steps) {
                    val x = ((w * (0.12f + 0.76f * (gx / (steps - 1f)))).toInt()).coerceIn(0, w - 1)
                    val px = bmp.getPixel(x, y)
                    if (Color.alpha(px) < 128) continue
                    Color.colorToHSV(px, hsv)
                    val sat = hsv[1]
                    val bri = hsv[2]
                    if (bri < 0.12f) continue
                    val weight = if (sat >= 0.22f && bri in 0.18f..0.94f) {
                        1.2f + sat * 3.5f
                    } else {
                        0.25f
                    }
                    rSum += Color.red(px) * weight
                    gSum += Color.green(px) * weight
                    bSum += Color.blue(px) * weight
                    wSum += weight
                }
            }
            if (wSum <= 0.05f) return DEFAULT_ACCENT_COLOR
            val avgRgb = Color.rgb(
                (rSum / wSum).toInt().coerceIn(0, 255),
                (gSum / wSum).toInt().coerceIn(0, 255),
                (bSum / wSum).toInt().coerceIn(0, 255)
            )
            Color.colorToHSV(avgRgb, hsv)
            hsv[1] = if (hsv[1] < 0.18f) {
                (hsv[1] * 1.15f).coerceIn(0.08f, 0.35f)
            } else {
                (hsv[1] * 1.28f).coerceIn(0.38f, 0.86f)
            }
            hsv[2] = hsv[2].coerceIn(0.50f, 0.82f)
            Color.HSVToColor(hsv)
        } catch (_: Throwable) {
            DEFAULT_ACCENT_COLOR
        }
    }

    fun onTrimMemory(level: Int) {
        synchronized(cache) {
            if (level >= ComponentCallbacks2.TRIM_MEMORY_BACKGROUND ||
                level == ComponentCallbacks2.TRIM_MEMORY_RUNNING_LOW ||
                level == ComponentCallbacks2.TRIM_MEMORY_RUNNING_CRITICAL) {
                cache.evictAll()
            } else if (level >= ComponentCallbacks2.TRIM_MEMORY_RUNNING_MODERATE) {
                cache.trimToSize(cache.maxSize() / 2)
            }
        }
    }

    private fun artworkSize(targetPx: Int): Int = when {
        targetPx <= 160 -> 160
        targetPx <= 240 -> 240
        targetPx <= 384 -> 384
        else -> 500
    }

    private fun cacheKey(url: String, size: Int, lowSpec: Boolean): String =
        "$size:$lowSpec:$url"
}
