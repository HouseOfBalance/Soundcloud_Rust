package org.motlysuana.scl.core

import android.content.ComponentCallbacks2
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.util.LruCache
import android.widget.ImageView
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.ByteArrayOutputStream
import java.net.HttpURLConnection
import java.net.URL

object ImageLoader {
    @Volatile
    var lowSpecMode: Boolean = false

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    private val cache: LruCache<String, Bitmap> by lazy {
        val maxKb = (Runtime.getRuntime().maxMemory() / 1024L).toInt()
        // Keep bitmap cache ultra-lean (4 MB..18 MB max) for 1–2 GB RAM phones
        val targetKb = (maxKb / 14).coerceIn(4 * 1024, 18 * 1024)
        object : LruCache<String, Bitmap>(targetKb) {
            override fun sizeOf(key: String, value: Bitmap): Int =
                (value.allocationByteCount / 1024).coerceAtLeast(1)
        }
    }

    fun getCached(url: String?, targetPx: Int): Bitmap? {
        if (url.isNullOrBlank()) return null
        val key = cacheKey(url, targetPx)
        synchronized(cache) {
            return cache.get(key)
        }
    }

    fun loadInto(imageView: ImageView, url: String?, targetPx: Int = 160, placeholderRes: Int = 0) {
        val clean = url?.trim()?.takeIf { it.startsWith("https://") || it.startsWith("http://") }
        imageView.tag = clean
        if (clean == null) {
            if (placeholderRes != 0) imageView.setImageResource(placeholderRes)
            else imageView.setImageDrawable(null)
            return
        }
        val key = cacheKey(clean, targetPx)
        val hit = synchronized(cache) { cache.get(key) }
        if (hit != null && !hit.isRecycled) {
            imageView.setImageBitmap(hit)
            return
        }
        if (placeholderRes != 0) imageView.setImageResource(placeholderRes)
        else imageView.setImageDrawable(null)

        scope.launch {
            val bmp = fetchBitmap(clean, targetPx) ?: return@launch
            withContext(Dispatchers.Main) {
                if (imageView.tag == clean) {
                    imageView.setImageBitmap(bmp)
                }
            }
        }
    }

    suspend fun fetchBitmap(url: String?, targetPx: Int = 384): Bitmap? = withContext(Dispatchers.IO) {
        val clean = url?.trim()?.takeIf { it.startsWith("https://") || it.startsWith("http://") }
            ?: return@withContext null
        val key = cacheKey(clean, targetPx)
        synchronized(cache) { cache.get(key) }?.takeIf { !it.isRecycled }?.let { return@withContext it }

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

            val effectiveMax = if (lowSpecMode) (targetPx * 3) / 4 else targetPx
            var sample = 1
            while ((bounds.outWidth / (sample * 2)) >= effectiveMax &&
                (bounds.outHeight / (sample * 2)) >= effectiveMax
            ) {
                sample *= 2
            }

            val decodeOpts = BitmapFactory.Options().apply {
                inSampleSize = sample
                inPreferredConfig = if (lowSpecMode) Bitmap.Config.RGB_565 else Bitmap.Config.ARGB_8888
            }
            val decoded = BitmapFactory.decodeByteArray(bytes, 0, bytes.size, decodeOpts)
                ?: return@withContext null
            synchronized(cache) {
                cache.put(key, decoded)
            }
            decoded
        } catch (_: Throwable) {
            null
        } finally {
            conn?.disconnect()
        }
    }

    fun onTrimMemory(level: Int) {
        synchronized(cache) {
            if (level >= ComponentCallbacks2.TRIM_MEMORY_BACKGROUND ||
                level >= ComponentCallbacks2.TRIM_MEMORY_RUNNING_LOW
            ) {
                cache.evictAll()
            } else if (level >= ComponentCallbacks2.TRIM_MEMORY_RUNNING_MODERATE) {
                cache.trimToSize(cache.maxSize() / 2)
            }
        }
    }

    private fun cacheKey(url: String, targetPx: Int): String {
        val bucket = if (targetPx > 240) "hd" else "sm"
        val fmt = if (lowSpecMode) "565" else "8888"
        return "$bucket:$fmt:$url"
    }
}
