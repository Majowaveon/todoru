package io.todoru.app

import android.view.HapticFeedbackConstants
import android.view.MotionEvent
import android.view.View
import android.view.ViewConfiguration
import kotlin.math.abs

/**
 * Unified row touch handler for Android ListView rows:
 * - Horizontal swipe (left or right past [thresholdPx]) opens the unified context menu ([onSwipeMenu]).
 * - Vertical drag yields immediately to ListView scrolling.
 * - Tap invokes [onTap] (expand/collapse parent or edit leaf).
 * - Long-press initiates drag-to-reorder / drag-to-tab ([onDragStart] / [onDragMove] / [onDragEnd]),
 *   or [onLongPress] when drag is not enabled (e.g., completed items).
 */
object SwipeTodoTouchHelper {

    fun attach(
        view: View,
        thresholdPx: Float,
        onSwipeMenu: (() -> Unit)? = null,
        onTap: (() -> Unit)? = null,
        onLongPress: (() -> Unit)? = null,
        onDragStart: (() -> Unit)? = null,
        onDragMove: ((rawX: Float, rawY: Float) -> Unit)? = null,
        onDragEnd: ((rawX: Float, rawY: Float, cancelled: Boolean) -> Unit)? = null
    ) {
        val touchSlop = ViewConfiguration.get(view.context).scaledTouchSlop.toFloat()
        val longPressTimeout = ViewConfiguration.getLongPressTimeout().toLong()

        var downX = 0f
        var downY = 0f
        var swiping = false
        var verticalScroll = false
        var longPressed = false
        var dragging = false

        val longPressRunnable = Runnable {
            if (!swiping && !verticalScroll) {
                longPressed = true
                view.performHapticFeedback(HapticFeedbackConstants.LONG_PRESS)
                if (onDragStart != null) {
                    dragging = true
                    view.parent?.requestDisallowInterceptTouchEvent(true)
                    view.alpha = 0.42f
                    onDragStart.invoke()
                } else {
                    onLongPress?.invoke()
                }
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
                    dragging = false
                    if (onDragStart != null || onLongPress != null) {
                        v.removeCallbacks(longPressRunnable)
                        v.postDelayed(longPressRunnable, longPressTimeout)
                    }
                    true
                }

                MotionEvent.ACTION_MOVE -> {
                    if (dragging) {
                        onDragMove?.invoke(ev.rawX, ev.rawY)
                        return@setOnTouchListener true
                    }
                    val dx = ev.rawX - downX
                    val dy = ev.rawY - downY
                    if (!swiping && !verticalScroll) {
                        if (onSwipeMenu != null && abs(dx) > touchSlop && abs(dx) > abs(dy) * 1.2f) {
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
                        // Subtle elastic horizontal pull to hint context menu trigger
                        val maxShift = thresholdPx * 1.15f
                        v.translationX = dx.coerceIn(-maxShift, maxShift)
                        true
                    } else {
                        false
                    }
                }

                MotionEvent.ACTION_UP -> {
                    v.removeCallbacks(longPressRunnable)
                    v.parent?.requestDisallowInterceptTouchEvent(false)
                    if (dragging) {
                        dragging = false
                        v.alpha = 1f
                        onDragEnd?.invoke(ev.rawX, ev.rawY, false)
                        true
                    } else if (swiping) {
                        val dx = ev.rawX - downX
                        val triggered = abs(dx) >= thresholdPx
                        v.animate()
                            .translationX(0f)
                            .setDuration(130L)
                            .start()
                        if (triggered) {
                            onSwipeMenu?.invoke()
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
                    if (dragging) {
                        dragging = false
                        v.alpha = 1f
                        onDragEnd?.invoke(ev.rawX, ev.rawY, true)
                    } else if (swiping) {
                        v.animate()
                            .translationX(0f)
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
