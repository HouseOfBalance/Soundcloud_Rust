package org.motlysuana.scl.ui

import android.app.Activity
import android.app.Dialog
import android.content.Context
import android.content.res.ColorStateList
import android.graphics.Color
import android.graphics.Outline
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.RippleDrawable
import android.provider.Settings
import android.text.TextUtils
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.view.ViewOutlineProvider
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.TextView
import androidx.appcompat.widget.SwitchCompat
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat

object UiColors {
    const val BG_DEEP = 0xFF07080C.toInt()
    const val BG_ELEVATED = 0xFF0E1017.toInt()
    const val BG_SURFACE = 0xFF131620.toInt()
    const val BG_CARD = 0xFF161A26.toInt()
    const val BG_CARD_ELEVATED = 0xFF1E2434.toInt()
    const val BG_GLASS = 0xF2141824.toInt()

    const val STROKE_HAIRLINE = 0x16FFFFFF
    const val STROKE_SUBTLE = 0x16FFFFFF
    const val STROKE_STRONG = 0x28FFFFFF
    const val STROKE_ACTIVE = 0x80FF5A1F.toInt()

    const val ACCENT_ORANGE = 0xFFFF5A1F.toInt()
    const val ACCENT_ORANGE_SOFT = 0x26FF5A1F
    const val ACCENT_EMERALD = 0xFF10B981.toInt()
    const val ACCENT_EMERALD_SOFT = 0x2410B981
    const val ACCENT_SKY = 0xFF60A5FA.toInt()
    const val ACCENT_SKY_SOFT = 0x2460A5FA

    const val TEXT_PRIMARY = 0xFFF8FAFC.toInt()
    const val TEXT_SECONDARY = 0xFFA3AEBF.toInt()
    const val TEXT_MUTED = 0xFF758296.toInt()

    const val DANGER = 0xFFEF4444.toInt()
    const val DANGER_SOFT = 0x24EF4444
}

object UiFonts {
    val regular: Typeface by lazy { Typeface.create("sans-serif", Typeface.NORMAL) }
    val medium: Typeface by lazy { Typeface.create("sans-serif-medium", Typeface.NORMAL) }
    val bold: Typeface by lazy { Typeface.create("sans-serif", Typeface.BOLD) }
}

fun TextView.tabularNums() {
    fontFeatureSettings = "tnum"
}

fun Context.dp(value: Int): Int =
    (value * resources.displayMetrics.density + 0.5f).toInt()

fun Context.dpF(value: Float): Float =
    value * resources.displayMetrics.density

fun View.dp(value: Int): Int = context.dp(value)

fun View.resetGlassReveal() {
    animate().cancel()
    alpha = 1f
    translationY = 0f
}

fun View.revealGlassSurface() {
    resetGlassReveal()
    if (!isShown || !context.areAnimationsEnabled()) return
    val lowSpec = org.motlysuana.scl.core.ImageLoader.lowSpecMode
    translationY = dp(if (lowSpec) 4 else 8).toFloat()
    val motion = animate().translationY(0f).setDuration(if (lowSpec) 120L else 180L)
    if (!lowSpec) {
        alpha = 0.94f
        motion.alpha(1f)
    }
    motion.start()
}

fun Context.areAnimationsEnabled(): Boolean {
    return try {
        Settings.Global.getFloat(contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) > 0f
    } catch (_: Throwable) {
        true
    }
}

fun blendColors(from: Int, to: Int, ratio: Float): Int {
    val t = ratio.coerceIn(0f, 1f)
    val inv = 1f - t
    val a = (Color.alpha(from) * inv + Color.alpha(to) * t).toInt().coerceIn(0, 255)
    val r = (Color.red(from) * inv + Color.red(to) * t).toInt().coerceIn(0, 255)
    val g = (Color.green(from) * inv + Color.green(to) * t).toInt().coerceIn(0, 255)
    val b = (Color.blue(from) * inv + Color.blue(to) * t).toInt().coerceIn(0, 255)
    return Color.argb(a, r, g, b)
}

