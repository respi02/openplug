package com.openplug

import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.text.format.DateUtils
import android.util.SizeF
import android.view.View
import android.widget.RemoteViews
import org.json.JSONObject
import java.text.DateFormat
import java.util.Date

/**
 * What the home screen widget shows: the car's state as the app last knew it. Kept in
 * its own preferences, so the widget can be drawn while the session is not running
 * (after a reboot, or with the process gone).
 */
internal data class CarSnapshot(
    /** notSetUp, off, waiting, connected, driving or paused (see the iOS `CarSnapshot`). */
    val link: String,
    val seenAtMs: Long? = null,
    val fuelFraction: Double? = null,
    val fuelL: Double? = null,
    val rangeKm: Double? = null,
    val odometerKm: Double? = null,
    val tripKm: Double? = null,
    val tripStartedMs: Long? = null,
    val parkedLat: Double? = null,
    val parkedLon: Double? = null,
    val parkedMs: Long? = null,
    val parkedPlace: String? = null,
    val weekKm: Double? = null,
    val serviceSoon: String? = null,
) {
    val isLive get() = link == "connected" || link == "driving"
    val lowFuel get() = (fuelFraction ?: 1.0) < 0.15

    fun toJson(): String = JSONObject().apply {
        put("link", link)
        seenAtMs?.let { put("seenAtMs", it) }
        fuelFraction?.let { put("fuelFraction", it) }
        fuelL?.let { put("fuelL", it) }
        rangeKm?.let { put("rangeKm", it) }
        odometerKm?.let { put("odometerKm", it) }
        tripKm?.let { put("tripKm", it) }
        tripStartedMs?.let { put("tripStartedMs", it) }
        parkedLat?.let { put("parkedLat", it) }
        parkedLon?.let { put("parkedLon", it) }
        parkedMs?.let { put("parkedMs", it) }
        parkedPlace?.let { put("parkedPlace", it) }
        weekKm?.let { put("weekKm", it) }
        serviceSoon?.let { put("serviceSoon", it) }
    }.toString()

    companion object {
        fun fromJson(s: String): CarSnapshot? = runCatching {
            val o = JSONObject(s)
            fun d(k: String) = if (o.has(k)) o.getDouble(k) else null
            fun l(k: String) = if (o.has(k)) o.getLong(k) else null
            fun t(k: String) = if (o.has(k)) o.getString(k) else null
            CarSnapshot(
                o.getString("link"), l("seenAtMs"), d("fuelFraction"), d("fuelL"), d("rangeKm"), d("odometerKm"),
                d("tripKm"), l("tripStartedMs"), d("parkedLat"), d("parkedLon"), l("parkedMs"), t("parkedPlace"),
                d("weekKm"), t("serviceSoon"),
            )
        }.getOrNull()
    }
}

/**
 * Keeps the widget's copy of the car's state up to date: at once when something it
 * shows changes in kind (connected, parked, a trip finished, a refuel), otherwise at
 * most once a minute while driving.
 */
internal object WidgetFeed {
    private const val PREFS = "widget"
    private const val KEY = "car"
    private const val DRIFT_EVERY_MS = 60_000L

    private var saved: CarSnapshot? = null
    private var savedAt = 0L

    fun load(context: Context): CarSnapshot? =
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getString(KEY, null)?.let(CarSnapshot::fromJson)

    @Synchronized
    fun update(context: Context) {
        val app = context.applicationContext
        val next = snapshot(app)
        val now = System.currentTimeMillis()
        val was = saved ?: load(app)
        if (next.copy(seenAtMs = null) == was?.copy(seenAtMs = null)) return
        if (was != null && !changesInKind(was, next) && now - savedAt < DRIFT_EVERY_MS) return
        val stamped = if (next.isLive) next.copy(seenAtMs = now) else next
        app.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putString(KEY, stamped.toJson()).apply()
        saved = stamped
        savedAt = now
        CarWidget.redraw(app)
    }

    private fun changesInKind(a: CarSnapshot, b: CarSnapshot): Boolean {
        fun percent(s: CarSnapshot) = s.fuelFraction?.let { Math.round(it * 100) }
        return a.link != b.link || a.parkedMs != b.parkedMs || a.parkedPlace != b.parkedPlace ||
            a.serviceSoon != b.serviceSoon || (percent(a) != percent(b) && !b.isLive) ||
            (a.fuelFraction == null) != (b.fuelFraction == null)
    }

