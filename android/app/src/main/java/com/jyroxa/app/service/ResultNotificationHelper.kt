package com.jyroxa.app.service

import android.Manifest
import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.util.Log
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import com.jyroxa.app.MainActivity
import com.jyroxa.app.R
import com.jyroxa.app.data.model.AppSettings
import com.jyroxa.app.data.model.DownloadItem
import com.jyroxa.app.data.model.DownloadState

internal data class ResultNotificationSyncPlan(
    val cancelIds: List<Long>,
    val repostItems: List<DownloadItem>
)

internal fun parseResultNotificationDownloadId(tag: String?): Long? {
    if (tag == null || !tag.startsWith("download_result_")) return null
    return tag.removePrefix("download_result_").toLongOrNull()
}

internal fun evictableResultNotificationIds(
    activeIdsOldestFirst: List<Long>,
    incomingId: Long,
    maxCount: Int
): List<Long> {
    val remaining = activeIdsOldestFirst.filter { it != incomingId }
    val excess = remaining.size - (maxCount - 1)
    return if (excess > 0) remaining.take(excess) else emptyList()
}

internal fun batchSummaryTitleRes(completedCount: Int, failedCount: Int): Int =
    when {
        completedCount > 0 && failedCount > 0 -> R.string.notification_mixed_batch_title
        failedCount > 0 -> R.string.notification_failed_batch_title
        else -> R.string.notification_completed_title
    }

internal fun planResultNotificationSync(
    activeTrayIds: List<Long>,
    downloads: List<DownloadItem>,
    previousSettings: AppSettings,
    newSettings: AppSettings
): ResultNotificationSyncPlan {
    val completionDisabled = previousSettings.notifyOnCompletion && !newSettings.notifyOnCompletion
    val failureDisabled = previousSettings.notifyOnFailure && !newSettings.notifyOnFailure
    val privacyChanged = previousSettings.notificationPrivacyMode != newSettings.notificationPrivacyMode

    if (!completionDisabled && !failureDisabled && !privacyChanged) {
        return ResultNotificationSyncPlan(emptyList(), emptyList())
    }

    val downloadsById = downloads.associateBy { it.id }
    val cancelIds = mutableListOf<Long>()
    val repostItems = mutableListOf<DownloadItem>()

    for (id in activeTrayIds) {
        val item = downloadsById[id] ?: continue
        when (item.state) {
            DownloadState.COMPLETED -> {
                if (!newSettings.notifyOnCompletion) {
                    cancelIds.add(id)
                } else if (privacyChanged) {
                    repostItems.add(item)
                }
            }
            DownloadState.FAILED -> {
                if (!newSettings.notifyOnFailure) {
                    cancelIds.add(id)
                } else if (privacyChanged) {
                    repostItems.add(item)
                }
            }
            else -> {}
        }
    }

    return ResultNotificationSyncPlan(cancelIds, repostItems)
}

internal object ResultNotificationHelper {
    private const val TAG = "ResultNotificationHelper"
    private const val NOTIFICATION_ACCENT_COLOR = 0xFF00D8F5.toInt()

    fun activeResultNotificationIds(notificationManager: NotificationManager): List<Long> =
        notificationManager.activeNotifications
            .filter { it.id == DownloadService.RESULT_NOTIFICATION_ID }
            .sortedBy { it.postTime }
            .mapNotNull { parseResultNotificationDownloadId(it.tag) }

    fun syncExistingResultNotifications(
        context: Context,
        downloads: List<DownloadItem>,
        previousSettings: AppSettings,
        newSettings: AppSettings
    ) {
        val notificationManager =
            context.getSystemService(Context.NOTIFICATION_SERVICE) as? NotificationManager ?: return
        val activeIds = activeResultNotificationIds(notificationManager)
        if (activeIds.isEmpty()) return

        val plan = planResultNotificationSync(activeIds, downloads, previousSettings, newSettings)
        plan.cancelIds.forEach { id ->
            notificationManager.cancel(resultNotificationTag(id), DownloadService.RESULT_NOTIFICATION_ID)
        }
        plan.repostItems.forEach { item ->
            postResultNotification(
                context = context,
                notificationManager = notificationManager,
                item = item,
                notifyOnCompletion = newSettings.notifyOnCompletion,
                notifyOnFailure = newSettings.notifyOnFailure,
                privacyMode = newSettings.notificationPrivacyMode,
                onlyAlertOnce = true
            )
        }
    }