fun withAlpha(color: Int, alpha: Int): Int =
    Color.argb(alpha.coerceIn(0, 255), Color.red(color), Color.green(color), Color.blue(color))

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
    if (strokePx > 0 && strokeColor != 0) {
        setStroke(strokePx, strokeColor)
    }
}

fun rippleBackground(
    context: Context,
    fillColor: Int = UiColors.BG_CARD,
    strokeColor: Int = UiColors.STROKE_SUBTLE,
    cornerDp: Int = 16,
    strokePx: Int = 1,
    rippleColor: Int = 0x24FFFFFF,
    topColor: Int? = null
): RippleDrawable {
    val content = glassCardBackground(context, fillColor, strokeColor, cornerDp, strokePx)
    if (topColor != null) {
        content.orientation = GradientDrawable.Orientation.TOP_BOTTOM
        content.colors = intArrayOf(topColor, fillColor)
    }
    val mask = GradientDrawable().apply {
        shape = GradientDrawable.RECTANGLE
        cornerRadius = context.dpF(cornerDp.toFloat())
        setColor(Color.WHITE)
    }
    return RippleDrawable(ColorStateList.valueOf(rippleColor), content, mask)
}

fun borderlessRipple(
    context: Context,
    cornerDp: Int = 12,
    rippleColor: Int = 0x22FFFFFF
): RippleDrawable {
    val mask = GradientDrawable().apply {
        shape = GradientDrawable.RECTANGLE
        cornerRadius = context.dpF(cornerDp.toFloat())
        setColor(Color.WHITE)
    }
    return RippleDrawable(ColorStateList.valueOf(rippleColor), null, mask)
}

fun heroGradientBackground(context: Context, cornerDp: Int = 20): GradientDrawable =
    GradientDrawable(
        GradientDrawable.Orientation.TL_BR,
        intArrayOf(0xFF281310.toInt(), 0xFF151929.toInt(), 0xFF0E121E.toInt())
    ).apply {
        shape = GradientDrawable.RECTANGLE
        cornerRadius = context.dpF(cornerDp.toFloat())
        setStroke(1, 0x44FF5A1F)
    }

fun pillBackground(
    context: Context,
    selected: Boolean,
    activeFill: Int = UiColors.ACCENT_ORANGE_SOFT,
    activeStroke: Int = UiColors.ACCENT_ORANGE
): RippleDrawable = if (selected) {
    rippleBackground(
        context = context,
        fillColor = activeFill,
        strokeColor = activeStroke,
        cornerDp = 999,
        strokePx = context.dp(1).coerceAtLeast(1),
        rippleColor = 0x2EFF5A1F
    )
} else {
    rippleBackground(
        context = context,
        fillColor = UiColors.BG_SURFACE,
        strokeColor = UiColors.STROKE_SUBTLE,
        cornerDp = 999,
        strokePx = 1,
        rippleColor = 0x22FFFFFF
    )
}

fun solidAccentButtonBg(
    context: Context,
    color: Int = UiColors.ACCENT_ORANGE,
    cornerDp: Int = 999
): RippleDrawable = rippleBackground(
    context = context,
    fillColor = color,
    strokeColor = 0,
    cornerDp = cornerDp,
    strokePx = 0,
    rippleColor = 0x33FFFFFF
)

fun View.clipRoundedCorners(cornerDp: Int) {
    val radiusPx = context.dpF(cornerDp.toFloat())
    outlineProvider = object : ViewOutlineProvider() {
        override fun getOutline(view: View, outline: Outline) {
            outline.setRoundRect(0, 0, view.width, view.height, radiusPx)
        }
    }
    clipToOutline = true
}

