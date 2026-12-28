package com.jyroxa.app.ui.components

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.widget.Toast
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.InsertDriveFile
import androidx.compose.material.icons.filled.Android
import androidx.compose.material.icons.filled.AudioFile
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.ContentCopy
import androidx.compose.material.icons.filled.Description
import androidx.compose.material.icons.filled.FolderZip
import androidx.compose.material.icons.filled.Image
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.Pause
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.VideoFile
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.jyroxa.app.data.model.DownloadItem
import com.jyroxa.app.data.model.DownloadState
import com.jyroxa.app.data.model.LinkCategory
import com.jyroxa.app.data.model.SegmentProgress
import com.jyroxa.app.data.model.classifyDownloadCategory
import com.jyroxa.app.ui.theme.BackgroundDark
import com.jyroxa.app.ui.theme.DividerDark
import com.jyroxa.app.ui.theme.OnSurfaceDark
import com.jyroxa.app.ui.theme.OnSurfaceVariantDark
import com.jyroxa.app.ui.theme.PrimaryDark
import com.jyroxa.app.ui.theme.SpeedAmber
import com.jyroxa.app.ui.theme.SpeedRed
import com.jyroxa.app.ui.theme.SurfaceDark
import java.text.SimpleDateFormat
import java.util.Calendar
import java.util.Date
import java.util.Locale

