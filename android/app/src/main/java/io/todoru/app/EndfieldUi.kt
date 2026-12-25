package io.todoru.app

import android.content.Context
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.ColorFilter
import android.graphics.Paint
import android.graphics.Path
import android.graphics.PixelFormat
import android.graphics.RectF
import android.graphics.drawable.Drawable
import android.util.AttributeSet
import android.view.MotionEvent
import android.view.View
import kotlin.math.roundToInt

/**
 * Pure-Canvas Endfield Industrial Minimalism UI primitives for Android:
 * zero-radius crisp hairlines, 45° chamfered boxes/buttons/checkboxes,
 * symmetrical 4-corner viewfinder frames, mechanical slide toggles,
 * 10-step opacity bar, technical dot-matrix background, and chamfered edge tabs.
 */
object EndfieldUi {

    fun dp(ctx: Context, v: Float): Float = v * ctx.resources.displayMetrics.density
    fun dpInt(ctx: Context, v: Int): Int = (v * ctx.resources.displayMetrics.density).roundToInt()

    /** Sharp 0px–1px bordered rectangle with optional solid fill. */
    class FlatBoxDrawable(
        private val fillColor: Int,
        private val strokeColor: Int = Color.TRANSPARENT,
        private val strokeWidthPx: Float = 0f
    ) : Drawable() {
        private val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.FILL
            color = fillColor
        }
        private val strokePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.STROKE
            color = strokeColor
            strokeWidth = strokeWidthPx
        }

        override fun draw(canvas: Canvas) {
            val b = bounds
            if (b.isEmpty) return
            if (Color.alpha(fillColor) > 0) {
                canvas.drawRect(b, fillPaint)
            }
            if (strokeWidthPx > 0f && Color.alpha(strokeColor) > 0) {
                val half = strokeWidthPx * 0.5f
                canvas.drawRect(
                    b.left + half,
                    b.top + half,
                    b.right - half,
                    b.bottom - half,
                    strokePaint
                )
            }
        }

        override fun setAlpha(alpha: Int) {
            fillPaint.alpha = alpha
            strokePaint.alpha = alpha
        }

        override fun setColorFilter(cf: ColorFilter?) {
            fillPaint.colorFilter = cf
            strokePaint.colorFilter = cf
        }

        @Deprecated("Deprecated in Java")
        override fun getOpacity(): Int = PixelFormat.TRANSLUCENT
    }

    /** 45° bottom-right chamfered industrial box (mirrors desktop ChamferBox). */
    class ChamferBoxDrawable(
        private val fillColor: Int,
        private val strokeColor: Int = Color.TRANSPARENT,
        private val strokeWidthPx: Float = 0f,
        private val chamferPx: Float = 0f
    ) : Drawable() {
        private val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.FILL
            color = fillColor
        }
        private val strokePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.STROKE
            color = strokeColor
            strokeWidth = strokeWidthPx
            strokeJoin = Paint.Join.MITER
        }
        private val path = Path()

        override fun draw(canvas: Canvas) {
            val b = bounds
            if (b.isEmpty) return
            val inset = if (strokeWidthPx > 0f) strokeWidthPx * 0.5f else 0f
            val l = b.left + inset
            val t = b.top + inset
            val r = b.right - inset
            val bt = b.bottom - inset
            val c = chamferPx.coerceIn(0f, minOf(r - l, bt - t) * 0.45f)

            path.reset()
            path.moveTo(l, t)
            path.lineTo(r, t)
            path.lineTo(r, bt - c)
            path.lineTo(r - c, bt)
            path.lineTo(l, bt)
            path.close()

            if (Color.alpha(fillColor) > 0) {
                canvas.drawPath(path, fillPaint)
            }
            if (strokeWidthPx > 0f && Color.alpha(strokeColor) > 0) {
                canvas.drawPath(path, strokePaint)
            }
        }

        override fun setAlpha(alpha: Int) {
            fillPaint.alpha = alpha
            strokePaint.alpha = alpha
        }

        override fun setColorFilter(cf: ColorFilter?) {
            fillPaint.colorFilter = cf
            strokePaint.colorFilter = cf
        }

        @Deprecated("Deprecated in Java")
        override fun getOpacity(): Int = PixelFormat.TRANSLUCENT
    }

    /**
     * Quick-add input frame: sharp 1px border + symmetrical 4-corner accent viewfinder brackets
     * drawn strictly on top of the border (exact match to desktop quick-add bar).
     */
    class ViewfinderFrameDrawable(
        private val fillColor: Int,
        private val borderColor: Int,
        private val borderWidthPx: Float,
        private val cornerColor: Int,
        private val armPx: Float,
        private val cornerThickPx: Float
    ) : Drawable() {
        private val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.FILL
            color = fillColor
        }
        private val borderPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.STROKE
            color = borderColor
            strokeWidth = borderWidthPx
        }
        private val cornerPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.FILL
            color = cornerColor
        }

        override fun draw(canvas: Canvas) {
            val b = bounds
            if (b.isEmpty) return
            val l = b.left.toFloat()
            val t = b.top.toFloat()
            val r = b.right.toFloat()
            val bt = b.bottom.toFloat()

            if (Color.alpha(fillColor) > 0) {
                canvas.drawRect(l, t, r, bt, fillPaint)
            }
            if (borderWidthPx > 0f && Color.alpha(borderColor) > 0) {
                val half = borderWidthPx * 0.5f
                canvas.drawRect(l + half, t + half, r - half, bt - half, borderPaint)
            }

            if (armPx > 0f && cornerThickPx > 0f && Color.alpha(cornerColor) > 0) {
                val a = armPx
                val k = cornerThickPx
                // Top-left
                canvas.drawRect(l, t, l + a, t + k, cornerPaint)
                canvas.drawRect(l, t, l + k, t + a, cornerPaint)
                // Top-right
                canvas.drawRect(r - a, t, r, t + k, cornerPaint)
                canvas.drawRect(r - k, t, r, t + a, cornerPaint)
                // Bottom-left
                canvas.drawRect(l, bt - k, l + a, bt, cornerPaint)
                canvas.drawRect(l, bt - a, l + k, bt, cornerPaint)
                // Bottom-right
                canvas.drawRect(r - a, bt - k, r, bt, cornerPaint)
                canvas.drawRect(r - k, bt - a, r, bt, cornerPaint)
            }
        }

        override fun setAlpha(alpha: Int) {
            fillPaint.alpha = alpha
            borderPaint.alpha = alpha
            cornerPaint.alpha = alpha
        }

        override fun setColorFilter(cf: ColorFilter?) {
            fillPaint.colorFilter = cf
            borderPaint.colorFilter = cf
            cornerPaint.colorFilter = cf
        }

        @Deprecated("Deprecated in Java")
        override fun getOpacity(): Int = PixelFormat.TRANSLUCENT
    }

    /** Pure Swiss bottom-underline tab drawable (mirrors desktop active/drop-target tab). */
    class TabUnderlineDrawable(
        private val fillColor: Int,
        private val underlineColor: Int,
        private val underlineHeightPx: Float
    ) : Drawable() {
        private val fillPaint = Paint().apply {
            style = Paint.Style.FILL
            color = fillColor
        }
        private val linePaint = Paint().apply {
            style = Paint.Style.FILL
            color = underlineColor
        }

        override fun draw(canvas: Canvas) {
            val b = bounds
            if (b.isEmpty) return
            if (Color.alpha(fillColor) > 0) {
                canvas.drawRect(b, fillPaint)
            }
            if (underlineHeightPx > 0f && Color.alpha(underlineColor) > 0) {
                canvas.drawRect(
                    b.left.toFloat(),
                    b.bottom - underlineHeightPx,
                    b.right.toFloat(),
                    b.bottom.toFloat(),
                    linePaint
                )
            }
        }

        override fun setAlpha(alpha: Int) {
            fillPaint.alpha = alpha
            linePaint.alpha = alpha
        }

        override fun setColorFilter(cf: ColorFilter?) {
            fillPaint.colorFilter = cf
            linePaint.colorFilter = cf
        }

        @Deprecated("Deprecated in Java")
        override fun getOpacity(): Int = PixelFormat.TRANSLUCENT
    }

    /** 45° bottom-right chamfered checkbox (mirrors desktop ChamferCheckMark). */
    class ChamferCheckboxDrawable(
        private val checked: Boolean,
        private val strokeColor: Int,
        private val fillColor: Int,
        private val checkColor: Int,
        private val strokeWidthPx: Float
    ) : Drawable() {
        private val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.FILL
            color = fillColor
        }
        private val strokePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.STROKE
            color = strokeColor
            strokeWidth = strokeWidthPx
            strokeJoin = Paint.Join.MITER
        }
        private val checkPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.STROKE
            color = checkColor
            strokeWidth = strokeWidthPx * 1.45f
            strokeCap = Paint.Cap.SQUARE
            strokeJoin = Paint.Join.MITER
        }
        private val boxPath = Path()
        private val checkPath = Path()

        override fun draw(canvas: Canvas) {
            val b = bounds
            if (b.isEmpty) return
            val sz = minOf(b.width(), b.height()).toFloat()
            val ox = b.left + (b.width() - sz) * 0.5f
            val oy = b.top + (b.height() - sz) * 0.5f
            val pad = strokeWidthPx * 0.6f
            val l = ox + pad
            val t = oy + pad
            val r = ox + sz - pad
            val bt = oy + sz - pad
            val c = (r - l) * 0.27f

            boxPath.reset()
            boxPath.moveTo(l, t)
            boxPath.lineTo(r, t)
            boxPath.lineTo(r, bt - c)
            boxPath.lineTo(r - c, bt)
            boxPath.lineTo(l, bt)
            boxPath.close()

            if (checked && Color.alpha(fillColor) > 0) {
                canvas.drawPath(boxPath, fillPaint)
            }
            if (Color.alpha(strokeColor) > 0) {
                canvas.drawPath(boxPath, strokePaint)
            }
            if (checked) {
                val w = r - l
                val h = bt - t
                checkPath.reset()
                checkPath.moveTo(l + w * 0.22f, t + h * 0.52f)
                checkPath.lineTo(l + w * 0.42f, t + h * 0.72f)
                checkPath.lineTo(l + w * 0.78f, t + h * 0.28f)
                canvas.drawPath(checkPath, checkPaint)
            }
        }

        override fun setAlpha(alpha: Int) {
            fillPaint.alpha = alpha
            strokePaint.alpha = alpha
            checkPaint.alpha = alpha
        }

        override fun setColorFilter(cf: ColorFilter?) {
            fillPaint.colorFilter = cf
            strokePaint.colorFilter = cf
            checkPaint.colorFilter = cf
        }

        @Deprecated("Deprecated in Java")
        override fun getOpacity(): Int = PixelFormat.TRANSLUCENT
    }

    /** Chamfered tucked edge tab for FloatingEdgeService (mirrors desktop 26x96 edge tab). */
    class EdgeTabDrawable(
        private val dockRight: Boolean,
        private val fillColor: Int,
        private val strokeColor: Int,
        private val accentColor: Int,
        private val strokeWidthPx: Float,
        private val chamferPx: Float,
        private val accentBarPx: Float
    ) : Drawable() {
        private val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.FILL
            color = fillColor
        }
        private val strokePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.STROKE
            color = strokeColor
            strokeWidth = strokeWidthPx
            strokeJoin = Paint.Join.MITER
        }
        private val accentPaint = Paint().apply {
            style = Paint.Style.FILL
            color = accentColor
        }
        private val path = Path()

        override fun draw(canvas: Canvas) {
            val b = bounds
            if (b.isEmpty) return
            val half = strokeWidthPx * 0.5f
            val l = b.left + half
            val t = b.top + half
            val r = b.right - half
            val bt = b.bottom - half
            val c = chamferPx.coerceIn(0f, minOf(r - l, bt - t) * 0.35f)

            path.reset()
            if (dockRight) {
                path.moveTo(l + c, t)
                path.lineTo(r, t)
                path.lineTo(r, bt)
                path.lineTo(l + c, bt)
                path.lineTo(l, bt - c)
                path.lineTo(l, t + c)
                path.close()
            } else {
                path.moveTo(l, t)
                path.lineTo(r - c, t)
                path.lineTo(r, t + c)
                path.lineTo(r, bt - c)
                path.lineTo(r - c, bt)
                path.lineTo(l, bt)
                path.close()
            }
            canvas.drawPath(path, fillPaint)
            canvas.drawPath(path, strokePaint)

            if (dockRight) {
                canvas.drawRect(b.right - accentBarPx, b.top.toFloat(), b.right.toFloat(), b.bottom.toFloat(), accentPaint)
            } else {
                canvas.drawRect(b.left.toFloat(), b.top.toFloat(), b.left + accentBarPx, b.bottom.toFloat(), accentPaint)
            }
        }

        override fun setAlpha(alpha: Int) {
            fillPaint.alpha = alpha
            strokePaint.alpha = alpha
            accentPaint.alpha = alpha
        }

        override fun setColorFilter(cf: ColorFilter?) {
            fillPaint.colorFilter = cf
            strokePaint.colorFilter = cf
            accentPaint.colorFilter = cf
        }

        @Deprecated("Deprecated in Java")
        override fun getOpacity(): Int = PixelFormat.TRANSLUCENT
    }

    /** Optional technical dot-matrix and/or outer accent 4-corner viewfinder overlay (non-interactive). */
    class DecorLayerView @JvmOverloads constructor(
        context: Context,
        attrs: AttributeSet? = null
    ) : View(context, attrs) {

        private var enabledDecor = false
        private var drawDots = true
        private var drawCorners = true
        private var dotColor = Color.TRANSPARENT
        private var cornerColor = Color.TRANSPARENT
        private val dotPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
        private val cornerPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }

        fun applyTheme(
            theme: TodoruThemeTokens.ResolvedTheme,
            includeDots: Boolean = true,
            includeCorners: Boolean = true
        ) {
            enabledDecor = theme.showDecor
            drawDots = includeDots
            drawCorners = includeCorners
            dotColor = if (theme.isDark) 0x18FFFFFF else 0x1A1B1C1E
            cornerColor = theme.accentBorder
            dotPaint.color = dotColor
            cornerPaint.color = cornerColor
            visibility = if (enabledDecor) VISIBLE else GONE
            invalidate()
        }

        override fun onDraw(canvas: Canvas) {
            if (!enabledDecor || width <= 0 || height <= 0) return
            if (drawDots) {
                val step = dp(context, 16f)
                val r = dp(context, 0.85f)
                var y = step * 0.5f
                while (y < height) {
                    var x = step * 0.5f
                    while (x < width) {
                        canvas.drawCircle(x, y, r, dotPaint)
                        x += step
                    }
                    y += step
                }
            }
            if (drawCorners) {
                val arm = dp(context, 10f)
                val thick = dp(context, 2f)
                val w = width.toFloat()
                val h = height.toFloat()
                // Top-left
                canvas.drawRect(0f, 0f, arm, thick, cornerPaint)
                canvas.drawRect(0f, 0f, thick, arm, cornerPaint)
                // Top-right
                canvas.drawRect(w - arm, 0f, w, thick, cornerPaint)
                canvas.drawRect(w - thick, 0f, w, arm, cornerPaint)
                // Bottom-left
                canvas.drawRect(0f, h - thick, arm, h, cornerPaint)
                canvas.drawRect(0f, h - arm, thick, h, cornerPaint)
                // Bottom-right
                canvas.drawRect(w - arm, h - thick, w, h, cornerPaint)
                canvas.drawRect(w - thick, h - arm, w, h, cornerPaint)
            }
        }
    }

    /** Mechanical 0px hardware slide toggle (exact Android port of desktop MechToggle). */
    class MechToggleView @JvmOverloads constructor(
        context: Context,
        attrs: AttributeSet? = null
    ) : View(context, attrs) {

        var isChecked: Boolean = false
            set(value) {
                if (field != value) {
                    field = value
                    invalidate()
                }
            }

        private var theme: TodoruThemeTokens.ResolvedTheme = TodoruThemeTokens.resolve()
        private val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
        private val borderPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.STROKE }
        private val knobPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }

        fun applyTheme(t: TodoruThemeTokens.ResolvedTheme) {
            theme = t
            invalidate()
        }

        override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
            val w = resolveSize(dpInt(context, 38), widthMeasureSpec)
            val h = resolveSize(dpInt(context, 20), heightMeasureSpec)
            setMeasuredDimension(w, h)
        }

        override fun onDraw(canvas: Canvas) {
            val w = width.toFloat()
            val h = height.toFloat()
            if (w <= 0f || h <= 0f) return
            val bw = dp(context, 1f)
            val half = bw * 0.5f

            fillPaint.color = if (isChecked) theme.accent else theme.inputBg
            borderPaint.color = if (isChecked) theme.accentBorder else theme.borderStrong
            borderPaint.strokeWidth = bw
            knobPaint.color = if (isChecked) theme.onAccent else theme.textMuted

            canvas.drawRect(0f, 0f, w, h, fillPaint)
            canvas.drawRect(half, half, w - half, h - half, borderPaint)

            val pad = dp(context, 2.5f)
            val knobW = (w - pad * 2f) * 0.48f
            val knobLeft = if (isChecked) (w - pad - knobW) else pad
            canvas.drawRect(knobLeft, pad, knobLeft + knobW, h - pad, knobPaint)
        }
    }

    /** 10-segment clickable / draggable stepped opacity bar (0..100% in 10% steps). */
    class SteppedOpacityBarView @JvmOverloads constructor(
        context: Context,
        attrs: AttributeSet? = null
    ) : View(context, attrs) {

        var opacityPct: Int = 100
            set(value) {
                val snapped = ((value + 5) / 10 * 10).coerceIn(0, 100)
                if (field != snapped) {
                    field = snapped
                    invalidate()
                }
            }

        var onStepChanged: ((Int) -> Unit)? = null

        private var theme: TodoruThemeTokens.ResolvedTheme = TodoruThemeTokens.resolve()
        private val segPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
        private val rect = RectF()

        fun applyTheme(t: TodoruThemeTokens.ResolvedTheme) {
            theme = t
            invalidate()
        }

        override fun onTouchEvent(event: MotionEvent): Boolean {
            when (event.actionMasked) {
                MotionEvent.ACTION_DOWN, MotionEvent.ACTION_MOVE -> {
                    parent?.requestDisallowInterceptTouchEvent(true)
                    val ratio = (event.x / width.coerceAtLeast(1).toFloat()).coerceIn(0f, 1f)
                    val step = (ratio * 10f).roundToInt() * 10
                    if (step != opacityPct) {
                        opacityPct = step
                        onStepChanged?.invoke(step)
                    }
                    return true
                }
                MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                    parent?.requestDisallowInterceptTouchEvent(false)
                    return true
                }
            }
            return super.onTouchEvent(event)
        }

        override fun onDraw(canvas: Canvas) {
            val w = width.toFloat()
            val h = height.toFloat()
            if (w <= 0f || h <= 0f) return
            val gap = dp(context, 2.5f)
            val segW = ((w - 9f * gap) / 10f).coerceAtLeast(2f)
            val barH = dp(context, 9f).coerceAtMost(h)
            val top = (h - barH) * 0.5f

            for (i in 0 until 10) {
                val x = i * (segW + gap)
                segPaint.color = if ((i + 1) * 10 <= opacityPct) theme.accent else theme.border
                rect.set(x, top, x + segW, top + barH)
                canvas.drawRect(rect, segPaint)
            }
        }
    }

    /** 45° chamfered accent color swatch chip. */
    class ChamferSwatchView @JvmOverloads constructor(
        context: Context,
        attrs: AttributeSet? = null
    ) : View(context, attrs) {

        private var fillColor: Int = Color.YELLOW
        private var strokeColor: Int = Color.TRANSPARENT
        private var selected: Boolean = false
        private val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
        private val strokePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.STROKE
            strokeJoin = Paint.Join.MITER
        }
        private val path = Path()

        fun configure(swatchColor: Int, activeStrokeColor: Int, isSelected: Boolean) {
            fillColor = swatchColor
            strokeColor = activeStrokeColor
            selected = isSelected
            invalidate()
        }

        override fun onDraw(canvas: Canvas) {
            val w = width.toFloat()
            val h = height.toFloat()
            if (w <= 0f || h <= 0f) return
            val sw = dp(context, 1.8f)
            val inset = if (selected) sw * 0.5f else dp(context, 0.5f)
            val l = inset
            val t = inset
            val r = w - inset
            val bt = h - inset
            val c = dp(context, 5f).coerceAtMost((r - l) * 0.35f)

            path.reset()
            path.moveTo(l, t)
            path.lineTo(r, t)
            path.lineTo(r, bt - c)
            path.lineTo(r - c, bt)
            path.lineTo(l, bt)
            path.close()

            fillPaint.color = fillColor
            canvas.drawPath(path, fillPaint)
            if (selected) {
                strokePaint.color = strokeColor
                strokePaint.strokeWidth = sw
                canvas.drawPath(path, strokePaint)
            }
        }
    }
}
