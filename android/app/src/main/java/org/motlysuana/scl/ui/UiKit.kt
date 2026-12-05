package org.motlysuana.scl.ui

import android.content.Context
import android.graphics.Color
import android.graphics.Outline
import android.graphics.drawable.GradientDrawable
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.view.ViewOutlineProvider
import android.widget.TextView

object UiColors {
    const val BG_DEEP = 0xFF0B0D13.toInt()
    const val BG_SURFACE = 0xFF131722.toInt()
    const val BG_CARD = 0xFF191F2E.toInt()
    const val BG_CARD_ELEVATED = 0xFF21283B.toInt()
    const val BG_GLASS = 0xE6151A27.toInt()
    const val STROKE_SUBTLE = 0x26FFFFFF
    const val STROKE_ACTIVE = 0x88FF5500.toInt()
    const val ACCENT_ORANGE = 0xFFFF5500.toInt()
    const val ACCENT_ORANGE_SOFT = 0x2EFF5500
    const val ACCENT_EMERALD = 0xFF34D399.toInt()
    const val ACCENT_EMERALD_SOFT = 0x2934D399
    const val ACCENT_SKY = 0xFF38BDF8.toInt()
    const val ACCENT_SKY_SOFT = 0x2938BDF8
    const val TEXT_PRIMARY = 0xFFF8FAFC.toInt()
    const val TEXT_SECONDARY = 0xFF94A3B8.toInt()
    const val TEXT_MUTED = 0xFF64748B.toInt()
    const val DANGER = 0xFFEF4444.toInt()
}

fun Context.dp(value: Int): Int =
    (value * resources.displayMetrics.density + 0.5f).toInt()

fun Context.dpF(value: Float): Float =
    value * resources.displayMetrics.density

fun View.dp(value: Int): Int = context.dp(value)

fun glassCardBackground(
    context: Context,
    fillColor: Int = UiColors.BG_CARD,
    strokeColor: Int = UiColors.STROKE_SUBTLE,
    cornerDp: Int = 16,
    strokePx: Int = 1
): GradientDrawable = GradientDrawable().apply {
    shape = GradientDrawable.RECTANGLE
    cornerRadius = context.dpF(cornerDp.toFloat())
    setColor(fillColor)
    if (strokePx > 0) {
        setStroke(strokePx, strokeColor)
    }
}

fun heroGradientBackground(context: Context, cornerDp: Int = 20): GradientDrawable =
    GradientDrawable(
        GradientDrawable.Orientation.TL_BR,
        intArrayOf(0xFF2A1614.toInt(), 0xFF181D2C.toInt(), 0xFF121724.toInt())
    ).apply {
        shape = GradientDrawable.RECTANGLE
        cornerRadius = context.dpF(cornerDp.toFloat())
        setStroke(1, 0x44FF5500)
    }

fun pillBackground(
    context: Context,
    selected: Boolean,
    activeFill: Int = UiColors.ACCENT_ORANGE_SOFT,
    activeStroke: Int = UiColors.ACCENT_ORANGE
): GradientDrawable = GradientDrawable().apply {
    shape = GradientDrawable.RECTANGLE
    cornerRadius = context.dpF(999f)
    if (selected) {
        setColor(activeFill)
        setStroke(context.dp(1), activeStroke)
    } else {
        setColor(UiColors.BG_CARD)
        setStroke(1, UiColors.STROKE_SUBTLE)
    }
}

fun solidAccentButtonBg(
    context: Context,
    color: Int = UiColors.ACCENT_ORANGE,
    cornerDp: Int = 999
): GradientDrawable = GradientDrawable().apply {
    shape = GradientDrawable.RECTANGLE
    cornerRadius = context.dpF(cornerDp.toFloat())
    setColor(color)
}

fun View.clipRoundedCorners(cornerDp: Int) {
    val radiusPx = context.dpF(cornerDp.toFloat())
    outlineProvider = object : ViewOutlineProvider() {
        override fun getOutline(view: View, outline: Outline) {
            outline.setRoundRect(0, 0, view.width, view.height, radiusPx)
        }
    }
    clipToOutline = true
}

fun makeChipTextView(
    context: Context,
    label: String,
    selected: Boolean,
    onClick: () -> Unit
): TextView = TextView(context).apply {
    text = label
    setTextSize(TypedValue.COMPLEX_UNIT_SP, 12.5f)
    setTextColor(if (selected) UiColors.TEXT_PRIMARY else UiColors.TEXT_SECONDARY)
    paint.isFakeBoldText = selected
    gravity = Gravity.CENTER
    setPadding(context.dp(14), context.dp(7), context.dp(14), context.dp(7))
    background = pillBackground(context, selected)
    setOnClickListener { onClick() }
}

fun makePrimaryButton(
    context: Context,
    label: String,
    bgColor: Int = UiColors.ACCENT_ORANGE,
    textColor: Int = Color.WHITE,
    onClick: () -> Unit
): TextView = TextView(context).apply {
    text = label
    setTextSize(TypedValue.COMPLEX_UNIT_SP, 13.5f)
    setTextColor(textColor)
    paint.isFakeBoldText = true
    gravity = Gravity.CENTER
    setPadding(context.dp(18), context.dp(11), context.dp(18), context.dp(11))
    background = solidAccentButtonBg(context, bgColor, cornerDp = 14)
    setOnClickListener { onClick() }
}
