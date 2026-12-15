package com.openplug

import android.content.Context
import android.content.Intent
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TriStateCheckbox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.openplug.core.TripKind
import com.openplug.core.TripRecord
import com.openplug.core.predefinedTags

/** Which trips the log shows. */
sealed interface TripFilter {
    fun matches(trip: TripRecord): Boolean

    data object All : TripFilter {
        override fun matches(trip: TripRecord) = true
    }

    /** Not filed as business or private yet. */
    data object Unfiled : TripFilter {
        override fun matches(trip: TripRecord) = trip.kind == TripKind.UNSET
    }

    data class Tag(val name: String) : TripFilter {
        override fun matches(trip: TripRecord) = name in trip.tags
    }
}

/** The filters above the log: all trips, the unfiled ones, each tag in use. */
@Composable
fun FilterChips(filter: TripFilter, onFilter: (TripFilter) -> Unit, tags: List<String>, hasUnfiled: Boolean) {
    Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        FilterChip(selected = filter == TripFilter.All, onClick = { onFilter(TripFilter.All) }, label = { Text("All") })
        if (hasUnfiled || filter == TripFilter.Unfiled) {
            FilterChip(selected = filter == TripFilter.Unfiled, onClick = { onFilter(TripFilter.Unfiled) }, label = { Text("Not filed") })
        }
        tags.forEach { tag ->
            val f = TripFilter.Tag(tag)
            FilterChip(selected = filter == f, onClick = { onFilter(f) }, label = { Text(tag) })
        }
    }
}

/** A trip's tags in one line. */
@Composable
fun TagLine(tags: List<String>, modifier: Modifier = Modifier) {
    Text(
        "# " + tags.joinToString(" · "),
        modifier,
        style = MaterialTheme.typography.bodyMedium,
        color = MaterialTheme.colorScheme.primary,
        maxLines = 1,
    )
}

/**
 * The tags of one or more trips: tapping a tag puts it on all of them, or takes it off
 * when all of them have it. New tags are typed in; the driver's own can be deleted.
 */
@Composable
fun TagDialog(starts: List<ULong>, onDone: () -> Unit) {
    val journal by Session.journal.collectAsStateWithLifecycle()
    val predefined = remember { predefinedTags().toSet() }
    val trips = journal.trips.filter { it.startMs in starts }
    var newTag by remember { mutableStateOf("") }
    fun add() {
        val tag = newTag.trim()
        newTag = ""
        if (tag.isEmpty()) return
        if (starts.isEmpty()) Session.addTag(tag) else Session.tag(starts, tag, true)
    }
    AlertDialog(
        onDismissRequest = onDone,
        title = { Text(if (starts.size == 1) "Tags" else "Tags for ${starts.size} trips") },
        text = {
            Column {
                Column(Modifier.heightIn(max = 360.dp).verticalScroll(rememberScrollState())) {
                    journal.tags.forEach { tag ->
                        val n = trips.count { tag in it.tags }
                        val all = n > 0 && n == trips.size
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            TriStateCheckbox(
                                state = when {
                                    all -> ToggleableState.On
                                    n > 0 -> ToggleableState.Indeterminate
                                    else -> ToggleableState.Off
                                },
                                onClick = { Session.tag(starts, tag, !all) },
                            )
                            Text(tag, Modifier.weight(1f))
                            if (n > 0 && !all) {
                                Text("$n of ${trips.size}", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                            }
                            if (tag !in predefined) {
                                TextButton(onClick = { Session.deleteTag(tag) }) {
                                    Text("Delete", color = MaterialTheme.colorScheme.error)
                                }
                            }
                        }
                    }
                }
                Row(Modifier.padding(top = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                    OutlinedTextField(
                        value = newTag,
                        onValueChange = { newTag = it },
                        placeholder = { Text("New tag") },
                        singleLine = true,
                        modifier = Modifier.weight(1f),
                    )
                    TextButton(onClick = ::add, enabled = newTag.isNotBlank()) { Text("Add") }
                }
                Text(
                    "Deleting a tag of your own takes it off every trip.",
                    Modifier.padding(top = 8.dp),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        },
        confirmButton = { TextButton(onClick = onDone) { Text("Done") } },
    )
}

/** What can be done to the selected trips. */
@Composable
fun SelectionBar(starts: List<ULong>, onTags: () -> Unit, onDelete: () -> Unit, modifier: Modifier = Modifier) {
    val context = LocalContext.current
    val enabled = starts.isNotEmpty()
    Surface(
        modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 8.dp),
        shape = MaterialTheme.shapes.extraLarge,
        tonalElevation = 6.dp,
        shadowElevation = 6.dp,
    ) {
        val pad = PaddingValues(horizontal = 6.dp)
        Row(Modifier.padding(horizontal = 2.dp, vertical = 2.dp), horizontalArrangement = Arrangement.SpaceEvenly) {
            TextButton(onClick = { Session.setKind(starts, TripKind.BUSINESS) }, enabled = enabled, contentPadding = pad) { Text("Business") }
            TextButton(onClick = { Session.setKind(starts, TripKind.PRIVATE) }, enabled = enabled, contentPadding = pad) { Text("Private") }
            TextButton(onClick = onTags, enabled = enabled, contentPadding = pad) { Text("Tags") }
            TextButton(onClick = { Session.exportCsv(starts)?.let { shareCsv(context, it) } }, enabled = enabled, contentPadding = pad) {
                Text("Export")
            }
            TextButton(onClick = onDelete, enabled = enabled, contentPadding = pad) {
                Text("Delete", color = if (enabled) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
    }
}

/** Hands trips as CSV text to another app. */
fun shareCsv(context: Context, csv: String) {
    val send = Intent(Intent.ACTION_SEND)
        .setType("text/plain")
        .putExtra(Intent.EXTRA_SUBJECT, "OpenPlug trips")
        .putExtra(Intent.EXTRA_TEXT, csv)
    context.startActivity(Intent.createChooser(send, "Export trips"))
}
