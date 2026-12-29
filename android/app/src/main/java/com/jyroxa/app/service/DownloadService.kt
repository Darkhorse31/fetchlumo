package com.jyroxa.app.service

import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.net.Uri
import android.os.Build
import android.os.IBinder
import android.util.Log
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import com.jyroxa.app.MainActivity
import com.jyroxa.app.R
import com.jyroxa.app.JyroxaApp
import com.jyroxa.app.data.model.AppSettings
import com.jyroxa.app.data.model.DownloadItem
import com.jyroxa.app.data.model.DownloadState
import com.jyroxa.app.util.BatteryBlockReason
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.launch

/** True when every transfer seen running since the service was last idle ended as completed. */
internal fun batchCompletedSuccessfully(batch: Set<Long>, downloads: List<DownloadItem>): Boolean {
    if (batch.isEmpty()) return false
    val states = downloads.associate { it.id to it.state }
    return batch.all { states[it] == DownloadState.COMPLETED }
}

private val URL_REGEX = Regex("""https?://\S+""", RegexOption.IGNORE_CASE)
private val CREDENTIAL_REGEX = Regex("""[A-Za-z0-9._%+-]+:[^@\s]+@""")

internal fun sanitizeErrorMessage(raw: String?, fallback: String): String {
    if (raw.isNullOrBlank()) return fallback
    val cleaned = raw
        .replace(URL_REGEX, "[url]")
        .replace(CREDENTIAL_REGEX, "")
        .trim()
    if (cleaned.isBlank()) return fallback
    return if (cleaned.length > 120) cleaned.take(117) + "..." else cleaned
}

internal fun resultNotificationTag(downloadId: Long): String =
    "download_result_$downloadId"

internal fun retryIntentUriString(downloadId: Long): String =
    "jyroxa://download/$downloadId"

internal fun findNewTerminalDownloads(
    notifiedStates: MutableMap<Long, DownloadState>,
    downloads: List<DownloadItem>
): Pair<List<DownloadItem>, List<Long>> {
    val currentIds = downloads.mapTo(HashSet()) { it.id }
    val removedIds = notifiedStates.keys.filter { it !in currentIds }
    removedIds.forEach { notifiedStates.remove(it) }

    val newlyTerminal = mutableListOf<DownloadItem>()
    for (item in downloads) {
        when (item.state) {
            DownloadState.COMPLETED, DownloadState.FAILED -> {
                if (notifiedStates[item.id] != item.state) {
                    notifiedStates[item.id] = item.state
                    newlyTerminal.add(item)
                }
            }
            else -> {
                notifiedStates.remove(item.id)
            }
        }
    }
    return newlyTerminal to removedIds
}

internal enum class NotificationAction(val action: String, val icon: Int, val label: Int) {
    PAUSE_ALL(DownloadService.ACTION_PAUSE_ALL, R.drawable.ic_pause, R.string.notification_action_pause),
    RESUME_ALL(DownloadService.ACTION_RESUME_ALL, R.drawable.ic_play, R.string.notification_action_resume)
}

/** Buttons offered while transfers run, or while they wait for Wi-Fi. Neither cancels anything. */
internal fun notificationActions(waitingForWifi: Boolean): List<NotificationAction> =
    if (waitingForWifi) {
        listOf(NotificationAction.RESUME_ALL, NotificationAction.PAUSE_ALL)
    } else {
        listOf(NotificationAction.PAUSE_ALL)
    }

/**
 * Foreground service of type "dataSync" running downloads reliably in the background
 * with ongoing rich notifications displaying real-time progress, speed, ETA, and quick
 * Pause All and Resume All PendingIntent action controls.
 */
class DownloadService : Service() {

    private val serviceScope = CoroutineScope(Dispatchers.Main + Job())
    private lateinit var notificationManager: NotificationManager
    private val activeBatch = mutableSetOf<Long>()
    private val notifiedTerminalStates = mutableMapOf<Long, DownloadState>()

