package io.todoru.app

import android.view.MotionEvent
import android.view.View
import android.view.ViewConfiguration
import kotlin.math.abs

/**
 * Horizontal swipe-to-archive touch handler for ListView rows.
 * - Dragging horizontally past [thresholdPx] (left or right) commits [onSwipeCommit].
 * - Vertical scrolling yields immediately to the parent ListView.
 * - Tapping invokes [onTap] (edit/view) instead of accidentally archiving.
 * - Long-pressing invokes [onLongPress].
 */
object SwipeTodoTouchHelper {

    fun attach(
        view: View,
        thresholdPx: Float,
        onSwipeCommit: () -> Unit,
        onTap: (() -> Unit)? = null,
        onLongPress: (() -> Unit)? = null
    ) {
        val touchSlop = ViewConfiguration.get(view.context).scaledTouchSlop.toFloat()
        val longPressTimeout = ViewConfiguration.getLongPressTimeout().toLong()

        var downX = 0f
        var downY = 0f
        var swiping = false
        var verticalScroll = false
        var longPressed = false

        val longPressRunnable = Runnable {
            if (!swiping && !verticalScroll) {
                longPressed = true
                onLongPress?.invoke()
            }
        }

        view.setOnTouchListener { v, ev ->
            when (ev.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    v.animate().cancel()
                    downX = ev.rawX
                    downY = ev.rawY
                    swiping = false
                    verticalScroll = false
                    longPressed = false
                    if (onLongPress != null) {
                        v.removeCallbacks(longPressRunnable)
                        v.postDelayed(longPressRunnable, longPressTimeout)
                    }
                    true
                }

                MotionEvent.ACTION_MOVE -> {
                    val dx = ev.rawX - downX
                    val dy = ev.rawY - downY
                    if (!swiping && !verticalScroll) {
                        if (abs(dx) > touchSlop && abs(dx) > abs(dy) * 1.2f) {
                            swiping = true
                            v.removeCallbacks(longPressRunnable)
                            v.parent?.requestDisallowInterceptTouchEvent(true)
                        } else if (abs(dy) > touchSlop) {
                            verticalScroll = true
                            v.removeCallbacks(longPressRunnable)
                            v.parent?.requestDisallowInterceptTouchEvent(false)
                            return@setOnTouchListener false
                        }
                    }
                    if (swiping) {
                        v.translationX = dx
                        val fade = (abs(dx) / (thresholdPx * 1.6f)).coerceIn(0f, 0.78f)
                        v.alpha = 1f - fade
                        true
                    } else {
                        false
                    }
                }

                MotionEvent.ACTION_UP -> {
                    v.removeCallbacks(longPressRunnable)
                    v.parent?.requestDisallowInterceptTouchEvent(false)
                    if (swiping) {
                        val dx = ev.rawX - downX
                        if (abs(dx) >= thresholdPx) {
                            val targetX = if (dx >= 0f) {
                                maxOf(v.width.toFloat(), thresholdPx * 2f)
                            } else {
                                -maxOf(v.width.toFloat(), thresholdPx * 2f)
                            }
                            v.animate()
                                .translationX(targetX)
                                .alpha(0f)
                                .setDuration(110L)
                                .withEndAction {
                                    v.translationX = 0f
                                    v.alpha = 1f
                                    onSwipeCommit()
                                }
                                .start()
                        } else {
                            v.animate()
                                .translationX(0f)
                                .alpha(1f)
                                .setDuration(150L)
                                .start()
                        }
                        true
                    } else if (!verticalScroll && !longPressed) {
                        val dx = ev.rawX - downX
                        val dy = ev.rawY - downY
                        if (abs(dx) < touchSlop && abs(dy) < touchSlop) {
                            onTap?.invoke()
                        }
                        true
                    } else {
                        false
                    }
                }

                MotionEvent.ACTION_CANCEL -> {
                    v.removeCallbacks(longPressRunnable)
                    v.parent?.requestDisallowInterceptTouchEvent(false)
                    if (swiping) {
                        v.animate()
                            .translationX(0f)
                            .alpha(1f)
                            .setDuration(120L)
                            .start()
                    }
                    false
                }

                else -> false
            }
        }
    }
}
