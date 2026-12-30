package com.jyroxa.app

import android.Manifest
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.Surface
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.core.content.ContextCompat
import com.jyroxa.app.capture.CaptureDecisionKind
import com.jyroxa.app.capture.CaptureDecider
import com.jyroxa.app.capture.CaptureLinkKind
import com.jyroxa.app.capture.CaptureMessages
import com.jyroxa.app.capture.CapturedDownloadStarter
import com.jyroxa.app.capture.ClipboardCaptureFilter
import com.jyroxa.app.capture.IncomingCaptureState
import com.jyroxa.app.capture.IntentHandlePolicy
import com.jyroxa.app.capture.LinkCaptureParser
import com.jyroxa.app.capture.SeenLinkHashes
import com.jyroxa.app.capture.TorrentBytes
import com.jyroxa.app.capture.toCaptureSettings
import com.jyroxa.app.data.model.DarkThemeConfig
import com.jyroxa.app.ui.screens.MainNavigation
import com.jyroxa.app.ui.theme.JyroxaTheme
import java.io.File

class MainActivity : ComponentActivity() {

    private var incomingCapture by mutableStateOf(IncomingCaptureState())
    private var clipboardDetectedUrl by mutableStateOf<String?>(null)
    private var seenLinks = SeenLinkHashes()
    private var clipboardCheckedThisForeground = false
    private var captureToken = 0L

    private val seenLinksFile: File by lazy { File(filesDir, "clipboard_seen_hashes.txt") }
    private val torrentDir: File by lazy { File(filesDir, "captured-torrents") }

    // Public Downloads needs this runtime grant up to Android 10.
    private val storagePermissionLauncher =
        registerForActivityResult(ActivityResultContracts.RequestPermission()) { _ -> }

    private val notificationPermissionLauncher =
        registerForActivityResult(ActivityResultContracts.RequestPermission()) { _ ->
            // Handled
        }

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        loadSeenLinks()

