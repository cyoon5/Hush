package app.hush.phone

import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import kotlin.math.roundToInt

/** A list with a scrollbar. The first item can have any height, but the rest must be equally tall. */
@Composable
fun ScrollList(modifier: Modifier = Modifier, content: LazyListScope.() -> Unit) {
    val state = rememberLazyListState()
    val length = with(LocalDensity.current) { 36.dp.toPx() }
    val scrolling = remember(state, length) { Scrolling(state, length) }
    Box(modifier) {
        LazyColumn(Modifier.fillMaxSize(), state, content = content)
        val thumb by remember(scrolling) { derivedStateOf { scrolling.thumb.roundToInt() } }
        if (thumb > 0) {
            // Wider than it looks, so it's easy to drag.
            Box(
                Modifier
                    .align(Alignment.TopEnd)
                    .offset { IntOffset(0, scrolling.top.roundToInt()) }
                    .width(18.dp)
                    .height(with(LocalDensity.current) { thumb.toDp() })
                    .pointerInput(scrolling) {
                        var top = 0f
                        detectVerticalDragGestures(onDragStart = { top = scrolling.top }) { change, distance ->
                            change.consume()
                            top += distance
                            scrolling.moveTo(top)
                        }
                    },
            ) {
                Box(
                    Modifier
                        .align(Alignment.CenterEnd)
                        .padding(end = 3.dp)
                        .width(3.dp)
                        .fillMaxHeight()
                        .background(Color.White, CircleShape),
                )
            }
        }
    }
}

/** Works out where the scrollbar belongs. All sizes are in pixels. */
private class Scrolling(private val state: LazyListState, private val length: Float) {
    /** The first item's height, from when it was last on the screen. */
    private var first = 0

    private inner class Sizes {
        private val info = state.layoutInfo
        private val visible = info.visibleItemsInfo
        val row = visible.lastOrNull()?.size ?: 0
        val height = info.viewportSize.height.toFloat()
        val scrolled: Float
        /** How far the list can scroll. */
        val range: Float

        init {
            val top = visible.firstOrNull()
            if (top?.index == 0) first = top.size
            range = first + (info.totalItemsCount - 1f) * row - height
            scrolled = when {
                top == null -> 0f
                top.index == 0 -> -top.offset.toFloat()
                else -> first + (top.index - 1f) * row - top.offset
            }
        }

        /** Zero if everything fits on the screen. */
        val thumb = if (range < 1 || height < 2 * length) 0f else length
    }

    val thumb get() = Sizes().thumb

    val top: Float
        get() = Sizes().run { if (thumb == 0f) 0f else (scrolled / range).coerceIn(0f, 1f) * (height - thumb) }

    fun moveTo(top: Float) {
        val sizes = Sizes()
        if (sizes.thumb == 0f) return
        val target = (top / (sizes.height - sizes.thumb)).coerceIn(0f, 1f) * sizes.range
        if (target < first) {
            state.requestScrollToItem(0, target.toInt())
        } else {
            val rows = target - first
            state.requestScrollToItem(1 + (rows / sizes.row).toInt(), (rows % sizes.row).toInt())
        }
    }
}
