package com.openplug

import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.calculateCentroid
import androidx.compose.foundation.gestures.calculatePan
import androidx.compose.foundation.gestures.calculateZoom
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.input.pointer.pointerInput
import kotlin.math.abs
import android.annotation.SuppressLint
import android.content.Context
import android.content.Intent
import android.graphics.Color
import android.graphics.drawable.GradientDrawable
import android.net.Uri
import android.text.format.DateUtils
import androidx.compose.foundation.Canvas
import com.openplug.core.TripSample
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.produceState
import androidx.compose.ui.text.input.ImeAction
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.openplug.core.ParkedAt
import com.openplug.core.RoutePoint
import com.openplug.core.TripKind
import com.openplug.core.TripRecord
import org.osmdroid.config.Configuration
import org.osmdroid.tileprovider.tilesource.TileSourceFactory
import org.osmdroid.util.BoundingBox
import org.osmdroid.util.GeoPoint
import org.osmdroid.views.CustomZoomButtonsController
import org.osmdroid.views.MapView
import org.osmdroid.views.overlay.CopyrightOverlay
import org.osmdroid.views.overlay.Marker
import org.osmdroid.views.overlay.Polyline

/**
 * One trip: its route on a map (when positions were recorded), the speed, engine,
 * temperatures and consumption along it, and its numbers.
 */
