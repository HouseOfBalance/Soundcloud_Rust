package org.motlysuana.scl.ui

import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.RectF
import android.view.MotionEvent
import android.view.View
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
        color = 0x38FFFFFF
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

        val padX = context.dpF(6f)
        val usableW = (w - padX * 2f).coerceAtLeast(1f)
        val count = bars.size
        val step = usableW / count
        val barWidth = (step * 0.58f).coerceAtLeast(context.dpF(1.8f))
        val radius = barWidth / 2f
        val centerY = h * 0.5f
        val maxHalfH = (h * 0.44f).coerceAtLeast(context.dpF(4f))
        val minHalfH = context.dpF(2.5f)
        val activeFrac = if (scrubbing) scrubProgress else progress

        for (i in 0 until count) {
            val amp = bars[i].coerceIn(0.08f, 1f)
            val halfH = minHalfH + (maxHalfH - minHalfH) * amp
            val left = padX + i * step + (step - barWidth) * 0.5f
            barRect.set(left, centerY - halfH, left + barWidth, centerY + halfH)
            val barFrac = (i + 0.5f) / count.toFloat()
            val paint = if (barFrac <= activeFrac) playedPaint else unplayedPaint
            canvas.drawRoundRect(barRect, radius, radius, paint)
        }

        val playheadX = padX + usableW * activeFrac
        val dotR = if (scrubbing) context.dpF(6.5f) else context.dpF(4.5f)
        canvas.drawCircle(playheadX, centerY, dotR, thumbPaint)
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