@Composable
fun DownloadCard(
    item: DownloadItem,
    onPause: (Long) -> Unit,
    onResume: (Long) -> Unit,
    onCancel: (Long) -> Unit,
    onRetry: (Long) -> Unit,
    onDelete: (Long) -> Unit = {},
    modifier: Modifier = Modifier
) {
    val context = LocalContext.current
    var isExpanded by remember { mutableStateOf(false) }
    var showMenu by remember { mutableStateOf(false) }
    val category = classifyDownloadCategory(item.fileName)

    Column(
        modifier = modifier
            .fillMaxWidth()
            .background(BackgroundDark)
            .clickable { isExpanded = !isExpanded }
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 16.dp, vertical = 14.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically
            ) {
                FileTypeThumbnail(category = category.toLinkCategory())
                Spacer(modifier = Modifier.width(12.dp))

                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = item.fileName,
                        style = MaterialTheme.typography.titleMedium.copy(fontWeight = FontWeight.Bold),
                        color = OnSurfaceDark,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis
                    )
                    Spacer(modifier = Modifier.height(2.dp))
                    val pctText = String.format(Locale.US, "%.1f%%", item.progressPercent)
                    Text(
                        text = "${item.formattedDownloaded} of ${item.formattedTotal} • $pctText",
                        style = MaterialTheme.typography.bodyMedium,
                        color = OnSurfaceVariantDark,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis
                    )
                    val secondLine = when {
                        item.state.isRunning -> {
                            val etaPart = if (item.formattedEta.isNotBlank()) " • ${item.formattedEta} left" else ""
                            "${item.formattedSpeed}$etaPart"
                        }
                        item.state == DownloadState.PAUSED -> "Paused"
                        item.state == DownloadState.QUEUED -> "Queued"
                        item.state == DownloadState.FAILED -> item.errorMessage ?: "Failed"
                        item.state == DownloadState.CANCELLED -> "Cancelled"
                        else -> item.state.label
                    }
                    Text(
                        text = secondLine,
                        style = MaterialTheme.typography.bodySmall,
                        color = if (item.state == DownloadState.FAILED) SpeedRed else if (item.state == DownloadState.PAUSED) SpeedAmber else OnSurfaceVariantDark,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis
                    )
                }

                Spacer(modifier = Modifier.width(8.dp))

                when {
                    item.state.isRunning -> {
                        IconButton(
                            onClick = { onPause(item.id) },
                            modifier = Modifier
                                .size(38.dp)
                                .clip(CircleShape)
                                .background(PrimaryDark.copy(alpha = 0.14f))
                        ) {
                            Icon(
                                imageVector = Icons.Default.Pause,
                                contentDescription = "Pause",
                                tint = PrimaryDark,
                                modifier = Modifier.size(20.dp)
                            )
                        }
                    }
                    item.state == DownloadState.PAUSED || item.state == DownloadState.QUEUED -> {
                        IconButton(
                            onClick = { onResume(item.id) },
                            modifier = Modifier
                                .size(38.dp)
                                .clip(CircleShape)
                                .background(PrimaryDark.copy(alpha = 0.14f))
                        ) {
                            Icon(
                                imageVector = Icons.Default.PlayArrow,
                                contentDescription = "Resume",
                                tint = PrimaryDark,
                                modifier = Modifier.size(20.dp)
                            )
                        }
                    }
                    item.state == DownloadState.FAILED || item.state == DownloadState.CANCELLED -> {
                        IconButton(
                            onClick = { onRetry(item.id) },
                            modifier = Modifier
                                .size(38.dp)
                                .clip(CircleShape)
                                .background(PrimaryDark.copy(alpha = 0.14f))
                        ) {
                            Icon(
                                imageVector = Icons.Default.Refresh,
                                contentDescription = "Retry",
                                tint = PrimaryDark,
                                modifier = Modifier.size(20.dp)
                            )
                        }
                    }
                }

                Box {
                    IconButton(
                        onClick = { showMenu = true },
                        modifier = Modifier.size(32.dp)
                    ) {
                        Icon(
                            imageVector = Icons.Default.MoreVert,
                            contentDescription = "More actions",
                            tint = OnSurfaceVariantDark,
                            modifier = Modifier.size(18.dp)
                        )
                    }
                    DropdownMenu(
                        expanded = showMenu,
                        onDismissRequest = { showMenu = false }
                    ) {
                        DropdownMenuItem(
                            text = { Text("Copy URL", color = OnSurfaceDark) },
                            leadingIcon = { Icon(Icons.Default.ContentCopy, contentDescription = null, tint = OnSurfaceVariantDark) },
                            onClick = {
                                showMenu = false
                                copyUrlToClipboard(context, item.url)
                            }
                        )
                        if (item.state == DownloadState.FAILED || item.state == DownloadState.CANCELLED) {
                            DropdownMenuItem(
                                text = { Text("Retry", color = OnSurfaceDark) },
                                leadingIcon = { Icon(Icons.Default.Refresh, contentDescription = null, tint = PrimaryDark) },
                                onClick = {
                                    showMenu = false
                                    onRetry(item.id)
                                }
                            )
                        }
                        if (item.state != DownloadState.COMPLETED && item.state != DownloadState.CANCELLED) {
                            DropdownMenuItem(
                                text = { Text("Cancel", color = SpeedRed) },
                                leadingIcon = { Icon(Icons.Default.Close, contentDescription = null, tint = SpeedRed) },
                                onClick = {
                                    showMenu = false
                                    onCancel(item.id)
                                }
                            )
                        }
                        DropdownMenuItem(
                            text = { Text("Delete", color = SpeedRed) },
                            leadingIcon = { Icon(Icons.Default.Delete, contentDescription = null, tint = SpeedRed) },
                            onClick = {
                                showMenu = false
                                onDelete(item.id)
                            }
                        )
                    }
                }
            }

            if (item.state != DownloadState.COMPLETED) {
                val segmentsToShow = if (item.segments.isNotEmpty()) {
                    item.segments
                } else {
                    listOf(
                        SegmentProgress(
                            segmentIndex = 0,
                            startByte = 0L,
                            endByte = item.totalBytes,
                            downloadedBytes = item.downloadedBytes
                        )
                    )
                }

                Column(
                    modifier = Modifier.fillMaxWidth(),
                    verticalArrangement = Arrangement.spacedBy(4.dp)
                ) {
                    SegmentProgressBar(segments = segmentsToShow, barHeight = 5)
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.End
                    ) {
                        val connCount = if (item.segments.isNotEmpty()) item.segments.size else item.connections
                        Text(
                            text = if (connCount == 1) "1 connection" else "$connCount connections",
                            style = MaterialTheme.typography.labelSmall,
                            color = OnSurfaceVariantDark
                        )
                    }
                }
            }

            AnimatedVisibility(
                visible = isExpanded,
                enter = expandVertically() + fadeIn(),
                exit = shrinkVertically() + fadeOut()
            ) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(top = 6.dp),
                    verticalArrangement = Arrangement.spacedBy(10.dp)
                ) {
                    HorizontalDivider(color = DividerDark, thickness = 1.dp)

                    if (item.speedHistory.isNotEmpty()) {
                        Text(
                            text = "Speed History",
                            style = MaterialTheme.typography.labelMedium,
                            color = OnSurfaceVariantDark
                        )
                        SpeedGraph(
                            speedHistory = item.speedHistory,
                            currentSpeedBps = item.speedBps,
                            modifier = Modifier
                                .fillMaxWidth()
                                .height(64.dp)
                        )
                    }

                    if (item.segments.isNotEmpty()) {
                        Text(
                            text = "Segment Breakdown (${item.segments.size})",
                            style = MaterialTheme.typography.labelMedium,
                            color = OnSurfaceVariantDark
                        )
                        item.segments.forEach { seg ->
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.SpaceBetween
                            ) {
                                Text(
                                    text = "Connection ${seg.segmentIndex + 1}",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = OnSurfaceVariantDark
                                )
                                Text(
                                    text = "${String.format(Locale.US, "%.1f", seg.progressPercent)}%",
                                    style = MaterialTheme.typography.labelSmall,
                                    color = PrimaryDark
                                )
                            }
                        }
                    }

                    Text(
                        text = item.url,
                        style = MaterialTheme.typography.bodySmall,
                        color = OnSurfaceVariantDark,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis
                    )
                }
            }
        }
        HorizontalDivider(color = DividerDark, thickness = 1.dp)
    }
}