fun makeIconButton(
    context: Context,
    icon: IconId,
    sizeDp: Int = 48,
    iconDp: Int = 22,
    tint: Int = UiColors.TEXT_PRIMARY,
    bgFill: Int = Color.TRANSPARENT,
    strokeColor: Int = 0,
    strokePx: Int = 0,
    rippleColor: Int = 0x26FFFFFF,
    contentDesc: String = "",
    onClick: () -> Unit
): ImageView {
    val targetDp = sizeDp.coerceAtLeast(48)
    val padPx = ((context.dp(targetDp) - context.dp(iconDp)) / 2).coerceAtLeast(0)
    return ImageView(context).apply {
        layoutParams = LinearLayout.LayoutParams(context.dp(targetDp), context.dp(targetDp))
        scaleType = ImageView.ScaleType.CENTER_INSIDE
        setPadding(padPx, padPx, padPx, padPx)
        setImageDrawable(context.iconDrawable(icon, iconDp, tint))
        background = if (bgFill == Color.TRANSPARENT && strokePx <= 0) {
            borderlessRipple(context, cornerDp = 999, rippleColor = rippleColor)
        } else {
            rippleBackground(context, bgFill, strokeColor, cornerDp = 999, strokePx = strokePx, rippleColor = rippleColor)
        }
        if (contentDesc.isNotEmpty()) {
            contentDescription = contentDesc
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_YES
        } else {
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        }
        isClickable = true
        isFocusable = true
        setOnClickListener { onClick() }
    }
}

fun makeChipTextView(
    context: Context,
    label: String,
    selected: Boolean,
    leadingIcon: IconId? = null,
    onClick: () -> Unit
): TextView {
    val fg = if (selected) UiColors.TEXT_PRIMARY else UiColors.TEXT_SECONDARY
    return TextView(context).apply {
        text = label
        typeface = UiFonts.medium
        setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f)
        setTextColor(fg)
        gravity = Gravity.CENTER
        minHeight = context.dp(36)
        setPadding(context.dp(14), context.dp(8), context.dp(14), context.dp(8))
        if (leadingIcon != null) {
            val iconTint = if (selected) UiColors.ACCENT_ORANGE else UiColors.TEXT_SECONDARY
            setCompoundDrawablesRelativeWithIntrinsicBounds(
                context.iconDrawable(leadingIcon, 15, iconTint),
                null,
                null,
                null
            )
            compoundDrawablePadding = context.dp(6)
        }
        background = pillBackground(context, selected)
        isSelected = selected
        isClickable = true
        isFocusable = true
        setOnClickListener { onClick() }
    }
}

fun makePrimaryButton(
    context: Context,
    label: String,
    leadingIcon: IconId? = null,
    bgColor: Int = UiColors.ACCENT_ORANGE,
    textColor: Int = Color.WHITE,
    cornerDp: Int = 999,
    onClick: () -> Unit
): LinearLayout = LinearLayout(context).apply {
    orientation = LinearLayout.HORIZONTAL
    gravity = Gravity.CENTER
    minimumHeight = context.dp(48)
    setPadding(context.dp(20), context.dp(11), context.dp(20), context.dp(11))
    background = solidAccentButtonBg(context, bgColor, cornerDp = cornerDp)
    contentDescription = label
    isClickable = true
    isFocusable = true
    if (leadingIcon != null) {
        addView(ImageView(context).apply {
            layoutParams = LinearLayout.LayoutParams(context.dp(18), context.dp(18)).apply {
                marginEnd = context.dp(8)
            }
            setImageDrawable(context.iconDrawable(leadingIcon, 18, textColor))
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        })
    }
    addView(TextView(context).apply {
        text = label
        typeface = UiFonts.bold
        setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
        setTextColor(textColor)
        maxLines = 1
        ellipsize = TextUtils.TruncateAt.END
        importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
    })
    setOnClickListener { onClick() }
}

fun makeSwitchCompat(
    context: Context,
    checked: Boolean,
    onChange: ((Boolean) -> Unit)? = null
): SwitchCompat {
    val states = arrayOf(
        intArrayOf(android.R.attr.state_checked),
        intArrayOf(-android.R.attr.state_checked)
    )
    val thumbColors = ColorStateList(
        states,
        intArrayOf(Color.WHITE, 0xFF94A3B8.toInt())
    )
    val trackColors = ColorStateList(
        states,
        intArrayOf(UiColors.ACCENT_ORANGE, 0xFF283044.toInt())
    )
    return SwitchCompat(context).apply {
        isChecked = checked
        showText = false
        thumbTintList = thumbColors
        trackTintList = trackColors
        if (onChange != null) {
            setOnCheckedChangeListener { _, isChecked -> onChange(isChecked) }
        }
    }
}

