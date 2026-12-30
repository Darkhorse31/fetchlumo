package com.jyroxa.app.ui.screens

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.CloudDownload
import androidx.compose.material.icons.filled.Link
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.NavigationBarItemDefaults
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.jyroxa.app.JyroxaApp
import com.jyroxa.app.capture.IncomingCaptureState
import com.jyroxa.app.ui.theme.BackgroundDark
import com.jyroxa.app.ui.theme.DividerDark
import com.jyroxa.app.ui.theme.OnSurfaceVariantDark
import com.jyroxa.app.ui.theme.PrimaryDark

enum class ScreenTab(val title: String, val icon: androidx.compose.ui.graphics.vector.ImageVector) {
    DOWNLOADS("Downloads", Icons.Default.CloudDownload),
    ADD("Add", Icons.Default.Add),
    LINK_GRABBER("LinkGrabber", Icons.Default.Link),
    SETTINGS("Settings", Icons.Default.Settings)
}

@Composable
fun MainNavigation(
    app: JyroxaApp,
    clipboardDetectedUrl: String?,
    incomingCapture: IncomingCaptureState,
    onDismissClipboard: () -> Unit,
    onDownloadClipboard: (String) -> Unit,
    onCaptureMessageShown: () -> Unit,
    modifier: Modifier = Modifier
) {
    var currentTab by remember {
        mutableStateOf(
            when {
                incomingCapture.grabberText != null -> ScreenTab.LINK_GRABBER
                incomingCapture.prefillUrl != null -> ScreenTab.ADD
                incomingCapture.navigateToDownloads -> ScreenTab.DOWNLOADS
                else -> ScreenTab.DOWNLOADS
            }
        )
    }

    var passedUrlToAdd by remember { mutableStateOf(incomingCapture.prefillUrl) }
    var passedTextToGrabber by remember { mutableStateOf(incomingCapture.grabberText) }
    val settings by app.settings.collectAsState()

    LaunchedEffect(incomingCapture.token) {
        if (incomingCapture.token == 0L) return@LaunchedEffect
        when {
            incomingCapture.navigateToDownloads -> currentTab = ScreenTab.DOWNLOADS
            incomingCapture.grabberText != null -> {
                passedTextToGrabber = incomingCapture.grabberText
                currentTab = ScreenTab.LINK_GRABBER
            }
            incomingCapture.prefillUrl != null -> {
                passedUrlToAdd = incomingCapture.prefillUrl
                currentTab = ScreenTab.ADD
            }
        }
    }

    Scaffold(
        modifier = modifier.fillMaxSize(),
        containerColor = BackgroundDark,
        bottomBar = {
            Column(modifier = Modifier.fillMaxWidth()) {
                HorizontalDivider(color = DividerDark, thickness = 1.dp)
                NavigationBar(
                    containerColor = BackgroundDark,
                    tonalElevation = 0.dp
                ) {
                    ScreenTab.values().forEach { tab ->
                        val selected = currentTab == tab
                        NavigationBarItem(
                            selected = selected,
                            onClick = { currentTab = tab },
                            icon = {
                                Column(horizontalAlignment = Alignment.CenterHorizontally) {
                                    Icon(tab.icon, contentDescription = tab.title)
                                    if (selected) {
                                        Box(
                                            modifier = Modifier
                                                .padding(top = 3.dp)
                                                .width(20.dp)
                                                .height(2.dp)
                                                .background(PrimaryDark, RoundedCornerShape(1.dp))
                                        )
                                    }
                                }
                            },
                            label = {
                                Text(
                                    text = tab.title,
                                    style = MaterialTheme.typography.labelSmall,
                                    fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium
                                )
                            },
                            colors = NavigationBarItemDefaults.colors(
                                selectedIconColor = PrimaryDark,
                                selectedTextColor = PrimaryDark,
                                unselectedIconColor = OnSurfaceVariantDark,
                                unselectedTextColor = OnSurfaceVariantDark,
                                indicatorColor = Color.Transparent
                            )
                        )
                    }
                }
            }
        }
    ) { innerPadding ->
        Box(
            modifier = Modifier
                .fillMaxSize()
                .padding(innerPadding)
                .consumeWindowInsets(innerPadding)
        ) {
            when (currentTab) {
                ScreenTab.DOWNLOADS -> {
                    DownloadsScreen(
                        downloadRepository = app.downloadRepository
                    )
                }
                ScreenTab.ADD -> {
                    AddDownloadScreen(
                        downloadRepository = app.downloadRepository,
                        initialUrl = passedUrlToAdd,
                        defaultDirectory = settings.downloadDirectory,
                        onDownloadStarted = {
                            passedUrlToAdd = null
                            currentTab = ScreenTab.DOWNLOADS
                        }
                    )
                }
                ScreenTab.LINK_GRABBER -> {
                    LinkGrabberScreen(
                        linkProbeRepository = app.linkProbeRepository,
                        downloadRepository = app.downloadRepository,
                        initialSharedText = passedTextToGrabber,
                        defaultDownloadDirectory = settings.downloadDirectory,
                        onBatchAdded = {
                            passedTextToGrabber = null
                            currentTab = ScreenTab.DOWNLOADS
                        }
                    )
                }
                ScreenTab.SETTINGS -> {
                    SettingsScreen(app = app)
                }
            }

            // Clipboard detected banner at top
            AnimatedVisibility(
                visible = clipboardDetectedUrl != null,
                enter = slideInVertically(initialOffsetY = { -it }),
                exit = slideOutVertically(targetOffsetY = { -it }),
                modifier = Modifier.align(Alignment.TopCenter)
            ) {
                if (clipboardDetectedUrl != null) {
                    Surface(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(12.dp),
                        shape = RoundedCornerShape(12.dp),
                        color = MaterialTheme.colorScheme.primaryContainer,
                        shadowElevation = 6.dp
                    ) {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(horizontal = 16.dp, vertical = 10.dp),
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            Column(modifier = Modifier.weight(1f)) {
                                Text(
                                    text = "Copied link detected",
                                    style = MaterialTheme.typography.titleMedium.copy(fontWeight = FontWeight.Bold),
                                    color = MaterialTheme.colorScheme.onPrimaryContainer
                                )
                                Text(
                                    text = clipboardDetectedUrl,
                                    style = MaterialTheme.typography.bodyMedium,
                                    color = MaterialTheme.colorScheme.onPrimaryContainer.copy(alpha = 0.8f),
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis
                                )
                            }

                            Row {
                                TextButton(onClick = onDismissClipboard) {
                                    Text("Dismiss")
                                }
                                Button(
                                    onClick = { onDownloadClipboard(clipboardDetectedUrl) }
                                ) {
                                    Text("Download")
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    val captureMessage = incomingCapture.message
    if (!captureMessage.isNullOrBlank()) {
        AlertDialog(
            onDismissRequest = onCaptureMessageShown,
            confirmButton = {
                TextButton(onClick = onCaptureMessageShown) {
                    Text("OK")
                }
            },
            title = { Text("Link capture") },
            text = { Text(captureMessage) }
        )
    }
}
