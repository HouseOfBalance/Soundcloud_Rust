package org.motlysuana.scl.ui

import android.content.Context
import android.content.res.ColorStateList
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.ColorFilter
import android.graphics.Matrix
import android.graphics.Paint
import android.graphics.Path
import android.graphics.PixelFormat
import android.graphics.Rect
import android.graphics.drawable.Drawable
import androidx.core.graphics.PathParser
import java.util.EnumMap

enum class IconId(val filled: Boolean, val pathData: String) {
    HOME(
        filled = false,
        pathData = "M3 10.5L12 3l9 7.5V20a1 1 0 0 1-1 1h-5v-6h-6v6H4a1 1 0 0 1-1-1v-9.5z"
    ),
    SEARCH(
        filled = false,
        pathData = "M11 4a7 7 0 1 0 0 14a7 7 0 1 0 0-14z M20 20l-3.85-3.85"
    ),
    LIBRARY(
        filled = false,
        pathData = "M4 4v16 M8 4v16 M12 4v16 M16 5l4 15"
    ),
    OFFLINE(
        filled = false,
        pathData = "M12 3a9 9 0 1 0 0 18a9 9 0 1 0 0-18z M12 7.5v6.5 M9.2 11.4L12 14.2l2.8-2.8 M8.5 16.8h7"
    ),
    SETTINGS(
        filled = false,
        pathData = "M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33a1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09a1.65 1.65 0 0 0-1-1.51a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82a1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09a1.65 1.65 0 0 0 1.51-1a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33h.08a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51a1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82v.08a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z M12 9a3 3 0 1 0 0 6a3 3 0 1 0 0-6z"
    ),
    PLAY(
        filled = true,
        pathData = "M7.5 5.2c0-1.1 1.2-1.8 2.1-1.2l10.2 6.8c.9.6.9 1.8 0 2.4L9.6 20c-.9.6-2.1-.1-2.1-1.2V5.2z"
    ),
    PAUSE(
        filled = true,
        pathData = "M6.5 5h3.5a1 1 0 0 1 1 1v12a1 1 0 0 1-1 1H6.5a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1z M14 5h3.5a1 1 0 0 1 1 1v12a1 1 0 0 1-1 1H14a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1z"
    ),
    SKIP_PREV(
        filled = true,
        pathData = "M6 5a1 1 0 0 1 1 1v12a1 1 0 0 1-2 0V6a1 1 0 0 1 1-1z M18.4 5.3c.9-.6 2.1.1 2.1 1.2v11c0 1.1-1.2 1.8-2.1 1.2l-8.5-5.5c-.8-.5-.8-1.9 0-2.4l8.5-5.5z"
    ),
    SKIP_NEXT(
        filled = true,
        pathData = "M5.6 5.3c-.9-.6-2.1.1-2.1 1.2v11c0 1.1 1.2 1.8 2.1 1.2l8.5-5.5c.8-.5.8-1.9 0-2.4L5.6 5.3z M18 5a1 1 0 0 1 1 1v12a1 1 0 0 1-2 0V6a1 1 0 0 1 1-1z"
    ),
    SHUFFLE(
        filled = false,
        pathData = "M16 3h5v5 M4 20L21 3 M21 16v5h-5 M15 15l6 6 M4 4l5 5"
    ),
    REPEAT(
        filled = false,
        pathData = "M17 2l4 4l-4 4 M3 11v-1a4 4 0 0 1 4-4h14 M7 22l-4-4l4-4 M21 13v1a4 4 0 0 1-4 4H3"
    ),
    REPEAT_ONE(
        filled = false,
        pathData = "M17 2l4 4l-4 4 M3 11v-1a4 4 0 0 1 4-4h14 M7 22l-4-4l4-4 M21 13v1a4 4 0 0 1-4 4H3 M11 10h1.5v4.5"
    ),
    HEART_OUTLINE(
        filled = false,
        pathData = "M20.84 4.61a5.5 5.5 0 0 0-7.78 0L12 5.67l-1.06-1.06a5.5 5.5 0 0 0-7.78 7.78l1.06 1.06L12 21.23l7.78-7.78l1.06-1.06a5.5 5.5 0 0 0 0-7.78z"
    ),
    HEART_FILLED(
        filled = true,
        pathData = "M20.84 4.61a5.5 5.5 0 0 0-7.78 0L12 5.67l-1.06-1.06a5.5 5.5 0 0 0-7.78 7.78l1.06 1.06L12 21.23l7.78-7.78l1.06-1.06a5.5 5.5 0 0 0 0-7.78z"
    ),
    DOWNLOAD(
        filled = false,
        pathData = "M12 3v12 M7 10l5 5l5-5 M5 20h14"
    ),
    CHECK(
        filled = false,
        pathData = "M20 6L9 17l-5-5"
    ),
    PLUS(
        filled = false,
        pathData = "M12 5v14 M5 12h14"
    ),
    PLAY_NEXT(
        filled = false,
        pathData = "M4 6l7 4.5L4 15V6z M14 7h6 M14 12h6 M4 19h16"
    ),
    QUEUE_LIST(
        filled = false,
        pathData = "M11 12H3 M16 6H3 M16 18H3 M18 9v6 M21 12h-6"
    ),
    MOON(
        filled = false,
        pathData = "M21 12.79A9 9 0 1 1 11.21 3A7 7 0 0 0 21 12.79z"
    ),
    EQUALIZER(
        filled = false,
        pathData = "M4 21v-7 M4 10V3 M12 21v-9 M12 8V3 M20 21v-5 M20 12V3 M2 14h4 M10 8h4 M18 16h4"
    ),
    SHIELD(
        filled = false,
        pathData = "M12 22s8-4 8-10V5l-8-3l-8 3v7c0 6 8 10 8 10z M9 12l2 2l4-4"
    ),
    LINK(
        filled = false,
        pathData = "M9 17H7A5 5 0 0 1 7 7h2 M15 7h2a5 5 0 1 1 0 10h-2 M8 12h8"
    ),
    CLIPBOARD(
        filled = false,
        pathData = "M16 4h2a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2h2 M9 2h6a1 1 0 0 1 1 1v2a1 1 0 0 1-1 1H9a1 1 0 0 1-1-1V3a1 1 0 0 1 1-1z"
    ),
    REFRESH(
        filled = false,
        pathData = "M21 4v6h-6 M3 20v-6h6 M3.51 9a9 9 0 0 1 14.85-3.36L21 10 M3 14l2.64 4.36A9 9 0 0 0 20.49 15"
    ),
    MORE_HORIZ(
        filled = true,
        pathData = "M5 10.25a1.75 1.75 0 1 0 0 3.5a1.75 1.75 0 1 0 0-3.5z M12 10.25a1.75 1.75 0 1 0 0 3.5a1.75 1.75 0 1 0 0-3.5z M19 10.25a1.75 1.75 0 1 0 0 3.5a1.75 1.75 0 1 0 0-3.5z"
    ),
    CHEVRON_DOWN(
        filled = false,
        pathData = "M6 9l6 6l6-6"
    ),
    CHEVRON_RIGHT(
        filled = false,
        pathData = "M9 18l6-6l-6-6"
    ),
    CLOSE(
        filled = false,
        pathData = "M18 6L6 18 M6 6l12 12"
    ),
    TRASH(
        filled = false,
        pathData = "M3 6h18 M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6 M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2 M10 11v6 M14 11v6"
    ),
    USER(
        filled = false,
        pathData = "M20 21v-2a4 4 0 0 0-4-4H8a4 4 0 0 0-4 4v2 M12 3a4 4 0 1 0 0 8a4 4 0 1 0 0-8z"
    ),
    SPARKLES(
        filled = false,
        pathData = "M12 3l1.9 5.1L19 10l-5.1 1.9L12 17l-1.9-5.1L5 10l5.1-1.9L12 3z M19 15l.9 2.1L22 18l-2.1.9L19 21l-.9-2.1L16 18l2.1-.9L19 15z"
    ),
    MUSIC_NOTE(
        filled = false,
        pathData = "M9 18V5l12-2v13 M6 15a3 3 0 1 0 0 6a3 3 0 1 0 0-6z M18 13a3 3 0 1 0 0 6a3 3 0 1 0 0-6z"
    ),
    RADIO(
        filled = false,
        pathData = "M12 10a2 2 0 1 0 0 4a2 2 0 1 0 0-4z M16.24 7.76a6 6 0 0 1 0 8.49 M7.76 16.24a6 6 0 0 1 0-8.49 M19.07 4.93a10 10 0 0 1 0 14.14 M4.93 19.07a10 10 0 0 1 0-14.14"
    ),
    STAR(
        filled = false,
        pathData = "M12 2l3.09 6.26L22 9.27l-5 4.87l1.18 6.88L12 17.77l-6.18 3.25L7 14.14L2 9.27l6.91-1.01L12 2z"
    ),
    EDIT(
        filled = false,
        pathData = "M17 3a2.83 2.83 0 1 1 4 4L7.5 20.5L2 22l1.5-5.5L17 3z"
    ),
    VERIFIED(
        filled = false,
        pathData = "M9 12l2 2l4-4 M12 2a10 10 0 1 0 0 20a10 10 0 1 0 0-20z"
    )
}