    private fun snapshot(context: Context): CarSnapshot {
        val state = Session.state.value
        val j = Session.journal.value
        val connected = state is LinkState.Connected
        val values = CarValues(connected, Session.readings.value, j)
        val link = when (state) {
            is LinkState.Connected -> if (j.tripRunning) "driving" else "connected"
            is LinkState.Idle, is LinkState.Failed -> if (Settings.saved(context) != null) "off" else "notSetUp"
            is LinkState.Waiting, is LinkState.Connecting -> if (j.active != null) "paused" else "waiting"
        }
        val last = j.trips.firstOrNull()
        val parked = j.parked.takeIf { Settings.recordRoutes(context) && !connected }
        // the address of the place the last trip ended, if it is where the car stands
        val place = parked?.let { p ->
            last?.end?.takeIf { Math.abs(it.lat - p.lat) + Math.abs(it.lon - p.lon) < 0.001 }?.let { last.endAddress }
        }
        return CarSnapshot(
            link = link,
            seenAtMs = j.last.maxOfOrNull { it.timeMs.toLong() },
            fuelFraction = values.fuelLevel,
            fuelL = values.shown(Url.FUEL)?.value,
            rangeKm = values.shown(Url.RANGE)?.value,
            odometerKm = values.shown(Url.ODOMETER)?.value,
            tripKm = j.active?.let { Math.round(it.distanceKm * 10) / 10.0 },
            tripStartedMs = j.active?.startMs?.toLong(),
            parkedLat = parked?.lat,
            parkedLon = parked?.lon,
            parkedMs = parked?.timeMs?.toLong(),
            parkedPlace = place?.substringBefore(", "),
            weekKm = weekKm(j)?.let { Math.round(it * 10) / 10.0 },
            serviceSoon = j.service?.takeIf { it.soon }?.let { "Service " + serviceLeft(it) },
        )
    }
}

/**
 * The car at a glance on the home screen: fuel, range and where the car is; wide, it
 * also has buttons into the app (fuel, distance, trips, the parking place).
 */
class CarWidget : AppWidgetProvider() {

    override fun onUpdate(context: Context, manager: AppWidgetManager, ids: IntArray) {
        for (id in ids) draw(context, manager, id)
    }

    override fun onAppWidgetOptionsChanged(context: Context, manager: AppWidgetManager, id: Int, options: Bundle) {
        draw(context, manager, id)
    }

    companion object {
        fun redraw(context: Context) {
            val manager = AppWidgetManager.getInstance(context)
            val ids = manager.getAppWidgetIds(ComponentName(context, CarWidget::class.java))
            for (id in ids) draw(context, manager, id)
        }

        private fun draw(context: Context, manager: AppWidgetManager, id: Int) {
            val car = WidgetFeed.load(context)
            val now = System.currentTimeMillis()
            val views = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                // the launcher picks the layout that fits the size the widget has
                RemoteViews(
                    mapOf(
                        SizeF(110f, 110f) to views(context, car, now, wide = false),
                        SizeF(250f, 110f) to views(context, car, now, wide = true),
                    ),
                )
            } else {
                val width = manager.getAppWidgetOptions(id).getInt(AppWidgetManager.OPTION_APPWIDGET_MIN_WIDTH)
                views(context, car, now, wide = width >= 250)
            }
            manager.updateAppWidget(id, views)
        }