    companion object {
        private const val TAG = "DownloadService"
        const val CHANNEL_ID = "jyroxa_downloads_channel"
        const val RESULTS_CHANNEL_ID = "jyroxa_download_results_channel"
        const val NOTIFICATION_ID = 1001
        const val RESULT_NOTIFICATION_ID = 2000
        const val RESULT_SUMMARY_NOTIFICATION_ID = 2001
        internal const val MAX_INDIVIDUAL_RESULT_NOTIFICATIONS = 10
        private const val NOTIFICATION_ACCENT_COLOR = 0xFF00D8F5.toInt()

        const val ACTION_START = "com.jyroxa.app.action.START_SERVICE"
        const val ACTION_PAUSE_ALL = "com.jyroxa.app.action.PAUSE_ALL"
        const val ACTION_RESUME_ALL = "com.jyroxa.app.action.RESUME_ALL"
        const val ACTION_RETRY_DOWNLOAD = "com.jyroxa.app.action.RETRY_DOWNLOAD"
        const val EXTRA_DOWNLOAD_ID = "extra_download_id"

        fun cancelResultNotification(context: Context, downloadId: Long) {
            val manager = context.getSystemService(Context.NOTIFICATION_SERVICE) as? NotificationManager
            manager?.cancel(resultNotificationTag(downloadId), RESULT_NOTIFICATION_ID)
        }

        fun start(context: Context) {
            val intent = Intent(context, DownloadService::class.java).apply {
                action = ACTION_START
            }
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                context.startForegroundService(intent)
            } else {
                context.startService(intent)
            }
        }
    }

    override fun onCreate() {
        super.onCreate()
        notificationManager = getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        createNotificationChannel()
        val repo = (application as JyroxaApp).downloadRepository
        repo.downloads.value.forEach { item ->
            if (item.state == DownloadState.COMPLETED || item.state == DownloadState.FAILED) {
                notifiedTerminalStates[item.id] = item.state
            }
        }
        startForegroundInternal(buildInitialNotification())
        observeDownloads()
    }

    private fun createNotificationChannel() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val channel = NotificationChannel(
                CHANNEL_ID,
                getString(R.string.notification_channel_name),
                NotificationManager.IMPORTANCE_LOW
            ).apply {
                description = getString(R.string.notification_channel_desc)
                setShowBadge(false)
            }
            val resultsChannel = NotificationChannel(
                RESULTS_CHANNEL_ID,
                getString(R.string.notification_results_channel_name),
                NotificationManager.IMPORTANCE_DEFAULT
            ).apply {
                description = getString(R.string.notification_results_channel_desc)
                setShowBadge(true)
            }
            notificationManager.createNotificationChannels(listOf(channel, resultsChannel))
        }
    }

    private fun startForegroundInternal(notification: Notification): Boolean {
        return try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                startForeground(
                    NOTIFICATION_ID,
                    notification,
                    ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC
                )
            } else {
                startForeground(NOTIFICATION_ID, notification)
            }
            true
        } catch (e: IllegalStateException) {
            // Android 12+ can refuse a promotion from the background; do not crash on it.
            Log.w(TAG, "Could not enter the foreground", e)
            false
        }
    }

    private fun buildInitialNotification(): Notification {
        return NotificationCompat.Builder(this, CHANNEL_ID)
            .setContentTitle(getString(R.string.app_name))
            .setContentText(getString(R.string.notification_service_ready))
            .setSmallIcon(R.drawable.ic_notification)
            .setColor(NOTIFICATION_ACCENT_COLOR)
            .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setContentIntent(createContentIntent())
            .build()
    }

    private fun observeDownloads() {
        val app = application as JyroxaApp
        serviceScope.launch {
            combine(app.downloadRepository.downloads, app.settings) { downloads, settings ->
                downloads to settings
            }.collect { (downloads, settings) ->
                render(downloads, settings)
            }
        }
    }

    private fun render(downloads: List<DownloadItem>, settings: AppSettings) {
        val app = application as JyroxaApp
        val privacyMode = settings.notificationPrivacyMode

        val (newlyTerminal, removedIds) = findNewTerminalDownloads(notifiedTerminalStates, downloads)
        removedIds.forEach { cancelIndividualResultNotification(it) }
        downloads.filter { it.state == DownloadState.CANCELLED }.forEach {
            cancelIndividualResultNotification(it.id)
        }

        val eligibleNewlyTerminal = newlyTerminal.filter { item ->
            (item.state == DownloadState.COMPLETED && settings.notifyOnCompletion) ||
                (item.state == DownloadState.FAILED && settings.notifyOnFailure)
        }
        if (eligibleNewlyTerminal.size > MAX_INDIVIDUAL_RESULT_NOTIFICATIONS) {
            postBatchSummaryNotification(eligibleNewlyTerminal, privacyMode)
        } else {
            val activeIds = ResultNotificationHelper.activeResultNotificationIds(notificationManager).toMutableList()
            eligibleNewlyTerminal.forEach { item ->
                val evictedIds = evictableResultNotificationIds(activeIds, item.id, MAX_INDIVIDUAL_RESULT_NOTIFICATIONS)
                evictedIds.forEach { evictedId ->
                    notificationManager.cancel(resultNotificationTag(evictedId), RESULT_NOTIFICATION_ID)
                    activeIds.remove(evictedId)
                }
                val posted = ResultNotificationHelper.postResultNotification(
                    context = this,
                    notificationManager = notificationManager,
                    item = item,
                    notifyOnCompletion = settings.notifyOnCompletion,
                    notifyOnFailure = settings.notifyOnFailure,
                    privacyMode = privacyMode,
                    onlyAlertOnce = false
                )
                if (posted) {
                    activeIds.remove(item.id)
                    activeIds.add(item.id)
                }
            }
        }

        val activeDownloads = downloads.filter { it.state.isRunning }
        val isWifiOnlyActive = settings.wifiOnly && app.networkMonitor.checkIsUnmetered().not()
        val hasInterrupted = downloads.any { it.state == DownloadState.PAUSED && it.interrupted }
        val waitingMessageRes = if (hasInterrupted) {
            when {
                isWifiOnlyActive -> R.string.notification_paused_wifi_only
                else -> when (app.downloadRepository.currentBatteryBlockReason()) {
                    BatteryBlockReason.NOT_CHARGING -> R.string.notification_paused_charging_only
                    BatteryBlockReason.LOW_BATTERY -> R.string.notification_paused_low_battery
                    BatteryBlockReason.NONE -> null
                }
            }
        } else {
            null
        }

        if (activeDownloads.isEmpty()) {
            if (waitingMessageRes != null) {
                val waitingNotification = NotificationCompat.Builder(this, CHANNEL_ID)
                    .setContentTitle(getString(R.string.app_name))
                    .setContentText(getString(waitingMessageRes))
                    .setSmallIcon(R.drawable.ic_notification)
                    .setColor(NOTIFICATION_ACCENT_COLOR)
                    .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
                    .setOngoing(true)
                    .setOnlyAlertOnce(true)
                    .setContentIntent(createContentIntent())
                    .addActions(notificationActions(waitingForWifi = true))
                    .build()
                startForegroundInternal(waitingNotification)
                return
            }

            activeBatch.clear()
            stopForeground(STOP_FOREGROUND_REMOVE)
            return
        }

        activeBatch.addAll(activeDownloads.map { it.id })

        val totalSpeed = activeDownloads.sumOf { it.speedBps }
        val totalBytes = activeDownloads.sumOf { it.totalBytes }
        val downloadedBytes = activeDownloads.sumOf { it.downloadedBytes }
        val overallProgress = if (totalBytes > 0) {
            ((downloadedBytes.toDouble() / totalBytes) * 100).toInt().coerceIn(0, 100)
        } else 0

        val title: String
        val text: String

        if (activeDownloads.size == 1) {
            val single = activeDownloads.first()
            title = if (privacyMode) getString(R.string.notification_privacy_active_title) else single.fileName
            text = "$overallProgress% • ${single.formattedSpeedAndAvg} • ${single.formattedEta}"
        } else {
            title = resources.getQuantityString(
                R.plurals.active_downloads_count,
                activeDownloads.size,
                activeDownloads.size
            )
            val activeEtas = activeDownloads.mapNotNull { it.etaSeconds }.filter { it > 0 }
            val maxEta = activeEtas.maxOrNull()
            val etaFormatted = if (maxEta != null) {
                if (maxEta < 60) "${maxEta}s left"
                else if (maxEta < 3600) "${maxEta / 60}m ${maxEta % 60}s left"
                else "${maxEta / 3600}h ${(maxEta % 3600) / 60}m left"
            } else "--:--"

            text = "$overallProgress% • ${DownloadItem.formatBytesSpeed(totalSpeed)} • $etaFormatted"
        }

        val notificationBuilder = NotificationCompat.Builder(this, CHANNEL_ID)
            .setContentTitle(title)
            .setContentText(text)
            .setSmallIcon(R.drawable.ic_notification)
            .setColor(NOTIFICATION_ACCENT_COLOR)
            .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setProgress(100, overallProgress, totalBytes <= 0)
            .setContentIntent(createContentIntent())
            .addActions(notificationActions(waitingForWifi = false))

        if (activeDownloads.size > 1) {
            val inboxStyle = NotificationCompat.InboxStyle().setBigContentTitle(title)
            activeDownloads.take(5).forEachIndexed { index, item ->
                val pct = item.progressPercent.toInt().coerceIn(0, 100)
                val label = if (privacyMode) "Download #${index + 1}" else item.fileName
                inboxStyle.addLine("$label — $pct%")
            }
            if (activeDownloads.size > 5) {
                inboxStyle.setSummaryText("+${activeDownloads.size - 5} more")
            }
            notificationBuilder.setStyle(inboxStyle)
        }

        startForegroundInternal(notificationBuilder.build())
    }

    private fun cancelIndividualResultNotification(downloadId: Long) {
        notificationManager.cancel(resultNotificationTag(downloadId), RESULT_NOTIFICATION_ID)
    }

    private fun postBatchSummaryNotification(items: List<DownloadItem>, privacyMode: Boolean) {
        val completedCount = items.count { it.state == DownloadState.COMPLETED }
        val failedCount = items.count { it.state == DownloadState.FAILED }
        val text = when {
            completedCount > 0 && failedCount > 0 ->
                getString(R.string.notification_mixed_batch_text, completedCount, failedCount)
            failedCount > 0 ->
                getString(R.string.notification_failed_batch_text, failedCount)
            else ->
                getString(R.string.notification_completed_batch_text, completedCount)
        }
        val title = if (privacyMode) {
            getString(R.string.app_name)
        } else {
            getString(batchSummaryTitleRes(completedCount, failedCount))
        }
        val notification = NotificationCompat.Builder(this, RESULTS_CHANNEL_ID)
            .setContentTitle(title)
            .setContentText(text)
            .setSmallIcon(R.drawable.ic_notification)
            .setColor(NOTIFICATION_ACCENT_COLOR)
            .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
            .setAutoCancel(true)
            .setContentIntent(createContentIntent())
            .build()
        safeNotify(null, RESULT_SUMMARY_NOTIFICATION_ID, notification)
    }

    private fun safeNotify(tag: String?, id: Int, notification: Notification) {
        if (!NotificationManagerCompat.from(this).areNotificationsEnabled()) return
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
            ContextCompat.checkSelfPermission(this, Manifest.permission.POST_NOTIFICATIONS) !=
            PackageManager.PERMISSION_GRANTED
        ) {
            return
        }
        try {
            if (tag != null) {
                notificationManager.notify(tag, id, notification)
            } else {
                notificationManager.notify(id, notification)
            }
        } catch (e: SecurityException) {
            Log.w(TAG, "Notification permission denied", e)
        }
    }

    private fun createRetryPendingIntent(downloadId: Long): PendingIntent {
        val intent = Intent(this, DownloadService::class.java).apply {
            action = ACTION_RETRY_DOWNLOAD
            data = Uri.parse(retryIntentUriString(downloadId))
            putExtra(EXTRA_DOWNLOAD_ID, downloadId)
        }
        val flags = PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            PendingIntent.getForegroundService(this, 0, intent, flags)
        } else {
            PendingIntent.getService(this, 0, intent, flags)
        }
    }

    private fun NotificationCompat.Builder.addActions(actions: List<NotificationAction>) = apply {
        actions.forEach { addAction(it.icon, getString(it.label), createActionPendingIntent(it.action)) }
    }

    private fun createContentIntent(): PendingIntent {
        val intent = Intent(this, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
        }
        return PendingIntent.getActivity(
            this,
            0,
            intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        )
    }

    private fun createActionPendingIntent(action: String): PendingIntent {
        val intent = Intent(this, DownloadService::class.java).apply {
            this.action = action
        }
        return PendingIntent.getService(
            this,
            action.hashCode(),
            intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        )
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val app = application as JyroxaApp
        when (intent?.action) {
            // Each startForegroundService() must be answered by startForeground(), even if this
            // instance already left the foreground. A null intent is a START_STICKY restart
            // after the process was killed, so pick the interrupted transfers back up.
            ACTION_START, null -> {
                if (startForegroundInternal(buildInitialNotification())) {
                    if (intent == null) app.downloadRepository.resumeInterruptedDownloads()
                    render(app.downloadRepository.downloads.value, app.settings.value)
                }
            }
            ACTION_PAUSE_ALL -> app.downloadRepository.pauseAll()
            ACTION_RESUME_ALL -> app.downloadRepository.resumeAll()
            ACTION_RETRY_DOWNLOAD -> {
                startForegroundInternal(buildInitialNotification())
                val downloadId = intent.getLongExtra(EXTRA_DOWNLOAD_ID, -1L)
                if (downloadId != -1L) {
                    cancelIndividualResultNotification(downloadId)
                    val isEligible = app.downloadRepository.downloads.value.any {
                        it.id == downloadId && it.state == DownloadState.FAILED
                    }
                    if (isEligible) {
                        notifiedTerminalStates.remove(downloadId)
                        app.downloadRepository.retryDownload(downloadId)
                    }
                }
                render(app.downloadRepository.downloads.value, app.settings.value)
            }
        }
        return START_STICKY
    }

    override fun onDestroy() {
        super.onDestroy()
        serviceScope.cancel()
    }

    override fun onBind(intent: Intent?): IBinder? = null
}