fun makeStyledSwitch(
    context: Context,
    label: String,
    subtitle: String? = null,
    checked: Boolean,
    onChange: (Boolean) -> Unit
): LinearLayout {
    val switchView = makeSwitchCompat(context, checked, null).apply {
        isClickable = false
        isFocusable = false
    }
    return LinearLayout(context).apply {
        orientation = LinearLayout.HORIZONTAL
        gravity = Gravity.CENTER_VERTICAL
        minimumHeight = context.dp(48)
        setPadding(context.dp(4), context.dp(8), context.dp(4), context.dp(8))
        background = borderlessRipple(context, cornerDp = 12)
        isClickable = true
        isFocusable = true

        val textCol = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f).apply {
                marginEnd = context.dp(12)
            }
        }
        textCol.addView(TextView(context).apply {
            text = label
            typeface = UiFonts.medium
            setTextColor(UiColors.TEXT_PRIMARY)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
        })
        if (!subtitle.isNullOrBlank()) {
            textCol.addView(TextView(context).apply {
                text = subtitle
                typeface = UiFonts.regular
                setTextColor(UiColors.TEXT_SECONDARY)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
                setPadding(0, context.dp(2), 0, 0)
            })
        }
        addView(textCol)
        addView(switchView)

        setOnClickListener {
            val next = !switchView.isChecked
            switchView.isChecked = next
            onChange(next)
        }
    }
}

fun Activity.enableDarkEdgeToEdge(topView: View, bottomView: View) {
    WindowCompat.setDecorFitsSystemWindows(window, false)
    window.statusBarColor = Color.TRANSPARENT
    window.navigationBarColor = UiColors.BG_ELEVATED
    WindowInsetsControllerCompat(window, window.decorView).apply {
        isAppearanceLightStatusBars = false
        isAppearanceLightNavigationBars = false
    }

    val topPadL = topView.paddingLeft
    val topPadT = topView.paddingTop
    val topPadR = topView.paddingRight
    val topPadB = topView.paddingBottom

    val botPadL = bottomView.paddingLeft
    val botPadT = bottomView.paddingTop
    val botPadR = bottomView.paddingRight
    val botPadB = bottomView.paddingBottom

    val root = topView.parent as? View ?: window.decorView
    ViewCompat.setOnApplyWindowInsetsListener(root) { v, windowInsets ->
        val bars = windowInsets.getInsets(
            WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout()
        )
        val ime = windowInsets.getInsets(WindowInsetsCompat.Type.ime())
        val imeActive = ime.bottom > bars.bottom

        topView.setPadding(
            topPadL + bars.left,
            topPadT + bars.top,
            topPadR + bars.right,
            topPadB
        )
        bottomView.setPadding(
            botPadL + bars.left,
            botPadT,
            botPadR + bars.right,
            botPadB + if (imeActive) 0 else bars.bottom
        )
        v.setPadding(0, 0, 0, if (imeActive) ime.bottom else 0)
        windowInsets
    }
}

fun Dialog.enableDialogEdgeToEdge(paddedRoot: View) {
    val win = window ?: return
    WindowCompat.setDecorFitsSystemWindows(win, false)
    win.statusBarColor = Color.TRANSPARENT
    win.navigationBarColor = UiColors.BG_DEEP
    WindowInsetsControllerCompat(win, win.decorView).apply {
        isAppearanceLightStatusBars = false
        isAppearanceLightNavigationBars = false
    }

    val baseL = paddedRoot.paddingLeft
    val baseT = paddedRoot.paddingTop
    val baseR = paddedRoot.paddingRight
    val baseB = paddedRoot.paddingBottom

    ViewCompat.setOnApplyWindowInsetsListener(paddedRoot) { v, windowInsets ->
        val bars = windowInsets.getInsets(
            WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout()
        )
        v.setPadding(
            baseL + bars.left,
            baseT + bars.top,
            baseR + bars.right,
            baseB + bars.bottom
        )
        windowInsets
    }
}