        /** Opens the app, on one of its screens (see [MainActivity.OPEN]). */
        private fun open(context: Context, what: String): PendingIntent =
            PendingIntent.getActivity(
                context,
                what.hashCode(),
                Intent(context, MainActivity::class.java)
                    .putExtra(MainActivity.OPEN, what)
                    .setFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP),
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
            )

        private fun views(context: Context, car: CarSnapshot?, now: Long, wide: Boolean): RemoteViews {
            val v = RemoteViews(context.packageName, if (wide) R.layout.widget_car_wide else R.layout.widget_car)
            v.setOnClickPendingIntent(R.id.widget_root, open(context, "car"))

            val fuel = car?.fuelFraction
            val low = car?.lowFuel == true
            v.setTextViewText(
                R.id.widget_fuel,
                fuel?.let { "${Math.round(it * 100)} %" } ?: car?.fuelL?.let { number(it, 0) + " l" } ?: "–",
            )
            v.setTextColor(R.id.widget_fuel, context.getColor(if (low) R.color.widget_amber else R.color.widget_accent))
            v.setInt(R.id.widget_fuel_icon, "setColorFilter", context.getColor(if (low) R.color.widget_amber else R.color.widget_accent))
            // two bars, petrol and amber, as a widget cannot recolour one before Android 12
            v.setViewVisibility(R.id.widget_bar, if (fuel != null && !low) View.VISIBLE else View.GONE)
            v.setViewVisibility(R.id.widget_bar_low, if (fuel != null && low) View.VISIBLE else View.GONE)
            val percent = fuel?.let { Math.round(it * 100).toInt() } ?: 0
            v.setProgressBar(R.id.widget_bar, 100, percent, false)
            v.setProgressBar(R.id.widget_bar_low, 100, percent, false)
            val range = car?.rangeKm?.let { number(it, 0) + " km" }
            v.setTextViewText(R.id.widget_range, range?.let { if (wide) it else "$it range" } ?: "")
            v.setViewVisibility(R.id.widget_range, if (range != null) View.VISIBLE else View.GONE)

            val (status, detail) = status(car, now)
            v.setTextViewText(R.id.widget_status, status)
            v.setTextViewText(R.id.widget_detail, detail ?: "")
            v.setViewVisibility(R.id.widget_detail, if (detail.isNullOrEmpty()) View.GONE else View.VISIBLE)

            if (wide) {
                v.setTextViewText(R.id.widget_odometer, car?.odometerKm?.let { number(it, 0) + " km" } ?: "")
                val week = car?.weekKm?.let { km(it) + " this week" }
                v.setTextViewText(R.id.widget_week, week ?: car?.serviceSoon ?: "")
                v.setTextColor(
                    R.id.widget_week,
                    context.getColor(if (week == null && car?.serviceSoon != null) R.color.widget_amber else R.color.widget_quiet),
                )
                v.setOnClickPendingIntent(R.id.widget_go_fuel, open(context, "fuel"))
                v.setOnClickPendingIntent(R.id.widget_go_distance, open(context, "odometer"))
                v.setOnClickPendingIntent(R.id.widget_go_trips, open(context, "trips"))
                // the parking place in a map app while the car stands, else the last trip
                val lat = car?.parkedLat
                val lon = car?.parkedLon
                if (lat != null && lon != null && car.link == "waiting") {
                    v.setImageViewResource(R.id.widget_go_last, R.drawable.ic_pin)
                    val maps = Intent(Intent.ACTION_VIEW, Uri.parse("geo:$lat,$lon?q=$lat,$lon(Parked car)"))
                    v.setOnClickPendingIntent(
                        R.id.widget_go_last,
                        PendingIntent.getActivity(context, 7, maps, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT),
                    )
                } else {
                    v.setImageViewResource(R.id.widget_go_last, R.drawable.ic_history)
                    v.setOnClickPendingIntent(R.id.widget_go_last, open(context, "trip"))
                }
            }
            return v
        }

        /** What the car is doing, and a second line on where or since when. */
        private fun status(car: CarSnapshot?, now: Long): Pair<String, String?> {
            car ?: return "Open OpenPlug" to null
            fun ago(ms: Long?): String? = ms?.let {
                if (now - it < 60_000) "just now"
                else DateUtils.getRelativeTimeSpanString(it, now, DateUtils.MINUTE_IN_MILLIS, DateUtils.FORMAT_ABBREV_RELATIVE).toString()
            }
            // a paused trip the app could not close yet is over after 15 minutes
            val link = if (car.link == "paused" && car.seenAtMs != null && now - car.seenAtMs > 15 * 60_000) "waiting" else car.link
            return when (link) {
                "notSetUp" -> "Not set up" to null
                "off" -> "Not connected" to ago(car.seenAtMs)?.let { "seen $it" }
                "connected" -> "Connected" to null
                "driving" -> (car.tripKm?.let { "Driving · " + km(it) } ?: "Driving") to
                    car.tripStartedMs?.let { "since " + DateFormat.getTimeInstance(DateFormat.SHORT).format(Date(it)) }
                "paused" -> "Trip paused" to car.tripKm?.let { km(it) + " so far" }
                else -> "Parked" to listOfNotNull(car.parkedPlace, ago(car.parkedMs ?: car.seenAtMs)).joinToString(" · ")
            }
        }
    }
}