@Composable
fun TripDetail(trip: TripRecord, onBack: () -> Unit, backLabel: String = "Trips") {
    val context = LocalContext.current
    val journal by Session.journal.collectAsStateWithLifecycle()
    // a trip in progress grows: reload its route as the journal moves on
    val live = journal.active?.takeIf { it.startMs == trip.startMs }
    val shown = live ?: trip
    val route = remember(trip.startMs, live?.movingS) { Session.route(trip.startMs) }
    val samples = remember(trip.startMs, live?.movingS) { Session.samples(trip.startMs) }
    fun time(ms: ULong) = DateUtils.formatDateTime(context, ms.toLong(), DateUtils.FORMAT_SHOW_TIME)

    Column(
        Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = 20.dp, vertical = 8.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        TextButton(onClick = onBack, contentPadding = PaddingValues(0.dp)) { Text("‹ $backLabel") }
        Column {
            Text(
                DateUtils.formatDateTime(
                    context, shown.startMs.toLong(),
                    DateUtils.FORMAT_SHOW_DATE or DateUtils.FORMAT_SHOW_WEEKDAY or DateUtils.FORMAT_ABBREV_ALL,
                ) + " · " + time(shown.startMs) + " – " + time(shown.endMs),
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Text(km(shown.distanceKm), style = MaterialTheme.typography.displaySmall, fontWeight = FontWeight.SemiBold)
            val from = shown.startAddress?.ifEmpty { null }
            val to = shown.endAddress?.ifEmpty { null }
            (if (from != null && to != null) "$from → $to" else from ?: to)?.let {
                Text(it)
                if (Addresses.fromOpenStreetMap) Caption(Addresses.ATTRIBUTION)
            }
        }

        if (route.size >= 2) {
            RouteMap(route, Modifier.fillMaxWidth().height(260.dp).clip(RoundedCornerShape(18.dp)))
        } else {
            Text(
                "No route was recorded for this trip. Switch on Record routes in Settings to see trips on a map.",
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }

        if (samples.size >= 2) {
            SeriesPanel(samples, shown)
        } else if (route.size >= 2) {
            // trips from before value series were kept: the speed from the route
            Panel {
                Row {
                    Caption("Speed", Modifier.weight(1f))
                    Caption("max ${number(shown.maxSpeedKmh.toDouble(), 0)} km/h")
                }
                SpeedChart(route, Modifier.fillMaxWidth().height(96.dp).padding(top = 10.dp))
                Row(Modifier.padding(top = 4.dp)) {
                    Caption(time(route.first().timeMs), Modifier.weight(1f))
                    Caption(time(route.last().timeMs))
                }
            }
        }

        Panel {
            val fuel = shown.fuelUsedL?.takeIf { it > 0 }
            listOf(
                listOf(duration(shown.movingS) to "driving", "${number(shown.avgSpeedKmh, 0)} km/h" to "average speed"),
                listOf(
                    (fuel?.let { number(it, 2) + " l" } ?: "–") to "fuel used",
                    (shown.consumptionLPer100km?.let { number(it, 1) + " l" } ?: "–") to "per 100 km",
                ),
                listOf(
                    (shown.rpm?.let { number(it.mean.toDouble(), 0) + " rpm" } ?: "–") to "average engine speed",
                    "${number(shown.maxRpm.toDouble(), 0)} rpm" to "highest engine speed",
                ),
                if (shown.coolantC != null || shown.oilC != null) {
                    listOf(
                        (shown.coolantC?.let { degrees(it.min) + " → " + degrees(it.max) } ?: "–") to "coolant",
                        (shown.oilC?.let { degrees(it.min) + " → " + degrees(it.max) } ?: "–") to "oil",
                    )
                } else {
                    null
                },
                listOf(
                    (
                        shown.outsideC?.let {
                            if (it.max - it.min < 1) degrees(it.mean) else degrees(it.min) + " – " + degrees(it.max)
                        } ?: "–"
                        ) to "outside",
                    (shown.endOdometerKm?.let { number(it, 0) + " km" } ?: "–") to "odometer at the end",
                ),
            ).filterNotNull().forEachIndexed { i, row ->
                Row(Modifier.padding(top = if (i > 0) 16.dp else 0.dp)) {
                    row.forEach { (value, label) ->
                        Column(Modifier.weight(1f)) {
                            Text(value, style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.SemiBold)
                            Text(label, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                    }
                }
            }
        }

        // only finished trips can be filed or deleted
        if (live == null) Logbook(trip, onDeleted = onBack)
    }
}

/** Business or private, a note, and the way to delete the trip. */
@Composable
private fun Logbook(trip: TripRecord, onDeleted: () -> Unit) {
    var note by rememberSaveable(trip.startMs) { mutableStateOf(trip.note) }
    var confirm by rememberSaveable { mutableStateOf(false) }
    var tagging by rememberSaveable { mutableStateOf(false) }
    if (tagging) TagDialog(listOf(trip.startMs), onDone = { tagging = false })
    val current by rememberUpdatedState(trip)
    val typed by rememberUpdatedState(note)
    fun saveNote() {
        if (typed.trim() != current.note) Session.file(current, current.kind, typed)
    }
    DisposableEffect(trip.startMs) { onDispose { saveNote() } }

    Panel {
        Caption("Logbook")
        val kinds = listOf(TripKind.UNSET to "Not set", TripKind.BUSINESS to "Business", TripKind.PRIVATE to "Private")
        SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth().padding(top = 10.dp)) {
            kinds.forEachIndexed { i, (kind, label) ->
                SegmentedButton(
                    selected = trip.kind == kind,
                    onClick = { Session.file(trip, kind, note) },
                    shape = SegmentedButtonDefaults.itemShape(i, kinds.size),
                    icon = {},
                ) { Text(label) }
            }
        }
        OutlinedTextField(
            value = note,
            onValueChange = { note = it },
            placeholder = { Text("Purpose, client, note…") },
            maxLines = 4,
            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
            keyboardActions = KeyboardActions(onDone = { saveNote() }),
            modifier = Modifier.fillMaxWidth().padding(top = 10.dp),
        )
        TextButton(onClick = { tagging = true }, contentPadding = PaddingValues(0.dp), modifier = Modifier.padding(top = 4.dp)) {
            if (trip.tags.isEmpty()) Text("Add tags") else TagLine(trip.tags)
        }
    }
    TextButton(onClick = { confirm = true }, contentPadding = PaddingValues(0.dp)) {
        Text("Delete trip", color = MaterialTheme.colorScheme.error)
    }
    if (confirm) {
        AlertDialog(
            onDismissRequest = { confirm = false },
            title = { Text("Delete this trip?") },
            text = { Text("The trip and its route are removed from the log.") },
            confirmButton = {
                TextButton(onClick = {
                    confirm = false
                    Session.delete(trip)
                    onDeleted()
                }) { Text("Delete", color = MaterialTheme.colorScheme.error) }
            },
            dismissButton = { TextButton(onClick = { confirm = false }) { Text("Cancel") } },
        )
    }
}

fun degrees(v: Float): String = number(v.toDouble(), 0) + " °C"

/** What the chart under the map shows. */
private enum class Series(val label: String, val title: String) {
    SPEED("Speed", "Speed"),
    ENGINE("Engine", "Engine speed"),
    TEMPERATURE("Temp.", "Temperatures"),
    CONSUMPTION("Fuel", "Short-term consumption"),
}

/** One line of a chart: its name, colour and (time, value) points. */
private class Line(val name: String, val color: androidx.compose.ui.graphics.Color, val points: List<Pair<Long, Float>>)

/** The trip's value series as a chart, one quantity at a time. */
@Composable
private fun SeriesPanel(samples: List<TripSample>, trip: TripRecord) {
    val context = LocalContext.current
    val colors = MaterialTheme.colorScheme
    var series by rememberSaveable { mutableStateOf(Series.SPEED) }
    // the stretch of the trip in view (ms), null for all of it; kept when switching quantities
    var window by remember { mutableStateOf<Pair<Long, Long>?>(null) }
    fun line(name: String, color: androidx.compose.ui.graphics.Color, v: (TripSample) -> Float?) =
        Line(name, color, samples.mapNotNull { s -> v(s)?.let { s.timeMs.toLong() to it } })
    val lines = when (series) {
        Series.SPEED -> listOf(line("km/h", colors.primary) { it.speedKmh })
        Series.ENGINE -> listOf(line("rpm", colors.primary) { it.rpm })
        Series.TEMPERATURE -> listOf(
            line("Coolant", colors.primary) { it.coolantC },
            line("Oil", colors.tertiary) { it.oilC },
            line("Outside", colors.onSurfaceVariant) { it.outsideC },
        )
        Series.CONSUMPTION -> listOf(line("l/100 km", colors.primary) { s -> s.consumptionLPer100km?.let { minOf(it, 30.0).toFloat() } })
    }.filter { it.points.isNotEmpty() }
    val caption = when (series) {
        Series.SPEED -> "max ${number(trip.maxSpeedKmh.toDouble(), 0)} km/h"
        Series.ENGINE -> lines.firstOrNull()?.points?.maxOf { it.second }?.let { "max ${number(it.toDouble(), 0)} rpm" } ?: ""
        Series.TEMPERATURE -> trip.outsideC?.let { "outside " + degrees(it.mean) } ?: ""
        Series.CONSUMPTION -> trip.consumptionLPer100km?.let { "trip " + number(it, 1) + " l/100 km" } ?: ""
    }
    fun time(ms: Long) = DateUtils.formatDateTime(context, ms, DateUtils.FORMAT_SHOW_TIME)

    Panel {
        SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
            Series.entries.forEachIndexed { i, s ->
                SegmentedButton(
                    selected = series == s,
                    onClick = { series = s },
                    shape = SegmentedButtonDefaults.itemShape(i, Series.entries.size),
                    icon = {},
                ) { Text(s.label, maxLines = 1) }
            }
        }
        Row(Modifier.padding(top = 12.dp), verticalAlignment = androidx.compose.ui.Alignment.CenterVertically) {
            Caption(series.title, Modifier.weight(1f))
            if (window != null) {
                TextButton(onClick = { window = null }, contentPadding = PaddingValues(0.dp)) { Text("Whole trip") }
            } else {
                Caption(caption)
            }
        }
        if (lines.isEmpty()) {
            Text(
                if (series == Series.CONSUMPTION) "Not known yet. It shows once there is some road behind, and on a new car once OpenPlug has seen the tank level fall by a few litres."
                else "The car did not report this during the trip.",
                Modifier.fillMaxWidth().padding(vertical = 40.dp),
                color = colors.onSurfaceVariant,
            )
        } else {
            val t0 = samples.first().timeMs.toLong()
            val t1 = samples.last().timeMs.toLong()
            val (v0, v1) = window ?: (t0 to t1)
            val guide = trip.consumptionLPer100km?.takeIf { series == Series.CONSUMPTION }?.toFloat()
            LineChart(
                lines, v0, v1, guide,
                Modifier.fillMaxWidth().height(130.dp).padding(top = 10.dp)
                    .zoomable(t0, t1, window ?: (t0 to t1)) { window = it },
            )
            Row(Modifier.padding(top = 4.dp)) {
                Caption(time(v0), Modifier.weight(1f))
                Caption(time(v1))
            }
            if (window == null && t1 - t0 > 300_000) {
                Caption("Pinch to zoom in; double-tap for the whole trip.", Modifier.padding(top = 6.dp))
            }
            if (series == Series.TEMPERATURE) {
                Row(Modifier.padding(top = 6.dp), horizontalArrangement = Arrangement.spacedBy(14.dp)) {
                    lines.forEach { l ->
                        Row(verticalAlignment = androidx.compose.ui.Alignment.CenterVertically) {
                            androidx.compose.foundation.layout.Box(
                                Modifier.size(8.dp).background(l.color, androidx.compose.foundation.shape.CircleShape),
                            )
                            Caption(l.name, Modifier.padding(start = 6.dp))
                        }
                    }
                }
            }
            if (series == Series.CONSUMPTION) {
                Caption(
                    "From the air the engine took in over the last kilometre, weighed by how the tank level falls over many trips. The dashed line is the whole trip.",
                    Modifier.padding(top = 8.dp),
                )
            }
        }
    }
}

/**
 * Pinch (two fingers) zooms the time axis around the fingers, one finger pans a zoomed
 * chart sideways, a double tap shows the whole trip again; at least a minute stays in
 * view. A vertical drag is left to the screen, so it still scrolls.
 */
@Composable
private fun Modifier.zoomable(t0: Long, t1: Long, shown: Pair<Long, Long>, onWindow: (Pair<Long, Long>?) -> Unit): Modifier {
    val latest by rememberUpdatedState(shown)
    val total = (t1 - t0).coerceAtLeast(1)
    return this
        .pointerInput(t0, t1) { detectTapGestures(onDoubleTap = { onWindow(null) }) }
        .pointerInput(t0, t1) {
            awaitEachGesture {
                awaitFirstDown(requireUnconsumed = false)
                // the stretch in view, followed through this gesture's events
                var current = latest
                fun apply(anchor: Float, zoom: Float, panFraction: Float) {
                    val (v0, v1) = current
                    val length = (v1 - v0).coerceAtLeast(1)
                    val newLength = (length / zoom).toLong().coerceIn(minOf(60_000L, total), total)
                    val at = v0 + (anchor * length).toLong()
                    val start = (at - (anchor * newLength).toLong() - (panFraction * newLength).toLong()).coerceIn(t0, t1 - newLength)
                    current = start to start + newLength
                    onWindow(if (newLength >= total) null else current)
                }
                do {
                    val event = awaitPointerEvent()
                    val fingers = event.changes.count { it.pressed }
                    val pan = event.calculatePan()
                    val zoomed = current.second - current.first < total
                    if (fingers >= 2) {
                        apply(event.calculateCentroid(useCurrent = true).x / size.width, event.calculateZoom(), pan.x / size.width)
                        event.changes.forEach { it.consume() }
                    } else if (zoomed && abs(pan.x) > abs(pan.y)) {
                        apply(0.5f, 1f, pan.x / size.width)
                        event.changes.forEach { it.consume() }
                    }
                } while (event.changes.any { it.pressed })
            }
        }
}

/** Lines over time, with the lowest and highest value at the left edge. */
@Composable
private fun LineChart(lines: List<Line>, t0: Long, t1: Long, guide: Float?, modifier: Modifier) {
    val grid = MaterialTheme.colorScheme.outlineVariant
    val quiet = MaterialTheme.colorScheme.onSurfaceVariant
    val values = lines.flatMap { l -> l.points.map { it.second } } + listOfNotNull(guide)
    val low = minOf(0f, values.min())
    val high = values.max().let { if (it - low < 1f) low + 1f else it }
    Row(modifier) {
        Column(Modifier.fillMaxHeight().padding(end = 6.dp), verticalArrangement = Arrangement.SpaceBetween) {
            Text(number(high.toDouble(), 0), style = MaterialTheme.typography.labelSmall, color = quiet)
            Text(number(low.toDouble(), 0), style = MaterialTheme.typography.labelSmall, color = quiet)
        }
        Canvas(Modifier.weight(1f).fillMaxHeight().clipToBounds()) {
            val span = (t1 - t0).coerceAtLeast(1)
            fun x(t: Long) = (t - t0).toFloat() / span * size.width
            fun y(v: Float) = size.height - (v - low) / (high - low) * (size.height - 4.dp.toPx())
            drawLine(grid, Offset(0f, size.height), Offset(size.width, size.height), strokeWidth = 1.dp.toPx())
            drawLine(grid, Offset(0f, y(high)), Offset(size.width, y(high)), strokeWidth = 1.dp.toPx())
            guide?.let {
                drawLine(
                    quiet, Offset(0f, y(it)), Offset(size.width, y(it)), strokeWidth = 1.dp.toPx(),
                    pathEffect = androidx.compose.ui.graphics.PathEffect.dashPathEffect(floatArrayOf(10f, 8f)),
                )
            }
            lines.forEach { l ->
                val path = Path()
                l.points.forEachIndexed { i, (t, v) -> if (i == 0) path.moveTo(x(t), y(v)) else path.lineTo(x(t), y(v)) }
                drawPath(path, l.color, style = Stroke(2.2.dp.toPx(), cap = StrokeCap.Round, join = StrokeJoin.Round))
            }
        }
    }
}

/** Speed along the route, as a plain line. */
@Composable
private fun SpeedChart(route: List<RoutePoint>, modifier: Modifier) {
    val color = MaterialTheme.colorScheme.primary
    val grid = MaterialTheme.colorScheme.outlineVariant
    Canvas(modifier) {
        val t0 = route.first().timeMs.toLong()
        val span = (route.last().timeMs.toLong() - t0).coerceAtLeast(1)
        val top = (route.maxOf { it.speedKmh }).coerceAtLeast(10f)
        drawLine(grid, Offset(0f, size.height), Offset(size.width, size.height), strokeWidth = 1.dp.toPx())
        val path = Path()
        route.forEachIndexed { i, p ->
            val x = (p.timeMs.toLong() - t0).toFloat() / span * size.width
            val y = size.height - p.speedKmh / top * (size.height - 4.dp.toPx())
            if (i == 0) path.moveTo(x, y) else path.lineTo(x, y)
        }
        drawPath(path, color, style = Stroke(2.2.dp.toPx(), cap = StrokeCap.Round, join = StrokeJoin.Round))
    }
}

/** An OpenStreetMap view (osmdroid): tiles are cached in the app's cache directory. */
@SuppressLint("ClickableViewAccessibility")
private fun mapView(context: Context, interactive: Boolean, onTap: (() -> Unit)? = null): MapView {
    Configuration.getInstance().apply {
        userAgentValue = context.packageName // required by the tile servers' usage policy
        osmdroidBasePath = context.cacheDir.resolve("osmdroid")
        osmdroidTileCache = context.cacheDir.resolve("osmdroid/tiles")
    }
    return MapView(context).apply {
        setTileSource(TileSourceFactory.MAPNIK)
        zoomController.setVisibility(CustomZoomButtonsController.Visibility.NEVER)
        setMultiTouchControls(interactive)
        if (interactive) {
            // inside a scrolling page: keep map gestures for the map
            setOnTouchListener { v, _ -> v.parent?.requestDisallowInterceptTouchEvent(true); false }
        } else {
            // a still map: a tap opens it in a maps app
            setOnTouchListener { _, e ->
                if (e.action == android.view.MotionEvent.ACTION_UP) onTap?.invoke()
                true
            }
        }
    }
}

/** The map data's attribution, which the OpenStreetMap tile usage policy requires; added last, so it stays on top. */
private fun MapView.attribute() {
    overlays += CopyrightOverlay(context)
}

/** A plain round map marker: filled for the end / the car, hollow for the start. */
private fun dot(context: Context, color: Int, filled: Boolean): GradientDrawable {
    val d = context.resources.displayMetrics.density
    return GradientDrawable().apply {
        shape = GradientDrawable.OVAL
        setColor(if (filled) color else Color.WHITE)
        setStroke((3 * d).toInt(), if (filled) Color.WHITE else color)
        setSize((18 * d).toInt(), (18 * d).toInt())
    }
}

/** A trip's route with its start and end. */
@Composable
private fun RouteMap(route: List<RoutePoint>, modifier: Modifier) {
    val color = MaterialTheme.colorScheme.primary.toArgb()
    AndroidView(
        modifier = modifier,
        factory = { mapView(it, interactive = true) },
        update = { map ->
            val points = route.map { GeoPoint(it.lat, it.lon) }
            map.overlays.clear()
            map.overlays += Polyline(map).apply {
                setPoints(points)
                outlinePaint.color = color
                outlinePaint.strokeWidth = 10f
            }
            listOf("Start" to points.first(), "End" to points.last()).forEach { (title, at) ->
                map.overlays += Marker(map).apply {
                    position = at
                    this.title = title
                    icon = dot(map.context, color, filled = title == "End")
                    setAnchor(Marker.ANCHOR_CENTER, Marker.ANCHOR_CENTER)
                }
            }
            map.attribute()
            map.post { map.zoomToBoundingBox(BoundingBox.fromGeoPoints(points).increaseByScale(1.3f), false) }
            map.invalidate()
        },
        onRelease = { it.onDetach() },
    )
}

/** Where the car was left, on a small map that opens a maps app. */
@Composable
fun ParkedCard(parked: ParkedAt) {
    val context = LocalContext.current
    val color = MaterialTheme.colorScheme.primary.toArgb()
    Panel {
        Row {
            Caption("Parked", Modifier.weight(1f))
            Caption(
                DateUtils.getRelativeTimeSpanString(
                    parked.timeMs.toLong(), System.currentTimeMillis(), DateUtils.MINUTE_IN_MILLIS,
                ).toString(),
            )
        }
        AndroidView(
            modifier = Modifier.fillMaxWidth().height(150.dp).padding(top = 10.dp).clip(RoundedCornerShape(12.dp)),
            factory = { mapView(it, interactive = false, onTap = { openParked(context, parked) }) },
            update = { map ->
                val at = GeoPoint(parked.lat, parked.lon)
                map.overlays.clear()
                map.overlays += Marker(map).apply {
                    position = at
                    title = "Car"
                    icon = dot(map.context, color, filled = true)
                    setAnchor(Marker.ANCHOR_CENTER, Marker.ANCHOR_CENTER)
                }
                map.attribute()
                map.controller.setZoom(17.0)
                map.controller.setCenter(at)
                map.invalidate()
            },
            onRelease = { it.onDetach() },
        )
        val address by produceState<String?>(null, parked.lat, parked.lon) {
            value = if (Settings.lookUpAddresses(context)) {
                withContext(Dispatchers.IO) { Addresses.lookUp(context, parked.lat, parked.lon) }
            } else {
                null
            }
        }
        address?.ifEmpty { null }?.let {
            Text(it, Modifier.padding(top = 8.dp))
            if (Addresses.fromOpenStreetMap) Caption(Addresses.ATTRIBUTION)
        }
        TextButton(
            contentPadding = PaddingValues(0.dp),
            onClick = { openParked(context, parked) },
        ) { Text("Open in a maps app") }
    }
}

/** Shows where the car is parked in the phone's maps app. */
private fun openParked(context: Context, parked: ParkedAt) {
    val uri = Uri.parse("geo:${parked.lat},${parked.lon}?q=${parked.lat},${parked.lon}(Parked car)")
    runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, uri).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
}