private object VectorPathCache {
    private val cache = EnumMap<IconId, Path>(IconId::class.java)

    @Synchronized
    fun get(id: IconId): Path {
        cache[id]?.let { return it }
        val parsed = try {
            PathParser.createPathFromPathData(id.pathData) ?: Path()
        } catch (_: Throwable) {
            Path()
        }
        cache[id] = parsed
        return parsed
    }
}

class VectorIconDrawable(
    private val id: IconId,
    private val sizePx: Int,
    initialTint: Int = UiColors.TEXT_PRIMARY,
    private val strokeWidthDp: Float = 1.85f,
    private val density: Float = 2.75f
) : Drawable() {

    private var tintColor: Int = initialTint
    private var drawAlpha: Int = 255

    private val scaledPath = Path()
    private val matrix = Matrix()
    private val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = if (id.filled) Paint.Style.FILL else Paint.Style.STROKE
        strokeCap = Paint.Cap.ROUND
        strokeJoin = Paint.Join.ROUND
    }

    init {
        setBounds(0, 0, sizePx, sizePx)
    }

    override fun getIntrinsicWidth(): Int = sizePx

    override fun getIntrinsicHeight(): Int = sizePx

    override fun onBoundsChange(bounds: Rect) {
        super.onBoundsChange(bounds)
        rebuildScaledPath(bounds)
    }

    private fun rebuildScaledPath(b: Rect) {
        val bw = b.width().toFloat()
        val bh = b.height().toFloat()
        if (bw <= 0f || bh <= 0f) return
        val minDim = minOf(bw, bh)
        val scale = minDim / 24f
        val dx = b.left + (bw - 24f * scale) * 0.5f
        val dy = b.top + (bh - 24f * scale) * 0.5f

        matrix.reset()
        matrix.postScale(scale, scale)
        matrix.postTranslate(dx, dy)
        VectorPathCache.get(id).transform(matrix, scaledPath)

        if (!id.filled) {
            paint.strokeWidth = (strokeWidthDp * scale).coerceAtLeast(density * 1.1f)
        }
    }

    override fun draw(canvas: Canvas) {
        if (bounds.isEmpty) return
        if (scaledPath.isEmpty) {
            rebuildScaledPath(bounds)
        }
        val combinedAlpha = (Color.alpha(tintColor) * drawAlpha) / 255
        paint.color = Color.argb(
            combinedAlpha,
            Color.red(tintColor),
            Color.green(tintColor),
            Color.blue(tintColor)
        )
        canvas.drawPath(scaledPath, paint)
    }

    override fun setAlpha(alpha: Int) {
        val clamped = alpha.coerceIn(0, 255)
        if (drawAlpha != clamped) {
            drawAlpha = clamped
            invalidateSelf()
        }
    }

    override fun getAlpha(): Int = drawAlpha

    override fun setColorFilter(colorFilter: ColorFilter?) {
        paint.colorFilter = colorFilter
        invalidateSelf()
    }

    override fun setTint(tintColor: Int) {
        this.tintColor = tintColor
        invalidateSelf()
    }

    override fun setTintList(tint: ColorStateList?) {
        if (tint != null) {
            this.tintColor = tint.defaultColor
            invalidateSelf()
        }
    }

    @Deprecated("Deprecated in Java")
    override fun getOpacity(): Int = PixelFormat.TRANSLUCENT
}

fun Context.iconDrawable(
    id: IconId,
    sizeDp: Int = 22,
    tint: Int = UiColors.TEXT_PRIMARY,
    strokeWidthDp: Float = 1.85f
): VectorIconDrawable = VectorIconDrawable(
    id = id,
    sizePx = dp(sizeDp),
    initialTint = tint,
    strokeWidthDp = strokeWidthDp,
    density = resources.displayMetrics.density
)