@Composable
fun CompletedDownloadRow(
    item: DownloadItem,
    onDelete: (Long) -> Unit,
    modifier: Modifier = Modifier
) {
    val context = LocalContext.current
    var showMenu by remember { mutableStateOf(false) }
    val category = classifyDownloadCategory(item.fileName)

    Column(
        modifier = modifier
            .fillMaxWidth()
            .background(BackgroundDark)
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 16.dp, vertical = 12.dp),
            verticalAlignment = Alignment.CenterVertically
        ) {
            FileTypeThumbnail(category = category.toLinkCategory())
            Spacer(modifier = Modifier.width(12.dp))

            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = item.fileName,
                    style = MaterialTheme.typography.titleSmall.copy(fontWeight = FontWeight.SemiBold),
                    color = OnSurfaceDark,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis
                )
                Spacer(modifier = Modifier.height(2.dp))
                Text(
                    text = "${item.formattedTotal} • ${formatCompletedTime(item.completedAt ?: item.createdAt)}",
                    style = MaterialTheme.typography.bodySmall,
                    color = OnSurfaceVariantDark,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis
                )
            }

            Box {
                IconButton(
                    onClick = { showMenu = true },
                    modifier = Modifier.size(32.dp)
                ) {
                    Icon(
                        imageVector = Icons.Default.MoreVert,
                        contentDescription = "More actions",
                        tint = OnSurfaceVariantDark,
                        modifier = Modifier.size(18.dp)
                    )
                }
                DropdownMenu(
                    expanded = showMenu,
                    onDismissRequest = { showMenu = false }
                ) {
                    DropdownMenuItem(
                        text = { Text("Copy URL", color = OnSurfaceDark) },
                        leadingIcon = { Icon(Icons.Default.ContentCopy, contentDescription = null, tint = OnSurfaceVariantDark) },
                        onClick = {
                            showMenu = false
                            copyUrlToClipboard(context, item.url)
                        }
                    )
                    DropdownMenuItem(
                        text = { Text("Delete", color = SpeedRed) },
                        leadingIcon = { Icon(Icons.Default.Delete, contentDescription = null, tint = SpeedRed) },
                        onClick = {
                            showMenu = false
                            onDelete(item.id)
                        }
                    )
                }
            }
        }
        HorizontalDivider(color = DividerDark, thickness = 1.dp)
    }
}

private fun copyUrlToClipboard(context: Context, url: String) {
    val clipboard = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
    clipboard?.setPrimaryClip(ClipData.newPlainText("Download URL", url))
    Toast.makeText(context, "URL copied", Toast.LENGTH_SHORT).show()
}

@Composable
fun FileTypeThumbnail(
    category: LinkCategory,
    modifier: Modifier = Modifier
) {
    val (icon, bgTint, iconTint) = when (category) {
        LinkCategory.VIDEO -> Triple(Icons.Default.VideoFile, Color(0xFF2B2142), Color(0xFFB794F4))
        LinkCategory.AUDIO -> Triple(Icons.Default.AudioFile, Color(0xFF3A1F2D), Color(0xFFF687B3))
        LinkCategory.IMAGE -> Triple(Icons.Default.Image, Color(0xFF1A3429), Color(0xFF68D391))
        LinkCategory.ARCHIVE -> Triple(Icons.Default.FolderZip, Color(0xFF3B2A1A), Color(0xFFF6AD55))
        LinkCategory.DOCUMENT -> Triple(Icons.Default.Description, Color(0xFF1A2B42), Color(0xFF63B3ED))
        LinkCategory.EXECUTABLE -> Triple(Icons.Default.Android, Color(0xFF13333B), PrimaryDark)
        else -> Triple(
            Icons.AutoMirrored.Filled.InsertDriveFile,
            Color(0xFF1F2631),
            OnSurfaceVariantDark
        )
    }

    Surface(
        shape = RoundedCornerShape(10.dp),
        color = bgTint,
        modifier = modifier.size(40.dp)
    ) {
        Box(contentAlignment = Alignment.Center) {
            Icon(
                imageVector = icon,
                contentDescription = category.displayName,
                tint = iconTint,
                modifier = Modifier.size(22.dp)
            )
        }
    }
}

private fun formatCompletedTime(timestampMs: Long): String {
    if (timestampMs <= 0L) return "Completed"
    val now = Calendar.getInstance()
    val then = Calendar.getInstance().apply { timeInMillis = timestampMs }
    val sameDay = now.get(Calendar.YEAR) == then.get(Calendar.YEAR) &&
        now.get(Calendar.DAY_OF_YEAR) == then.get(Calendar.DAY_OF_YEAR)
    val pattern = if (sameDay) "HH:mm" else "MMM d, HH:mm"
    return SimpleDateFormat(pattern, Locale.getDefault()).format(Date(timestampMs))
}