    fun postResultNotification(
        context: Context,
        notificationManager: NotificationManager,
        item: DownloadItem,
        notifyOnCompletion: Boolean,
        notifyOnFailure: Boolean,
        privacyMode: Boolean,
        onlyAlertOnce: Boolean
    ): Boolean {
        when (item.state) {
            DownloadState.COMPLETED -> {
                if (!notifyOnCompletion) return false
                val text = if (privacyMode) {
                    context.getString(R.string.notification_privacy_completed_text)
                } else {
                    item.fileName
                }
                val notification = NotificationCompat.Builder(context, DownloadService.RESULTS_CHANNEL_ID)
                    .setContentTitle(context.getString(R.string.notification_completed_single_title))
                    .setContentText(text)
                    .setSmallIcon(R.drawable.ic_notification)
                    .setColor(NOTIFICATION_ACCENT_COLOR)
                    .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
                    .setAutoCancel(true)
                    .setOnlyAlertOnce(onlyAlertOnce)
                    .setContentIntent(createContentIntent(context))
                    .build()
                safeNotify(context, notificationManager, resultNotificationTag(item.id), DownloadService.RESULT_NOTIFICATION_ID, notification)
                return true
            }
            DownloadState.FAILED -> {
                if (!notifyOnFailure) return false
                val text = if (privacyMode) {
                    context.getString(R.string.notification_privacy_failed_text)
                } else {
                    val reason = sanitizeErrorMessage(
                        item.errorMessage,
                        context.getString(R.string.notification_failed_generic)
                    )
                    "${item.fileName}: $reason"
                }
                val notification = NotificationCompat.Builder(context, DownloadService.RESULTS_CHANNEL_ID)
                    .setContentTitle(context.getString(R.string.notification_failed_single_title))
                    .setContentText(text)
                    .setStyle(NotificationCompat.BigTextStyle().bigText(text))
                    .setSmallIcon(R.drawable.ic_notification)
                    .setColor(NOTIFICATION_ACCENT_COLOR)
                    .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
                    .setAutoCancel(true)
                    .setOnlyAlertOnce(onlyAlertOnce)
                    .setContentIntent(createContentIntent(context))
                    .addAction(
                        R.drawable.ic_play,
                        context.getString(R.string.notification_action_retry),
                        createRetryPendingIntent(context, item.id)
                    )
                    .build()
                safeNotify(context, notificationManager, resultNotificationTag(item.id), DownloadService.RESULT_NOTIFICATION_ID, notification)
                return true
            }
            else -> return false
        }
    }

    private fun createContentIntent(context: Context): PendingIntent {
        val intent = Intent(context, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
        }
        return PendingIntent.getActivity(
            context,
            0,
            intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        )
    }

    private fun createRetryPendingIntent(context: Context, downloadId: Long): PendingIntent {
        val intent = Intent(context, DownloadService::class.java).apply {
            action = DownloadService.ACTION_RETRY_DOWNLOAD
            data = Uri.parse(retryIntentUriString(downloadId))
            putExtra(DownloadService.EXTRA_DOWNLOAD_ID, downloadId)
        }
        val flags = PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            PendingIntent.getForegroundService(
                context,
                downloadId.hashCode(),
                intent,
                flags
            )
        } else {
            PendingIntent.getService(
                context,
                downloadId.hashCode(),
                intent,
                flags
            )
        }
    }

    private fun safeNotify(
        context: Context,
        notificationManager: NotificationManager,
        tag: String?,
        id: Int,
        notification: Notification
    ) {
        if (!NotificationManagerCompat.from(context).areNotificationsEnabled()) return
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
            ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS) !=
            PackageManager.PERMISSION_GRANTED
        ) {
            return
        }
        try {
            notificationManager.notify(tag, id, notification)
        } catch (e: SecurityException) {
            Log.w(TAG, "Missing notification permission: ${e.message}")
        }
    }
}
