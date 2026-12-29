package com.jyroxa.app.ui.screens

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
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
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Sort
import androidx.compose.material.icons.filled.ArrowDownward
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.DownloadDone
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.PauseCircle
import androidx.compose.material.icons.filled.PlayCircle
import androidx.compose.material.icons.filled.Search
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.InputChip
import androidx.compose.material3.InputChipDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CheckboxDefaults
import androidx.compose.material3.TextButton
import androidx.compose.runtime.rememberCoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import com.jyroxa.app.ui.theme.SpeedRed
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.jyroxa.app.R
import com.jyroxa.app.data.model.DownloadCategory
import com.jyroxa.app.data.model.DownloadItem
import com.jyroxa.app.data.model.DownloadState
import com.jyroxa.app.data.model.emptyDownloadsMessage
import com.jyroxa.app.data.model.filterDownloads
import com.jyroxa.app.data.repository.DownloadRepository
import com.jyroxa.app.service.DownloadService
import com.jyroxa.app.ui.components.CompletedDownloadRow
import com.jyroxa.app.ui.components.DownloadCard
import com.jyroxa.app.ui.theme.BackgroundDark
import com.jyroxa.app.ui.theme.DividerDark
import com.jyroxa.app.ui.theme.OnSurfaceDark
import com.jyroxa.app.ui.theme.OnSurfaceVariantDark
import com.jyroxa.app.ui.theme.PrimaryDark
import com.jyroxa.app.ui.theme.SurfaceDark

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

enum class DownloadSortOrder(val label: String) {
    DATE_DESC("Newest first"),
    NAME_ASC("Name (A–Z)"),
    SIZE_DESC("Size (largest)"),
    PROGRESS_DESC("Progress")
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
    var sortOrder by remember { mutableStateOf(DownloadSortOrder.DATE_DESC) }
    var showSearch by remember { mutableStateOf(false) }
    var searchQuery by remember { mutableStateOf("") }
    var showOverflowMenu by remember { mutableStateOf(false) }
    var showSortMenu by remember { mutableStateOf(false) }
    var deleteCandidate by remember { mutableStateOf<DownloadItem?>(null) }
    var deleteFileChecked by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val context = LocalContext.current

