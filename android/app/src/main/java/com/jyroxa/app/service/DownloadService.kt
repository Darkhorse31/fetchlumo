package com.jyroxa.app.service

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import android.util.Log
import androidx.core.app.NotificationCompat
import com.jyroxa.app.MainActivity
import com.jyroxa.app.R
import com.jyroxa.app.JyroxaApp
import com.jyroxa.app.data.model.DownloadItem
import com.jyroxa.app.data.model.DownloadState
import com.jyroxa.app.util.BatteryBlockReason
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch

/** True when every transfer seen running since the service was last idle ended as completed. */
internal fun batchCompletedSuccessfully(batch: Set<Long>, downloads: List<DownloadItem>): Boolean {
    if (batch.isEmpty()) return false
    val states = downloads.associate { it.id to it.state }
    return batch.all { states[it] == DownloadState.COMPLETED }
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

    companion object {
        private const val TAG = "DownloadService"
        const val CHANNEL_ID = "jyroxa_downloads_channel"
        const val NOTIFICATION_ID = 1001
        // Separate from the foreground notification, which is removed when idle.
        private const val COMPLETED_NOTIFICATION_ID = 1002

        const val ACTION_START = "com.jyroxa.app.action.START_SERVICE"
        const val ACTION_PAUSE_ALL = "com.jyroxa.app.action.PAUSE_ALL"
        const val ACTION_RESUME_ALL = "com.jyroxa.app.action.RESUME_ALL"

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
            notificationManager.createNotificationChannel(channel)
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
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setContentIntent(createContentIntent())
            .build()
    }

    private fun observeDownloads() {
        val repo = (application as JyroxaApp).downloadRepository
        serviceScope.launch {
            repo.downloads.collect { render(it) }
        }
    }

    private fun render(downloads: List<DownloadItem>) {
        val app = application as JyroxaApp
        val activeDownloads = downloads.filter { it.state.isRunning }
        val isWifiOnlyActive = app.settings.value.wifiOnly && app.networkMonitor.checkIsUnmetered().not()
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
                    .setOngoing(true)
                    .setOnlyAlertOnce(true)
                    .setContentIntent(createContentIntent())
                    .addActions(notificationActions(waitingForWifi = true))
                    .build()
                startForegroundInternal(waitingNotification)
                return
            }

            // Nothing is running: drop the progress notification, and announce success only for
            // the transfers that just ran.
            val completed = batchCompletedSuccessfully(activeBatch, downloads)
            activeBatch.clear()
            stopForeground(STOP_FOREGROUND_REMOVE)
            if (completed) {
                notificationManager.notify(
                    COMPLETED_NOTIFICATION_ID,
                    buildIdleNotification(getString(R.string.notification_all_completed))
                )
            }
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
            title = single.fileName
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
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setProgress(100, overallProgress, totalBytes <= 0)
            .setContentIntent(createContentIntent())
            .addActions(notificationActions(waitingForWifi = false))

        startForegroundInternal(notificationBuilder.build())
    }

    private fun NotificationCompat.Builder.addActions(actions: List<NotificationAction>) = apply {
        actions.forEach { addAction(it.icon, getString(it.label), createActionPendingIntent(it.action)) }
    }

    private fun buildIdleNotification(message: String): Notification {
        return NotificationCompat.Builder(this, CHANNEL_ID)
            .setContentTitle(getString(R.string.notification_completed_title))
            .setContentText(message)
            .setSmallIcon(R.drawable.ic_notification)
            .setAutoCancel(true)
            .setContentIntent(createContentIntent())
            .build()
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
                    render(app.downloadRepository.downloads.value)
                }
            }
            ACTION_PAUSE_ALL -> app.downloadRepository.pauseAll()
            ACTION_RESUME_ALL -> app.downloadRepository.resumeAll()
        }
        return START_STICKY
    }

    override fun onDestroy() {
        super.onDestroy()
        serviceScope.cancel()
    }

    override fun onBind(intent: Intent?): IBinder? = null
}
