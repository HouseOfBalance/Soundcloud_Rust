package org.motlysuana.scl.ui

import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.RectF
import android.view.MotionEvent
import android.view.View
import org.motlysuana.scl.core.ImageLoader
import kotlin.math.abs
import kotlin.math.sin

class WaveformSeekView(context: Context) : View(context) {

    var onSeekConfirmed: ((fraction: Float) -> Unit)? = null
    var onScrubProgress: ((fraction: Float, scrubbing: Boolean) -> Unit)? = null

    private val barRect = RectF()
    private val playedPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = UiColors.ACCENT_ORANGE
        style = Paint.Style.FILL
    }
    private val unplayedPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = 0x36FFFFFF
        style = Paint.Style.FILL
    }
    private val playedReflectPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = 0x44FF5A1F
        style = Paint.Style.FILL
    }
    private val unplayedReflectPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = 0x16FFFFFF
        style = Paint.Style.FILL
    }
    private val scrubGlowPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = 0x38FF5A1F
        style = Paint.Style.FILL
    }
    private val thumbPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = 0xFFFFFFFF.toInt()
        style = Paint.Style.FILL
    }

    private var bars: FloatArray = defaultProceduralBars(84)
    private var progress: Float = 0f
    private var scrubbing: Boolean = false
    private var scrubProgress: Float = 0f

    val isScrubbing: Boolean get() = scrubbing

    init {
        contentDescription = "Audio waveform seek bar"
        isFocusable = true
    }

    fun setWaveformBars(rawBars: FloatArray?) {
        bars = if (rawBars == null || rawBars.isEmpty()) {
            defaultProceduralBars(84)
        } else {
            downsampleBars(rawBars, 84)
        }
        invalidate()
    }

    fun setProgressFraction(fraction: Float) {
        if (scrubbing) return
        val clamped = fraction.coerceIn(0f, 1f)
        if (abs(clamped - progress) >= 0.002f) {
            progress = clamped
            invalidate()
        }
    }

    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)
        val w = width.toFloat()
        val h = height.toFloat()
        if (w <= 0f || h <= 0f || bars.isEmpty()) return

        val lowSpec = ImageLoader.lowSpecMode
        val padX = context.dpF(6f)
        val usableW = (w - padX * 2f).coerceAtLeast(1f)
        val count = bars.size
        val step = usableW / count
        val barWidth = (step * 0.58f).coerceAtLeast(context.dpF(1.9f))
        val radius = barWidth * 0.5f
        val activeFrac = if (scrubbing) scrubProgress else progress

        if (lowSpec) {
            val centerY = h * 0.5f
            val maxHalfH = (h * 0.42f).coerceAtLeast(context.dpF(4f))
            val minHalfH = context.dpF(2.5f)
            for (i in 0 until count) {
                val amp = bars[i].coerceIn(0.08f, 1f)
                val halfH = minHalfH + (maxHalfH - minHalfH) * amp
                val left = padX + i * step + (step - barWidth) * 0.5f
                barRect.set(left, centerY - halfH, left + barWidth, centerY + halfH)
                val barFrac = (i + 0.5f) / count.toFloat()
                canvas.drawRoundRect(
                    barRect,
                    radius,
                    radius,
                    if (barFrac <= activeFrac) playedPaint else unplayedPaint
                )
            }
        } else {
            val baselineY = h * 0.64f
            val maxUpH = (h * 0.54f).coerceAtLeast(context.dpF(6f))
            val minUpH = context.dpF(3.5f)
            val gapPx = context.dpF(2f)

            for (i in 0 until count) {
                val amp = bars[i].coerceIn(0.08f, 1f)
                val upH = minUpH + (maxUpH - minUpH) * amp
                val downH = (upH * 0.36f).coerceAtLeast(context.dpF(2f))
                val left = padX + i * step + (step - barWidth) * 0.5f
                val played = ((i + 0.5f) / count.toFloat()) <= activeFrac

                barRect.set(left, baselineY - upH, left + barWidth, baselineY)
                canvas.drawRoundRect(
                    barRect,
                    radius,
                    radius,
                    if (played) playedPaint else unplayedPaint
                )

                val reflTop = baselineY + gapPx
                val reflBot = (reflTop + downH).coerceAtMost(h - context.dpF(2f))
                if (reflBot > reflTop) {
                    barRect.set(left, reflTop, left + barWidth, reflBot)
                    canvas.drawRoundRect(
                        barRect,
                        radius,
                        radius,
                        if (played) playedReflectPaint else unplayedReflectPaint
                    )
                }
            }
        }

        val playheadX = padX + usableW * activeFrac
        val headHalfH = (h * (if (scrubbing) 0.42f else 0.36f)).coerceAtLeast(context.dpF(8f))
        val midY = h * 0.5f

        if (scrubbing && !lowSpec) {
            val glowHalfW = context.dpF(5.5f)
            barRect.set(
                playheadX - glowHalfW,
                midY - headHalfH - context.dpF(2f),
                playheadX + glowHalfW,
                midY + headHalfH + context.dpF(2f)
            )
            canvas.drawRoundRect(barRect, glowHalfW, glowHalfW, scrubGlowPaint)
        }

        val pillHalfW = context.dpF(if (scrubbing) 1.9f else 1.5f)
        barRect.set(playheadX - pillHalfW, midY - headHalfH, playheadX + pillHalfW, midY + headHalfH)
        canvas.drawRoundRect(barRect, pillHalfW, pillHalfW, thumbPaint)
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        val padX = context.dpF(6f)
        val usableW = (width - padX * 2f).coerceAtLeast(1f)
        val frac = ((event.x - padX) / usableW).coerceIn(0f, 1f)

        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                parent?.requestDisallowInterceptTouchEvent(true)
                scrubbing = true
                scrubProgress = frac
                onScrubProgress?.invoke(frac, true)
                invalidate()
                return true
            }
            MotionEvent.ACTION_MOVE -> {
                scrubProgress = frac
                onScrubProgress?.invoke(frac, true)
                invalidate()
                return true
            }
            MotionEvent.ACTION_UP -> {
                scrubbing = false
                progress = frac
                onScrubProgress?.invoke(frac, false)
                onSeekConfirmed?.invoke(frac)
                parent?.requestDisallowInterceptTouchEvent(false)
                invalidate()
                return true
            }
            MotionEvent.ACTION_CANCEL -> {
                scrubbing = false
                onScrubProgress?.invoke(progress, false)
                parent?.requestDisallowInterceptTouchEvent(false)
                invalidate()
                return true
            }
        }
        return super.onTouchEvent(event)
    }

    companion object {
        private fun downsampleBars(src: FloatArray, targetCount: Int): FloatArray {
            if (src.size <= targetCount) return src.copyOf()
            val out = FloatArray(targetCount)
            for (i in 0 until targetCount) {
                val start = (i * src.size) / targetCount
                val end = (((i + 1) * src.size) / targetCount).coerceIn(start + 1, src.size)
                var sum = 0f
                for (j in start until end) {
                    sum += src[j].coerceAtLeast(0f)
                }
                out[i] = (sum / (end - start)).coerceIn(0.06f, 1f)
            }
            return out
        }

        private fun defaultProceduralBars(count: Int): FloatArray = FloatArray(count) { i ->
            val a = sin(i * 0.29).toFloat() * 0.28f
            val b = sin(i * 0.11 + 1.2).toFloat() * 0.22f
            (0.46f + a + b).coerceIn(0.14f, 0.96f)
        }
    }
}
