package com.openplug

import android.text.format.DateUtils
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.clickable
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Switch
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.openplug.core.RefuelRecord
import com.openplug.core.TripRecord
import java.time.DayOfWeek
import java.time.LocalDate
import java.time.ZoneId

// The statistics behind the Car tab's fuel and odometer tiles, from the trip log.

private fun startOf(day: LocalDate): Long = day.atStartOfDay(ZoneId.systemDefault()).toInstant().toEpochMilli()

private fun List<TripRecord>.since(ms: Long) = filter { it.startMs.toLong() >= ms }

/** Litres per 100 km over trips whose fuel is known, if they cover enough road. */
private fun consumption(trips: List<TripRecord>): Double? {
    val known = trips.filter { (it.fuelUsedL ?: 0.0) > 0 }
    val distance = known.sumOf { it.distanceKm }
    return if (distance >= 1) known.sumOf { it.fuelUsedL ?: 0.0 } / distance * 100 else null
}

@Composable
private fun Stat(value: String, label: String, modifier: Modifier) {
    Column(modifier) {
        Text(value, style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.SemiBold)
        Text(label, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

@Composable
private fun BigNumber(text: String) {
    Text(text, fontSize = 40.sp, lineHeight = 44.sp, fontWeight = FontWeight.SemiBold, maxLines = 1)
}

/** "When last seen, 2 hours ago" while the car is out of reach. */
@Composable
private fun Seen(shown: Shown?) {
    val t = shown?.timeMs ?: return
    Caption(
        "When last seen, " + DateUtils.getRelativeTimeSpanString(t, System.currentTimeMillis(), DateUtils.MINUTE_IN_MILLIS),
        Modifier.padding(top = 8.dp),
    )
}

@Composable
private fun Screen(title: String, onBack: () -> Unit, content: @Composable () -> Unit) {
    Column(
        Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = 20.dp, vertical = 8.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        TextButton(onClick = onBack, contentPadding = PaddingValues(0.dp)) { Text("‹ My car") }
        ScreenTitle(title)
        content()
    }
}

/** Bars side by side, with an optional dashed guide line. */
@Composable
private fun Bars(values: List<Double>, guide: Double?, modifier: Modifier) {
    val bar = MaterialTheme.colorScheme.primary
    val grid = MaterialTheme.colorScheme.outlineVariant
    val quiet = MaterialTheme.colorScheme.onSurfaceVariant
    val top = (listOfNotNull(values.maxOrNull(), guide).maxOrNull() ?: 1.0).coerceAtLeast(1.0)
    Row(modifier) {
        Column(Modifier.padding(end = 6.dp)) {
            Text(number(top, 0), style = MaterialTheme.typography.labelSmall, color = quiet)
        }
        Canvas(Modifier.weight(1f).height(130.dp)) {
            val slot = size.width / values.size.coerceAtLeast(1)
            val width = (slot * 0.6f).coerceAtMost(14.dp.toPx())
            fun y(v: Double) = size.height - (v / top).toFloat() * size.height
            drawLine(grid, Offset(0f, size.height), Offset(size.width, size.height), strokeWidth = 1.dp.toPx())
            values.forEachIndexed { i, v ->
                if (v > 0) {
                    drawRoundRect(
                        bar, Offset(i * slot + (slot - width) / 2, y(v)), Size(width, size.height - y(v)),
                        CornerRadius(3.dp.toPx()),
                    )
                }
            }
            guide?.let {
                drawLine(
                    quiet, Offset(0f, y(it)), Offset(size.width, y(it)), strokeWidth = 1.dp.toPx(),
                    pathEffect = PathEffect.dashPathEffect(floatArrayOf(10f, 8f)),
                )
            }
        }
    }
}

/** Fuel: the tank now, the consumption trip by trip, the fuel used and the refuels. */
@Composable
fun FuelStats(onBack: () -> Unit) {
    val journal by Session.journal.collectAsStateWithLifecycle()
    val values = carValues()
    val context = LocalContext.current
    val today = LocalDate.now()
    val average = consumption(journal.trips)
    // the last 20 trips with a consumption, oldest first
    val bars = journal.trips.filter { it.consumptionLPer100km != null }.take(20).reversed()
    var editing by remember { mutableStateOf<RefuelRecord?>(null) }
    editing?.let { RefuelEditor(it, onDone = { editing = null }) }

    Screen("Fuel", onBack) {
        Panel {
            Caption("In the tank")
            Row(Modifier.padding(top = 4.dp), verticalAlignment = androidx.compose.ui.Alignment.Bottom) {
                BigNumber(values.text(Url.FUEL, " l", 1) ?: "–")
                journal.car.tankL?.let {
                    Text(
                        " of " + litres(it), Modifier.weight(1f).padding(bottom = 6.dp),
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                } ?: androidx.compose.foundation.layout.Spacer(Modifier.weight(1f))
                values.text(Url.RANGE, " km", 0)?.let {
                    Column(horizontalAlignment = androidx.compose.ui.Alignment.End) {
                        Text(it, style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.SemiBold)
                        Caption("range")
                    }
                }
            }
            values.fuelLevel?.let { level ->
                LinearProgressIndicator(
                    progress = { level.toFloat() },
                    modifier = Modifier.fillMaxWidth().padding(top = 10.dp),
                    color = if (level < 0.15) MaterialTheme.colorScheme.tertiary else MaterialTheme.colorScheme.primary,
                    drawStopIndicator = {},
                )
            }
            Seen(values.shown(Url.FUEL))
        }

        Panel {
            Caption("Consumption")
            Row(Modifier.padding(top = 10.dp)) {
                Stat(average?.let { number(it, 1) } ?: "–", "l/100 km, all trips", Modifier.weight(1f))
                Stat(
                    consumption(journal.trips.since(startOf(today.minusDays(30))))?.let { number(it, 1) } ?: "–",
                    "last 30 days", Modifier.weight(1f),
                )
                values.shown(Url.CAR_AVERAGE)?.let { Stat(number(it.value, 1), "car's trip computer", Modifier.weight(1f)) }
            }
            journal.measured?.let { m ->
                Row(Modifier.padding(top = 12.dp)) {
                    Stat(
                        number(m.lPer100km, 1) + " l/100 km",
                        "measured at the pump: ${litres(m.litres)} over ${km(m.distanceKm)}", Modifier.weight(1f),
                    )
                }
            }
            if (bars.size >= 2) {
                Bars(bars.map { it.consumptionLPer100km ?: 0.0 }, average, Modifier.fillMaxWidth().padding(top = 14.dp))
                Caption(
                    "The last ${bars.size} trips, oldest first; the line is the average. Worked out from the air the engine takes in, " +
                        if (journal.measured == null) {
                            "calibrated by the tank level until two fill-ups to the top have their receipts."
                        } else {
                            "calibrated by your receipts."
                        },
                    Modifier.padding(top = 8.dp),
                )
            }
        }

        Panel {
            Caption("Fuel used")
            Row(Modifier.padding(top = 10.dp)) {
                Stat(litres(journal.trips.since(startOf(today.withDayOfMonth(1))).sumOf { it.fuelUsedL ?: 0.0 }), "this month", Modifier.weight(1f))
                Stat(litres(journal.trips.since(startOf(today.withDayOfYear(1))).sumOf { it.fuelUsedL ?: 0.0 }), "this year", Modifier.weight(1f))
                Stat(litres(journal.totals.fuelUsedL), "all trips", Modifier.weight(1f))
            }
        }

        Panel {
            Caption("Refuels")
            if (journal.refuels.isEmpty()) {
                Text(
                    "None noticed yet. OpenPlug sees a refuel when the tank holds more than when the car was last seen.",
                    Modifier.padding(top = 8.dp), color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            journal.refuels.forEachIndexed { i, r ->
                if (i > 0) HorizontalDivider(Modifier.padding(vertical = 10.dp), color = MaterialTheme.colorScheme.outlineVariant)
                val previous = journal.refuels.getOrNull(i + 1)?.odometerKm
                Row(
                    Modifier.padding(top = if (i == 0) 10.dp else 0.dp).clickable { editing = r },
                    verticalAlignment = androidx.compose.ui.Alignment.CenterVertically,
                ) {
                    Column(Modifier.weight(1f)) {
                        Text(
                            DateUtils.formatDateTime(
                                context, r.timeMs.toLong(),
                                DateUtils.FORMAT_SHOW_DATE or DateUtils.FORMAT_SHOW_TIME or DateUtils.FORMAT_ABBREV_MONTH,
                            ),
                            fontWeight = FontWeight.SemiBold,
                        )
                        val details = listOfNotNull(
                            r.odometerKm?.let { "at " + number(it, 0) + " km" },
                            if (r.odometerKm != null && previous != null) km(r.odometerKm!! - previous) + " since the one before" else null,
                            if (r.full) "to the top" else null,
                        )
                        if (details.isNotEmpty()) {
                            Text(details.joinToString(" · "), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                    }
                    Column(horizontalAlignment = androidx.compose.ui.Alignment.End) {
                        Text("+" + litres(r.litres), fontWeight = FontWeight.SemiBold, color = MaterialTheme.colorScheme.tertiary)
                        Text(
                            if (r.receiptL == null) "add receipt" else r.cost?.let(::money) ?: "receipt",
                            style = MaterialTheme.typography.bodySmall,
                            color = if (r.receiptL == null) MaterialTheme.colorScheme.tertiary else MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
            }
            if (journal.refuels.isNotEmpty()) {
                Caption(
                    "The car sees what goes in only up to the top of its level sender. Tap a refuel to enter the litres from the receipt.",
                    Modifier.padding(top = 12.dp),
                )
            }
        }
    }
}

// ---- receipts ----

/** An amount in the phone's currency. */
fun money(v: Double): String = java.text.NumberFormat.getCurrencyInstance().format(v)

/** A decimal number typed by the driver ("44,94" or "44.94"); null when empty or not a number. */
fun parseDecimal(text: String): Double? = text.filterNot { it.isWhitespace() }.replace(',', '.').toDoubleOrNull()

/** What the receipt of a refuel says: the litres, what it cost, and whether the tank was filled to the top. */
@Composable
fun RefuelEditor(refuel: RefuelRecord, onDone: () -> Unit) {
    fun plain(v: Double?) = v?.let { if (it % 1.0 == 0.0) it.toLong().toString() else it.toString() } ?: ""
    var litresText by remember(refuel.timeMs) { mutableStateOf(plain(refuel.receiptL)) }
    var costText by remember(refuel.timeMs) { mutableStateOf(plain(refuel.cost)) }
    var full by remember(refuel.timeMs) { mutableStateOf(refuel.receiptL == null || refuel.full) }
    val context = LocalContext.current
    AlertDialog(
        onDismissRequest = onDone,
        title = {
            Text(
                "Refuel, " + DateUtils.formatDateTime(
                    context, refuel.timeMs.toLong(),
                    DateUtils.FORMAT_SHOW_DATE or DateUtils.FORMAT_SHOW_TIME or DateUtils.FORMAT_ABBREV_MONTH,
                ),
            )
        },
        text = {
            Column {
                OutlinedTextField(
                    value = litresText,
                    onValueChange = { litresText = it },
                    label = { Text("Litres") },
                    placeholder = { Text(number(refuel.addedL, 2)) },
                    suffix = { Text("l") },
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Decimal),
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = costText,
                    onValueChange = { costText = it },
                    label = { Text("Paid (optional)") },
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Decimal),
                    modifier = Modifier.fillMaxWidth().padding(top = 8.dp),
                )
                Row(Modifier.padding(top = 12.dp), verticalAlignment = androidx.compose.ui.Alignment.CenterVertically) {
                    Text("Filled to the top", Modifier.weight(1f))
                    Switch(checked = full, onCheckedChange = { full = it })
                }
                val l = parseDecimal(litresText)
                val c = parseDecimal(costText)
                if (l != null && c != null && l > 0) Caption("${money(c / l)} per litre", Modifier.padding(top = 8.dp))
                Text(
                    "The car saw about ${litres(refuel.addedL)} go in: its tank level misses what goes in above the top of its sender. " +
                        "With the receipts of two fill-ups to the top, OpenPlug measures what the car really burnt in between " +
                        "and calibrates the consumption of every trip by it.",
                    Modifier.padding(top = 12.dp),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        },
        confirmButton = {
            TextButton(onClick = {
                Session.setReceipt(refuel, parseDecimal(litresText), parseDecimal(costText), full)
                onDone()
            }) { Text("Save") }
        },
        dismissButton = { TextButton(onClick = onDone) { Text("Cancel") } },
    )
}

/** The latest refuel, while it is recent and its receipt is missing. */
fun pendingReceipt(journal: JournalSnapshot): RefuelRecord? =
    journal.refuels.firstOrNull()?.takeIf {
        it.receiptL == null && System.currentTimeMillis() - it.timeMs.toLong() < 14 * 86_400_000L
    }

/** On the Car tab after a refuel: asks for the litres from the receipt. */
@Composable
fun ReceiptPrompt(refuel: RefuelRecord) {
    var editing by remember { mutableStateOf(false) }
    if (editing) RefuelEditor(refuel, onDone = { editing = false })
    Panel(Modifier.clickable { editing = true }) {
        Text(
            "Refuelled " + DateUtils.getRelativeTimeSpanString(refuel.timeMs.toLong()),
            fontWeight = FontWeight.SemiBold,
        )
        Text(
            "About ${litres(refuel.addedL)} by the tank level. Add the receipt for the exact litres.",
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

/** Distance: the odometer now, this week, month and year, and the last 30 days day by day. */
@Composable
fun OdometerStats(onBack: () -> Unit) {
    val journal by Session.journal.collectAsStateWithLifecycle()
    val values = carValues()
    val context = LocalContext.current
    val trips = journal.trips + listOfNotNull(journal.active)
    val today = LocalDate.now()
    val days = (29 downTo 0).map { today.minusDays(it.toLong()) }
    val perDay = days.map { d -> trips.filter { it.startMs.toLong() in startOf(d) until startOf(d.plusDays(1)) }.sumOf { it.distanceKm } }
    val last30 = perDay.sum()
    fun period(from: LocalDate, label: String): Pair<String, String> {
        val these = trips.since(startOf(from))
        return km(these.sumOf { it.distanceKm }) to label + "\n" + if (these.size == 1) "1 trip" else "${these.size} trips"
    }

    Screen("Distance", onBack) {
        Panel {
            Caption("Odometer")
            BigNumber(values.text(Url.ODOMETER, " km", 0) ?: "–")
            Seen(values.shown(Url.ODOMETER))
        }

        Panel {
            Caption("Driven")
            Row(Modifier.padding(top = 10.dp)) {
                listOf(
                    period(today.with(DayOfWeek.MONDAY), "this week"),
                    period(today.withDayOfMonth(1), "this month"),
                    period(today.withDayOfYear(1), "this year"),
                ).forEach { (value, label) -> Stat(value, label, Modifier.weight(1f)) }
            }
        }

        Panel {
            Row {
                Caption("Last 30 days", Modifier.weight(1f))
                Caption(km(last30))
            }
            Bars(perDay, null, Modifier.fillMaxWidth().padding(top = 10.dp))
            Row(Modifier.padding(top = 4.dp)) {
                fun day(d: LocalDate) = DateUtils.formatDateTime(context, startOf(d), DateUtils.FORMAT_SHOW_DATE or DateUtils.FORMAT_NO_YEAR or DateUtils.FORMAT_ABBREV_MONTH)
                Caption(day(days.first()), Modifier.weight(1f))
                Caption(day(days.last()))
            }
            Row(Modifier.padding(top = 12.dp)) {
                Stat(km(last30 / 30), "a day on average", Modifier.weight(1f))
                Stat(number(last30 / 30 * 365, 0) + " km", "a year at this rate", Modifier.weight(1f))
            }
        }

        Panel {
            Caption("Recorded by OpenPlug")
            Row(Modifier.padding(top = 10.dp)) {
                val n = journal.totals.trips.toInt()
                Stat(km(journal.totals.distanceKm), if (n == 1) "1 trip" else "$n trips", Modifier.weight(1f))
                Stat(duration(journal.totals.movingS), "driving", Modifier.weight(1f))
            }
            trips.minOfOrNull { it.startMs.toLong() }?.let {
                Caption("Since " + DateUtils.formatDateTime(context, it, DateUtils.FORMAT_SHOW_DATE or DateUtils.FORMAT_SHOW_YEAR) + ".", Modifier.padding(top = 10.dp))
            }
        }
    }
}
