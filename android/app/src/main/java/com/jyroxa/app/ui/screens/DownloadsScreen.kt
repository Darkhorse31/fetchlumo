package com.jyroxa.app.ui.screens

import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.DownloadDone
import androidx.compose.material.icons.filled.PauseCircle
import androidx.compose.material.icons.filled.PlayCircle
import androidx.compose.material.icons.filled.Speed
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.jyroxa.app.R
import com.jyroxa.app.data.model.DownloadCategory
import com.jyroxa.app.data.model.DownloadItem
import com.jyroxa.app.data.model.DownloadState
import com.jyroxa.app.data.model.classifyDownloadCategory
import com.jyroxa.app.data.model.emptyDownloadsMessage
import com.jyroxa.app.data.model.filterDownloads
import com.jyroxa.app.data.repository.DownloadRepository
import com.jyroxa.app.service.DownloadService
import com.jyroxa.app.ui.components.DownloadCard
import com.jyroxa.app.ui.theme.SpeedCyan

enum class DownloadFilterTab(val label: String) {
    ALL("All"),
    DOWNLOADING("Active"),
    COMPLETED("Completed"),
    PAUSED("Paused");

    fun matches(item: DownloadItem): Boolean = when (this) {
        ALL -> true
        DOWNLOADING -> item.state.isRunning
        COMPLETED -> item.state == DownloadState.COMPLETED
        PAUSED -> item.state == DownloadState.PAUSED
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun DownloadsScreen(
    downloadRepository: DownloadRepository,
    modifier: Modifier = Modifier
) {
    val downloads by downloadRepository.downloads.collectAsState()
    val totalSpeed by downloadRepository.totalSpeedBps.collectAsState()
    val activeCount by downloadRepository.runningDownloadsCount.collectAsState()

    var selectedTab by remember { mutableStateOf(DownloadFilterTab.ALL) }
    var selectedCategory by remember { mutableStateOf(DownloadCategory.ALL) }
    val context = LocalContext.current

    val statusFiltered = remember(downloads, selectedTab) {
        downloads.filter { selectedTab.matches(it) }
    }
    val filteredDownloads = remember(downloads, selectedTab, selectedCategory) {
        filterDownloads(
            items = downloads,
            category = selectedCategory,
            matchesStatus = { selectedTab.matches(it) }
        )
    }

    Scaffold(
        modifier = modifier.fillMaxSize(),
        topBar = {
            TopAppBar(
                title = {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        Text(
                            text = stringResource(R.string.app_name),
                            style = MaterialTheme.typography.titleLarge.copy(fontWeight = FontWeight.Bold)
                        )

                        if (activeCount > 0) {
                            Surface(
                                shape = MaterialTheme.shapes.small,
                                color = MaterialTheme.colorScheme.primaryContainer,
                                modifier = Modifier.padding(start = 4.dp)
                            ) {
                                Row(
                                    modifier = Modifier.padding(horizontal = 8.dp, vertical = 2.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(4.dp)
                                ) {
                                    Icon(
                                        Icons.Default.Speed,
                                        contentDescription = null,
                                        tint = SpeedCyan,
                                        modifier = Modifier.size(16.dp)
                                    )
                                    Text(
                                        text = DownloadItem.formatBytesSpeed(totalSpeed),
                                        style = MaterialTheme.typography.labelSmall,
                                        color = MaterialTheme.colorScheme.onPrimaryContainer,
                                        fontWeight = FontWeight.Bold
                                    )
                                }
                            }
                        }
                    }
                },
                actions = {
                    if (activeCount > 0 || downloads.any { it.interrupted }) {
                        IconButton(onClick = { downloadRepository.pauseAll() }) {
                            Icon(Icons.Default.PauseCircle, contentDescription = "Pause All")
                        }
                    }
                    if (downloads.any { it.state == DownloadState.PAUSED }) {
                        IconButton(onClick = {
                            downloadRepository.resumeAll()
                            DownloadService.start(context)
                        }) {
                            Icon(Icons.Default.PlayCircle, contentDescription = "Resume All")
                        }
                    }
                },
                colors = TopAppBarDefaults.topAppBarColors(
                    containerColor = MaterialTheme.colorScheme.background
                )
            )
        }
    ) { innerPadding ->
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(innerPadding)
        ) {
            // Status filter chips
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .horizontalScroll(rememberScrollState())
                    .padding(horizontal = 16.dp, vertical = 4.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                DownloadFilterTab.values().forEach { tab ->
                    val count = when (tab) {
                        DownloadFilterTab.ALL -> downloads.size
                        DownloadFilterTab.DOWNLOADING -> downloads.count { it.state.isRunning }
                        DownloadFilterTab.COMPLETED -> downloads.count { it.state == DownloadState.COMPLETED }
                        DownloadFilterTab.PAUSED -> downloads.count { it.state == DownloadState.PAUSED }
                    }

                    FilterChip(
                        selected = selectedTab == tab,
                        onClick = { selectedTab = tab },
                        label = { Text("${tab.label} ($count)") }
                    )
                }
            }

            // Category filter chips
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .horizontalScroll(rememberScrollState())
                    .padding(horizontal = 16.dp, vertical = 4.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                DownloadCategory.values().forEach { category ->
                    val count = if (category == DownloadCategory.ALL) {
                        statusFiltered.size
                    } else {
                        statusFiltered.count {
                            classifyDownloadCategory(it.fileName) == category
                        }
                    }

                    FilterChip(
                        selected = selectedCategory == category,
                        onClick = { selectedCategory = category },
                        label = { Text("${category.label} ($count)") }
                    )
                }
            }

            Spacer(modifier = Modifier.height(4.dp))

            if (filteredDownloads.isEmpty()) {
                EmptyDownloadsPlaceholder(
                    tab = selectedTab,
                    category = selectedCategory
                )
            } else {
                LazyColumn(
                    modifier = Modifier.fillMaxSize(),
                    contentPadding = PaddingValues(16.dp),
                    verticalArrangement = Arrangement.spacedBy(12.dp)
                ) {
                    items(
                        items = filteredDownloads,
                        key = { it.id }
                    ) { item ->
                        DownloadCard(
                            item = item,
                            onPause = { downloadRepository.pauseDownload(it) },
                            onResume = {
                                downloadRepository.resumeDownload(it)
                                DownloadService.start(context)
                            },
                            onCancel = { downloadRepository.cancelDownload(it) },
                            onRetry = {
                                downloadRepository.retryDownload(it)
                                DownloadService.start(context)
                            }
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun EmptyDownloadsPlaceholder(
    tab: DownloadFilterTab,
    category: DownloadCategory
) {
    Box(
        modifier = Modifier
            .fillMaxSize()
            .padding(32.dp),
        contentAlignment = Alignment.Center
    ) {
        Column(
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            Icon(
                imageVector = Icons.Default.DownloadDone,
                contentDescription = null,
                tint = MaterialTheme.colorScheme.outline.copy(alpha = 0.5f),
                modifier = Modifier.size(64.dp)
            )
            Text(
                text = emptyDownloadsMessage(
                    statusLabel = tab.label,
                    category = category,
                    statusIsAll = tab == DownloadFilterTab.ALL
                ),
                style = MaterialTheme.typography.titleMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant
            )
            Text(
                text = "Add a URL or share links into ${stringResource(R.string.app_name)}",
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.outline
            )
        }
    }
}
