package com.openplug

import android.text.format.DateUtils
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Checkbox
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.TextButton
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.openplug.core.RefuelRecord
import com.openplug.core.TripKind
import com.openplug.core.TripRecord
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId
import java.time.format.TextStyle
import java.util.Locale

/** A row of the log: a trip (finished or in progress) or a refuel. */
private sealed interface Entry {
    val timeMs: Long

    class TripEntry(val trip: TripRecord, val running: Boolean) : Entry {
        override val timeMs get() = trip.startMs.toLong()
    }

    class RefuelEntry(val refuel: RefuelRecord) : Entry {
        override val timeMs get() = refuel.timeMs.toLong()
    }
}

private fun dayOf(ms: Long): LocalDate = Instant.ofEpochMilli(ms).atZone(ZoneId.systemDefault()).toLocalDate()

@Composable
fun TripsTab() {
    val journal by Session.journal.collectAsStateWithLifecycle()
    val problem by Session.journalProblem.collectAsStateWithLifecycle()
    var period by rememberSaveable { mutableIntStateOf(1) }
    var openTrip by rememberSaveable { mutableStateOf<Long?>(null) } // start time of the trip shown in detail
    var filter by remember { mutableStateOf<TripFilter>(TripFilter.All) }
    // picking trips for the actions in the selection bar
    var selecting by rememberSaveable { mutableStateOf(false) }
    var selected by remember { mutableStateOf(setOf<ULong>()) }
    var confirmDelete by remember { mutableStateOf(false) }
    var tagging by remember { mutableStateOf(false) }

    openTrip?.let { start ->
        val trip = journal.active?.takeIf { it.startMs.toLong() == start }
            ?: journal.trips.firstOrNull { it.startMs.toLong() == start }
        if (trip != null) {
            BackHandler { openTrip = null }
            TripDetail(trip, onBack = { openTrip = null })
            return
        }
    }

    val today = LocalDate.now()
    val from: LocalDate = when (period) {
        0 -> today.minusDays(6)
        1 -> today.withDayOfMonth(1)
        else -> today.withDayOfYear(1)
    }
    val periods = listOf(
        "7 days",
        today.month.getDisplayName(TextStyle.FULL_STANDALONE, Locale.getDefault()).replaceFirstChar(Char::titlecase),
        today.year.toString(),
    )

    val inPeriod = journal.trips.filter { !dayOf(it.startMs.toLong()).isBefore(from) }
    val trips = inPeriod.filter(filter::matches)
    val filtered = filter != TripFilter.All
    val entries: List<Entry> = buildList {
        if (!filtered) journal.active?.let { add(Entry.TripEntry(it, running = true)) }
        trips.forEach { add(Entry.TripEntry(it, running = false)) }
        if (!filtered) journal.refuels.filter { !dayOf(it.timeMs.toLong()).isBefore(from) }.forEach { add(Entry.RefuelEntry(it)) }
    }.sortedByDescending { it.timeMs }
    val days = entries.groupBy { dayOf(it.timeMs) }.toList()
    val usedTags = journal.tags.filter { tag -> inPeriod.any { tag in it.tags } }
    val hasUnfiled = inPeriod.any { it.kind == TripKind.UNSET }

    if (selecting) BackHandler { selecting = false; selected = emptySet() }
    if (tagging) TagDialog(selected.toList(), onDone = { tagging = false })
    if (confirmDelete) {
        AlertDialog(
            onDismissRequest = { confirmDelete = false },
            title = { Text(if (selected.size == 1) "Delete this trip?" else "Delete ${selected.size} trips?") },
            text = { Text("The trips and their routes are removed from the log.") },
            confirmButton = {
                TextButton(onClick = {
                    confirmDelete = false
                    Session.deleteTrips(selected.toList())
                    selected = emptySet()
                }) { Text("Delete", color = MaterialTheme.colorScheme.error) }
            },
            dismissButton = { TextButton(onClick = { confirmDelete = false }) { Text("Cancel") } },
        )
    }

    Box(Modifier.fillMaxSize()) {
    LazyColumn(
        Modifier.fillMaxSize(),
        contentPadding = PaddingValues(start = 20.dp, end = 20.dp, top = 16.dp, bottom = if (selecting) 96.dp else 16.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        item {
            Row(verticalAlignment = Alignment.CenterVertically) {
                ScreenTitle("Trips")
                Box(Modifier.weight(1f))
                if (journal.trips.isNotEmpty()) {
                    TextButton(onClick = { selecting = !selecting; selected = emptySet() }) { Text(if (selecting) "Done" else "Select") }
                }
            }
        }
        problem?.let {
            item { Text("Trips are not being recorded: $it", color = MaterialTheme.colorScheme.error) }
        }
        item {
            SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
                periods.forEachIndexed { i, label ->
                    SegmentedButton(
                        selected = period == i,
                        onClick = { period = i; selected = emptySet() },
                        shape = SegmentedButtonDefaults.itemShape(i, periods.size),
                        icon = {},
                    ) { Text(label) }
                }
            }
        }
        if (usedTags.isNotEmpty() || hasUnfiled) {
            item { FilterChips(filter, { filter = it; selected = emptySet() }, usedTags, hasUnfiled) }
        }
        if (selecting) {
            item {
                val visible = trips.map { it.startMs }.toSet()
                val all = visible.isNotEmpty() && selected.containsAll(visible)
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(
                        if (selected.isEmpty()) "Tap trips to select them" else "${selected.size} selected",
                        Modifier.weight(1f),
                        fontWeight = FontWeight.SemiBold,
                    )
                    TextButton(onClick = { selected = if (all) selected - visible else selected + visible }) {
                        Text(if (all) "Deselect all" else "Select all")
                    }
                }
            }
        } else {
            item { Summary(trips) }
        }
        if (entries.isEmpty()) {
            item {
                Text(
                    "No trips in this period. A trip starts when the car moves while OpenPlug is connected, and ends 15 minutes after the connection drops.",
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
        days.forEach { (day, rows) ->
            item(key = day.toEpochDay()) {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Caption(dayLabel(day, today).uppercase())
                    Panel {
                        rows.forEachIndexed { i, entry ->
                            if (i > 0) HorizontalDivider(Modifier.padding(vertical = 12.dp), color = MaterialTheme.colorScheme.outlineVariant)
                            when (entry) {
                                is Entry.TripEntry -> {
                                    val start = entry.trip.startMs
                                    TripRow(
                                        entry.trip, entry.running,
                                        selected = if (selecting && !entry.running) start in selected else null,
                                        onOpen = {
                                            when {
                                                !selecting -> openTrip = start.toLong()
                                                entry.running -> {}
                                                start in selected -> selected = selected - start
                                                else -> selected = selected + start
                                            }
                                        },
                                        onLongPress = {
                                            if (!entry.running) {
                                                selecting = true
                                                selected = selected + start
                                            }
                                        },
                                    )
                                }
                                is Entry.RefuelEntry -> RefuelRow(entry.refuel)
                            }
                        }
                    }
                }
            }
        }
    }
    if (selecting) {
        SelectionBar(
            selected.toList(), onTags = { tagging = true }, onDelete = { confirmDelete = true },
            Modifier.align(Alignment.BottomCenter),
        )
    }
    }
}

@Composable
private fun dayLabel(day: LocalDate, today: LocalDate): String = when (day) {
    today -> "Today"
    today.minusDays(1) -> "Yesterday"
    else -> DateUtils.formatDateTime(
        LocalContext.current,
        day.atStartOfDay(ZoneId.systemDefault()).toInstant().toEpochMilli(),
        DateUtils.FORMAT_SHOW_DATE or DateUtils.FORMAT_SHOW_WEEKDAY or DateUtils.FORMAT_ABBREV_ALL,
    )
}

@Composable
private fun Summary(trips: List<TripRecord>) {
    val distance = trips.sumOf { it.distanceKm }
    val moving = trips.sumOf { it.movingS.toLong() }.toULong()
    val withFuel = trips.filter { it.fuelUsedL != null }
    val fuel = withFuel.sumOf { it.fuelUsedL ?: 0.0 }
    val fuelDistance = withFuel.sumOf { it.distanceKm }
    Panel {
        Row {
            Stat(km(distance), if (trips.size == 1) "1 trip" else "${trips.size} trips", Modifier.weight(1f))
            Stat(duration(moving), "driving", Modifier.weight(1f))
        }
        Row(Modifier.padding(top = 14.dp)) {
            Stat(if (fuel > 0) litres(fuel) else "–", "fuel used", Modifier.weight(1f))
            Stat(
                if (fuel > 0 && fuelDistance >= 1) number(fuel / fuelDistance * 100, 1) else "–",
                "l/100 km average",
                Modifier.weight(1f),
            )
        }
        val business = trips.filter { it.kind == TripKind.BUSINESS }.sumOf { it.distanceKm }
        val personal = trips.filter { it.kind == TripKind.PRIVATE }.sumOf { it.distanceKm }
        if (business > 0 || personal > 0) {
            val open = (distance - business - personal).coerceAtLeast(0.0)
            Caption(
                listOf(business to "business", personal to "private", open to "not filed")
                    .filter { it.first >= 0.05 }.joinToString(" · ") { km(it.first) + " " + it.second },
                Modifier.padding(top = 12.dp),
            )
        }
    }
}

@Composable
private fun Stat(value: String, label: String, modifier: Modifier) {
    Column(modifier) {
        Text(value, style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.SemiBold)
        Text(label, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

@Composable
private fun time(ms: ULong): String = DateUtils.formatDateTime(LocalContext.current, ms.toLong(), DateUtils.FORMAT_SHOW_TIME)

/** A trip in the log; [selected] is set while picking trips (null when it cannot be picked). */
@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun TripRow(trip: TripRecord, running: Boolean, selected: Boolean?, onOpen: () -> Unit, onLongPress: () -> Unit) {
    Row(Modifier.combinedClickable(onClick = onOpen, onLongClick = onLongPress), verticalAlignment = Alignment.CenterVertically) {
        if (selected != null) Checkbox(checked = selected, onCheckedChange = { onOpen() })
        Column(Modifier.weight(1f)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(
                    if (running) time(trip.startMs) + " – now" else time(trip.startMs) + " – " + time(trip.endMs),
                    fontWeight = FontWeight.SemiBold,
                )
                if (trip.kind != TripKind.UNSET) KindBadge(trip.kind, Modifier.padding(start = 8.dp))
            }
            places(trip)?.let { Text(it, style = MaterialTheme.typography.bodyMedium, maxLines = 1) }
            val details = buildList {
                add(duration(trip.movingS))
                trip.consumptionLPer100km?.let { add(number(it, 1) + " l/100 km") }
                if (running) add("in progress")
            }
            Text(
                details.joinToString(" · "),
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            if (trip.note.isNotEmpty()) {
                Text(
                    trip.note,
                    style = MaterialTheme.typography.bodyMedium,
                    fontStyle = FontStyle.Italic,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 2,
                )
            }
            if (trip.tags.isNotEmpty()) TagLine(trip.tags)
        }
        Text(km(trip.distanceKm), style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.SemiBold)
    }
}

/** "Brno → Blansko": the towns of the ends, or the streets for a trip within one town. */
private fun places(trip: TripRecord): String? {
    fun town(a: String?) = a?.ifEmpty { null }?.substringAfterLast(", ")
    fun street(a: String?) = a?.ifEmpty { null }?.substringBefore(", ")
    val (a, b) = town(trip.startAddress) to town(trip.endAddress)
    return when {
        a != null && b != null && a == b -> listOfNotNull(street(trip.startAddress), street(trip.endAddress)).joinToString(" → ")
        a != null && b != null -> "$a → $b"
        else -> a ?: b
    }
}

@Composable
private fun KindBadge(kind: TripKind, modifier: Modifier = Modifier) {
    val colors = MaterialTheme.colorScheme
    val business = kind == TripKind.BUSINESS
    Text(
        if (business) "Business" else "Private",
        modifier
            .background(if (business) colors.primaryContainer else colors.surfaceContainerHighest, RoundedCornerShape(50))
            .padding(horizontal = 8.dp, vertical = 2.dp),
        style = MaterialTheme.typography.labelSmall,
        color = if (business) colors.onPrimaryContainer else colors.onSurfaceVariant,
    )
}

@Composable
private fun RefuelRow(refuel: RefuelRecord) {
    val colors = MaterialTheme.colorScheme
    Row(verticalAlignment = Alignment.CenterVertically) {
        Box(
            Modifier.size(32.dp).background(colors.tertiaryContainer, RoundedCornerShape(10.dp)),
            contentAlignment = Alignment.Center,
        ) { Icon(painterResource(R.drawable.ic_fuel), null, Modifier.size(18.dp), tint = colors.onTertiaryContainer) }
        Column(Modifier.weight(1f).padding(start = 12.dp)) {
            Text("Refuel", fontWeight = FontWeight.SemiBold)
            val at = refuel.odometerKm?.let { " · at ${number(it, 0)} km" } ?: ""
            Text(time(refuel.timeMs) + at, style = MaterialTheme.typography.bodyMedium, color = colors.onSurfaceVariant)
        }
        Text("+" + litres(refuel.litres), style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold, color = colors.tertiary)
    }
}