        // Request POST_NOTIFICATIONS permission on Android 13+ (API 33+)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            if (ContextCompat.checkSelfPermission(this, Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) {
                notificationPermissionLauncher.launch(Manifest.permission.POST_NOTIFICATIONS)
            }
        }

        if (Build.VERSION.SDK_INT <= Build.VERSION_CODES.Q &&
            ContextCompat.checkSelfPermission(this, Manifest.permission.WRITE_EXTERNAL_STORAGE) != PackageManager.PERMISSION_GRANTED
        ) {
            storagePermissionLauncher.launch(Manifest.permission.WRITE_EXTERNAL_STORAGE)
        }

        val launchedFromHistory =
            (intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY) != 0
        if (IntentHandlePolicy.shouldProcess(intent.action, launchedFromHistory, savedInstanceState != null)) {
            handleIncomingIntent(intent)
        }

        val app = application as JyroxaApp

        setContent {
            val settings by app.settings.collectAsState()

            val isDark = when (settings.darkThemeConfig) {
                DarkThemeConfig.FOLLOW_SYSTEM -> isSystemInDarkTheme()
                DarkThemeConfig.LIGHT -> false
                DarkThemeConfig.DARK -> true
            }

            JyroxaTheme(
                darkTheme = isDark,
                dynamicColor = settings.dynamicColors
            ) {
                Surface(modifier = Modifier.fillMaxSize()) {
                    MainNavigation(
                        app = app,
                        clipboardDetectedUrl = clipboardDetectedUrl,
                        incomingCapture = incomingCapture,
                        onDismissClipboard = {
                            clipboardDetectedUrl = null
                        },
                        onDownloadClipboard = { url ->
                            handleClipboardDownload(url)
                        },
                        onCaptureMessageShown = {
                            incomingCapture = incomingCapture.copy(message = null)
                        }
                    )
                }
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        val launchedFromHistory =
            (intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY) != 0
        if (IntentHandlePolicy.shouldProcess(intent.action, launchedFromHistory, activityRestored = false)) {
            handleIncomingIntent(intent)
        }
    }

    override fun onResume() {
        super.onResume()
        if (hasWindowFocus()) {
            maybeCheckClipboard()
        }
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus) {
            maybeCheckClipboard()
        } else {
            clipboardCheckedThisForeground = false
        }
    }

    override fun onPause() {
        super.onPause()
        clipboardCheckedThisForeground = false
    }

    private fun handleIncomingIntent(intent: Intent?) {
        if (intent == null) return
        val app = application as JyroxaApp
        val settings = app.settings.value.toCaptureSettings()

        when (intent.action) {
            Intent.ACTION_SEND -> handleSendIntent(intent, settings)
            Intent.ACTION_VIEW -> handleViewIntent(intent, settings)
        }
    }

    private fun handleSendIntent(intent: Intent, settings: com.jyroxa.app.capture.CaptureSettingsView) {
        val mime = intent.type
        if (mime == "text/plain" || mime.isNullOrBlank()) {
            val text = intent.getStringExtra(Intent.EXTRA_TEXT)
            if (!text.isNullOrBlank()) {
                applyDecision(CaptureDecider.decideIntent(LinkCaptureParser.parseSharedText(text), settings, text), text)
                return
            }
        }

        val stream = extraStreamUri(intent)
        if (stream != null) {
            handleTorrentUri(stream, mime, settings)
        }
    }

    private fun handleViewIntent(intent: Intent, settings: com.jyroxa.app.capture.CaptureSettingsView) {
        val data = intent.data ?: return
        val mime = intent.type
        val parsed = LinkCaptureParser.parseUriString(data.toString(), mime)
        if (parsed.kind == CaptureLinkKind.TORRENT_URI) {
            handleTorrentUri(data, mime, settings)
            return
        }
        applyDecision(CaptureDecider.decideIntent(parsed, settings, data.toString()), data.toString())
    }

    private fun handleTorrentUri(
        uri: Uri,
        mimeType: String?,
        settings: com.jyroxa.app.capture.CaptureSettingsView
    ) {
        val parsed = LinkCaptureParser.parseUriString(uri.toString(), mimeType ?: "application/x-bittorrent")
        val decision = CaptureDecider.decideIntent(
            if (parsed.kind == CaptureLinkKind.TORRENT_URI) parsed
            else parsed.copy(kind = CaptureLinkKind.TORRENT_URI, value = uri.toString()),
            settings,
            uri.toString()
        )
        if (decision.kind == CaptureDecisionKind.TORRENT_UNAVAILABLE) {
            if (!copyAndValidateTorrent(uri)) {
                publishCapture(message = CaptureMessages.INVALID_TORRENT)
                return
            }
        }
        applyDecision(decision, uri.toString())
    }

    private fun applyDecision(decision: com.jyroxa.app.capture.CaptureDecision, originalText: String?) {
        when (decision.kind) {
            CaptureDecisionKind.IGNORE -> Unit
            CaptureDecisionKind.OPEN_LINK_GRABBER -> publishCapture(grabberText = decision.sharedText ?: originalText)
            CaptureDecisionKind.PREFILL_ADD -> publishCapture(prefillUrl = decision.url)
            CaptureDecisionKind.START_DOWNLOAD -> {
                val url = decision.url ?: return
                CapturedDownloadStarter.start(this, application as JyroxaApp, url)
                publishCapture(navigateToDownloads = true)
            }
            CaptureDecisionKind.CAPTURE_DISABLED,
            CaptureDecisionKind.SITE_EXCLUDED -> publishCapture(
                prefillUrl = decision.url?.takeIf { LinkCaptureParser.parseUriString(it).kind == CaptureLinkKind.HTTP },
                grabberText = originalText?.takeIf { it.contains('\n') },
                message = decision.message
            )
            CaptureDecisionKind.TORRENT_UNAVAILABLE,
            CaptureDecisionKind.REJECTED -> publishCapture(message = decision.message)
        }
    }

    private fun publishCapture(
        prefillUrl: String? = null,
        grabberText: String? = null,
        message: String? = null,
        navigateToDownloads: Boolean = false
    ) {
        captureToken += 1
        incomingCapture = IncomingCaptureState(
            token = captureToken,
            prefillUrl = prefillUrl,
            grabberText = grabberText,
            message = message,
            navigateToDownloads = navigateToDownloads
        )
    }

    private fun copyAndValidateTorrent(uri: Uri): Boolean {
        val scheme = uri.scheme?.lowercase() ?: return false
        if (scheme != "content" && scheme != "file") return false
        torrentDir.mkdirs()
        val dest = File(torrentDir, "incoming.torrent")
        val copied = try {
            contentResolver.openInputStream(uri)?.use { input ->
                TorrentBytes.copyLimited(input, dest, TorrentBytes.MAX_BYTES)
            } ?: false
        } catch (_: Exception) {
            dest.delete()
            false
        }
        if (!copied) return false
        val bytes = dest.readBytes()
        if (!TorrentBytes.looksLikeBencodedTorrent(bytes)) {
            dest.delete()
            return false
        }
        dest.delete()
        return true
    }

    private fun extraStreamUri(intent: Intent): Uri? {
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            intent.getParcelableExtra(Intent.EXTRA_STREAM, Uri::class.java)
        } else {
            @Suppress("DEPRECATION")
            intent.getParcelableExtra(Intent.EXTRA_STREAM)
        }
    }

    private fun maybeCheckClipboard() {
        if (clipboardCheckedThisForeground) return
        clipboardCheckedThisForeground = true
        checkClipboard()
    }

    private fun checkClipboard() {
        val app = application as JyroxaApp
        val captureSettings = app.settings.value.toCaptureSettings()
        if (!captureSettings.linkCaptureEnabled || !captureSettings.clipboardEnabled) return
        val text = try {
            clipboardCaptureText()
        } catch (_: SecurityException) {
            return
        } catch (_: Exception) {
            return
        }
        val filter = ClipboardCaptureFilter(seenLinks)
        val decision = filter.evaluate(text, captureSettings)
        when (decision.kind) {
            CaptureDecisionKind.PREFILL_ADD -> {
                val url = decision.url ?: return
                seenLinks.remember(url)
                persistSeenLinks()
                clipboardDetectedUrl = url
            }
            CaptureDecisionKind.TORRENT_UNAVAILABLE -> {
                val magnet = decision.url ?: return
                seenLinks.remember(magnet)
                persistSeenLinks()
                publishCapture(message = decision.message)
            }
            else -> Unit
        }
    }

    private fun clipboardCaptureText(): String? {
        val clipboard = getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager ?: return null
        val clip = clipboard.primaryClip ?: return null
        if (clip.itemCount <= 0) return null
        val item = clip.getItemAt(0)
        val itemText = item.text?.toString()
        if (!itemText.isNullOrBlank()) return itemText
        val uri = item.uri ?: return null
        val scheme = uri.scheme?.lowercase() ?: return null
        if (scheme != "http" && scheme != "https" && scheme != "magnet") return null
        return uri.toString()
    }

    private fun handleClipboardDownload(url: String) {
        clipboardDetectedUrl = null
        val app = application as JyroxaApp
        val settings = app.settings.value
        val parsed = LinkCaptureParser.parseUriString(url)
        if (!settings.linkCaptureEnabled) {
            publishCapture(prefillUrl = url, message = CaptureMessages.CAPTURE_DISABLED)
            return
        }
        if (LinkCaptureParser.isSiteExcluded(parsed.host, settings.siteExclusions)) {
            publishCapture(prefillUrl = url, message = CaptureMessages.SITE_EXCLUDED)
            return
        }
        if (settings.startCapturedLinksAutomatically && parsed.downloadCandidate) {
            CapturedDownloadStarter.start(this, app, url)
            publishCapture(navigateToDownloads = true)
        } else {
            publishCapture(prefillUrl = url)
        }
    }

    private fun loadSeenLinks() {
        seenLinks = try {
            if (seenLinksFile.exists()) SeenLinkHashes.decode(seenLinksFile.readText()) else SeenLinkHashes()
        } catch (_: Exception) {
            SeenLinkHashes()
        }
    }

    private fun persistSeenLinks() {
        try {
            seenLinksFile.writeText(seenLinks.encode())
        } catch (_: Exception) {
            // Persistence failure should not crash capture.
        }
    }
}