    deleteCandidate?.let { target ->
        AlertDialog(
            onDismissRequest = {
                deleteCandidate = null
                deleteFileChecked = false
            },
            containerColor = SurfaceDark,
            titleContentColor = OnSurfaceDark,
            textContentColor = OnSurfaceVariantDark,
            title = {
                Text(
                    text = "Delete download?",
                    style = MaterialTheme.typography.titleMedium.copy(fontWeight = FontWeight.SemiBold),
                    color = OnSurfaceDark
                )
            },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    Text(
                        text = target.fileName,
                        style = MaterialTheme.typography.bodyMedium,
                        color = OnSurfaceDark
                    )
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        modifier = Modifier.fillMaxWidth()
                    ) {
                        Checkbox(
                            checked = deleteFileChecked,
                            onCheckedChange = { deleteFileChecked = it },
                            colors = CheckboxDefaults.colors(
                                checkedColor = PrimaryDark,
                                uncheckedColor = OnSurfaceVariantDark,
                                checkmarkColor = BackgroundDark
                            )
                        )
                        Spacer(modifier = Modifier.width(4.dp))
                        Text(
                            text = "Also delete the file from storage",
                            style = MaterialTheme.typography.bodySmall,
                            color = OnSurfaceVariantDark
                        )
                    }
                }
            },
            confirmButton = {
                TextButton(
                    onClick = {
                        val removeFile = deleteFileChecked
                        deleteCandidate = null
                        deleteFileChecked = false
                        scope.launch(Dispatchers.IO) {
                            downloadRepository.deleteDownload(target.id, deleteFile = removeFile)
                        }
                    }
                ) {
                    Text("Delete", color = SpeedRed, fontWeight = FontWeight.SemiBold)
                }
            },
            dismissButton = {
                TextButton(
                    onClick = {
                        deleteCandidate = null
                        deleteFileChecked = false
                    }
                ) {
                    Text("Cancel", color = OnSurfaceVariantDark)
                }
            }
        )
    }

    val filteredDownloads = remember(downloads, selectedTab, selectedCategory, searchQuery, sortOrder) {
        val base = filterDownloads(
            items = downloads,
            category = selectedCategory,
            matchesStatus = { selectedTab.matches(it) }
        )
        val searched = if (searchQuery.isBlank()) {
            base
        } else {
            val q = searchQuery.trim().lowercase()
            base.filter { it.fileName.lowercase().contains(q) }
        }
        when (sortOrder) {
            DownloadSortOrder.DATE_DESC -> searched.sortedByDescending { it.createdAt }
            DownloadSortOrder.NAME_ASC -> searched.sortedBy { it.fileName.lowercase() }
            DownloadSortOrder.SIZE_DESC -> searched.sortedByDescending { it.totalBytes }
            DownloadSortOrder.PROGRESS_DESC -> searched.sortedByDescending { it.progressPercent }
        }
    }

    Scaffold(
        modifier = modifier.fillMaxSize(),
        containerColor = BackgroundDark,
        topBar = {
            TopAppBar(
                title = {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(10.dp)
                    ) {
                        Surface(
                            shape = RoundedCornerShape(10.dp),
                            color = SurfaceDark,
                            modifier = Modifier.size(34.dp)
                        ) {
                            Box(contentAlignment = Alignment.Center) {
                                Image(
                                    painter = painterResource(id = R.drawable.ic_launcher_foreground),
                                    contentDescription = stringResource(R.string.app_name),
                                    modifier = Modifier.size(26.dp)
                                )
                            }
                        }
                        Text(
                            text = stringResource(R.string.app_name),
                            style = MaterialTheme.typography.titleLarge.copy(fontWeight = FontWeight.SemiBold),
                            color = OnSurfaceDark
                        )
                    }
                },
                actions = {
                    IconButton(onClick = {
                        showSearch = !showSearch
                        if (!showSearch) searchQuery = ""
                    }) {
                        Icon(
                            imageVector = if (showSearch) Icons.Default.Close else Icons.Default.Search,
                            contentDescription = "Search downloads",
                            tint = OnSurfaceVariantDark
                        )
                    }
                    Box {
                        IconButton(onClick = { showOverflowMenu = true }) {
                            Icon(
                                imageVector = Icons.Default.MoreVert,
                                contentDescription = "More options",
                                tint = OnSurfaceVariantDark
                            )
                        }
                        DropdownMenu(
                            expanded = showOverflowMenu,
                            onDismissRequest = { showOverflowMenu = false }
                        ) {
                            if (activeCount > 0 || downloads.any { it.interrupted }) {
                                DropdownMenuItem(
                                    text = { Text("Pause All", color = OnSurfaceDark) },
                                    leadingIcon = { Icon(Icons.Default.PauseCircle, contentDescription = null, tint = PrimaryDark) },
                                    onClick = {
                                        showOverflowMenu = false
                                        downloadRepository.pauseAll()
                                    }
                                )
                            }
                            if (downloads.any { it.state == DownloadState.PAUSED }) {
                                DropdownMenuItem(
                                    text = { Text("Resume All", color = OnSurfaceDark) },
                                    leadingIcon = { Icon(Icons.Default.PlayCircle, contentDescription = null, tint = PrimaryDark) },
                                    onClick = {
                                        showOverflowMenu = false
                                        downloadRepository.resumeAll()
                                        DownloadService.start(context)
                                    }
                                )
                            }
                            HorizontalDivider(color = DividerDark)
                            DownloadCategory.values().forEach { category ->
                                DropdownMenuItem(
                                    text = { Text("Category: ${category.label}", color = OnSurfaceDark) },
                                    trailingIcon = {
                                        if (selectedCategory == category) {
                                            Icon(Icons.Default.Check, contentDescription = null, tint = PrimaryDark, modifier = Modifier.size(16.dp))
                                        }
                                    },
                                    onClick = {
                                        selectedCategory = category
                                        showOverflowMenu = false
                                    }
                                )
                            }
                        }
                    }
                },
                colors = TopAppBarDefaults.topAppBarColors(
                    containerColor = BackgroundDark
                )
            )
        }
    ) { innerPadding ->
        Column(
            modifier = Modifier
                .fillMaxSize()
                .background(BackgroundDark)
                .padding(innerPadding)
        ) {
            AnimatedVisibility(visible = showSearch) {
                OutlinedTextField(
                    value = searchQuery,
                    onValueChange = { searchQuery = it },
                    placeholder = { Text("Filter by filename...", color = OnSurfaceVariantDark) },
                    singleLine = true,
                    colors = OutlinedTextFieldDefaults.colors(
                        focusedBorderColor = PrimaryDark,
                        unfocusedBorderColor = DividerDark,
                        focusedTextColor = OnSurfaceDark,
                        unfocusedTextColor = OnSurfaceDark,
                        cursorColor = PrimaryDark,
                        focusedContainerColor = SurfaceDark,
                        unfocusedContainerColor = SurfaceDark
                    ),
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 16.dp, vertical = 6.dp)
                )
            }

            // Status tabs row with bright cyan underline
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 16.dp),
                horizontalArrangement = Arrangement.spacedBy(24.dp)
            ) {
                DownloadFilterTab.values().forEach { tab ->
                    val selected = selectedTab == tab
                    Column(
                        modifier = Modifier
                            .clickable { selectedTab = tab }
                            .padding(vertical = 10.dp),
                        horizontalAlignment = Alignment.CenterHorizontally
                    ) {
                        Text(
                            text = tab.label,
                            style = MaterialTheme.typography.titleSmall.copy(
                                fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium
                            ),
                            color = if (selected) OnSurfaceDark else OnSurfaceVariantDark
                        )
                        Spacer(modifier = Modifier.height(6.dp))
                        Box(
                            modifier = Modifier
                                .width(28.dp)
                                .height(2.5.dp)
                                .clip(RoundedCornerShape(2.dp))
                                .background(if (selected) PrimaryDark else Color.Transparent)
                        )
                    }
                }
            }
            HorizontalDivider(color = DividerDark, thickness = 1.dp)

            // Optional active category filter chip
            if (selectedCategory != DownloadCategory.ALL) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 16.dp, vertical = 6.dp),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    InputChip(
                        selected = true,
                        onClick = { selectedCategory = DownloadCategory.ALL },
                        label = { Text(selectedCategory.label, style = MaterialTheme.typography.labelMedium) },
                        trailingIcon = {
                            Icon(Icons.Default.Close, contentDescription = "Clear category", modifier = Modifier.size(16.dp))
                        },
                        colors = InputChipDefaults.inputChipColors(
                            selectedContainerColor = SurfaceDark,
                            selectedLabelColor = PrimaryDark,
                            selectedTrailingIconColor = PrimaryDark
                        )
                    )
                }
            }

            // Summary / speed strip beneath tabs
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 16.dp, vertical = 10.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceBetween
            ) {
                Text(
                    text = "$activeCount downloading",
                    style = MaterialTheme.typography.bodyMedium,
                    color = OnSurfaceVariantDark
                )

                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(10.dp)
                ) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(4.dp)
                    ) {
                        Icon(
                            imageVector = Icons.Default.ArrowDownward,
                            contentDescription = null,
                            tint = PrimaryDark,
                            modifier = Modifier.size(15.dp)
                        )
                        Text(
                            text = DownloadItem.formatBytesSpeed(totalSpeed),
                            style = MaterialTheme.typography.bodyMedium.copy(fontWeight = FontWeight.SemiBold),
                            color = OnSurfaceDark
                        )
                    }

                    Box {
                        IconButton(
                            onClick = { showSortMenu = true },
                            modifier = Modifier.size(28.dp)
                        ) {
                            Icon(
                                imageVector = Icons.AutoMirrored.Filled.Sort,
                                contentDescription = "Sort downloads",
                                tint = OnSurfaceVariantDark,
                                modifier = Modifier.size(18.dp)
                            )
                        }
                        DropdownMenu(
                            expanded = showSortMenu,
                            onDismissRequest = { showSortMenu = false }
                        ) {
                            DownloadSortOrder.values().forEach { order ->
                                DropdownMenuItem(
                                    text = { Text(order.label, color = OnSurfaceDark) },
                                    trailingIcon = {
                                        if (sortOrder == order) {
                                            Icon(Icons.Default.Check, contentDescription = null, tint = PrimaryDark, modifier = Modifier.size(16.dp))
                                        }
                                    },
                                    onClick = {
                                        sortOrder = order
                                        showSortMenu = false
                                    }
                                )
                            }
                        }
                    }
                }
            }
            HorizontalDivider(color = DividerDark, thickness = 1.dp)

            if (filteredDownloads.isEmpty()) {
                EmptyDownloadsPlaceholder(
                    tab = selectedTab,
                    category = selectedCategory
                )
            } else {
                val activeOrOther = remember(filteredDownloads, selectedTab) {
                    if (selectedTab == DownloadFilterTab.ALL) {
                        filteredDownloads.filter { it.state != DownloadState.COMPLETED }
                    } else if (selectedTab == DownloadFilterTab.COMPLETED) {
                        emptyList()
                    } else {
                        filteredDownloads
                    }
                }
                val completedItems = remember(filteredDownloads, selectedTab) {
                    if (selectedTab == DownloadFilterTab.ALL || selectedTab == DownloadFilterTab.COMPLETED) {
                        filteredDownloads.filter { it.state == DownloadState.COMPLETED }
                    } else {
                        emptyList()
                    }
                }

                LazyColumn(
                    modifier = Modifier.fillMaxSize(),
                    contentPadding = PaddingValues(bottom = 16.dp)
                ) {
                    items(
                        items = activeOrOther,
                        key = { "active_${it.id}" }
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
                            },
                            onDelete = { deleteCandidate = item }
                        )
                    }

                    if (completedItems.isNotEmpty()) {
                        if (selectedTab == DownloadFilterTab.ALL) {
                            item(key = "completed_header") {
                                Text(
                                    text = "Completed",
                                    style = MaterialTheme.typography.titleSmall.copy(fontWeight = FontWeight.SemiBold),
                                    color = OnSurfaceVariantDark,
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .padding(horizontal = 16.dp, vertical = 12.dp)
                                )
                                HorizontalDivider(color = DividerDark, thickness = 1.dp)
                            }
                        }

                        items(
                            items = completedItems,
                            key = { "completed_${it.id}" }
                        ) { item ->
                            CompletedDownloadRow(
                                item = item,
                                onDelete = { deleteCandidate = item }
                            )
                        }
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
                tint = OnSurfaceVariantDark.copy(alpha = 0.5f),
                modifier = Modifier.size(56.dp)
            )
            Text(
                text = emptyDownloadsMessage(
                    statusLabel = tab.label,
                    category = category,
                    statusIsAll = tab == DownloadFilterTab.ALL
                ),
                style = MaterialTheme.typography.titleMedium,
                color = OnSurfaceVariantDark
            )
            Text(
                text = "Add a URL or share links into ${stringResource(R.string.app_name)}",
                style = MaterialTheme.typography.bodyMedium,
                color = OnSurfaceVariantDark.copy(alpha = 0.7f)
            )
        }
    }
}
