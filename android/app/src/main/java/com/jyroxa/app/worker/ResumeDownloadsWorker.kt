package com.jyroxa.app.worker

import android.content.Context
import android.util.Log
import androidx.work.CoroutineWorker
import androidx.work.WorkerParameters
import com.jyroxa.app.JyroxaApp
import com.jyroxa.app.data.repository.interruptedDownloadIds
import com.jyroxa.app.service.DownloadService
import com.jyroxa.app.util.BatteryBlockReason
import com.jyroxa.app.util.BatteryPolicy
import com.jyroxa.app.util.BatteryPolicyConfig

/**
 * Fallback worker triggered by WorkManager (after reboot or process termination)
 * to resume active or interrupted downloads when network constraints are satisfied.
 */
class ResumeDownloadsWorker(
    appContext: Context,
    workerParams: WorkerParameters
) : CoroutineWorker(appContext, workerParams) {

    companion object {
        private const val TAG = "ResumeDownloadsWorker"
    }

    override suspend fun doWork(): Result {
        Log.i(TAG, "Executing ResumeDownloadsWorker fallback check")
        val app = applicationContext as? JyroxaApp ?: return Result.failure()
        val repo = app.downloadRepository
        val settings = app.settings.value

        // If Wi-Fi only is enforced and network is currently metered, retry when unmetered
        if (settings.wifiOnly && !app.networkMonitor.checkIsUnmetered()) {
            Log.i(TAG, "Wi-Fi only constraint active and network is metered. Postponing resume.")
            return Result.retry()
        }

        val batteryReason = BatteryPolicy.evaluate(
            BatteryPolicyConfig(
                pauseOnLowBattery = settings.pauseOnLowBattery,
                lowBatteryThresholdPercent = settings.lowBatteryThresholdPercent,
                chargingOnly = settings.chargingOnly
            ),
            app.batteryMonitor.currentBatteryState()
        )
        if (batteryReason != BatteryBlockReason.NONE) {
            Log.i(TAG, "Battery constraint active ($batteryReason). Postponing resume.")
            return Result.retry()
        }

        if (interruptedDownloadIds(repo.downloads.value).isEmpty()) return Result.success()

        try {
            DownloadService.start(applicationContext)
        } catch (e: IllegalStateException) {
            Log.i(TAG, "Background service start unavailable. Downloads can be resumed in the app.", e)
            return Result.success()
        } catch (e: SecurityException) {
            Log.w(TAG, "Download service could not start. Records remain paused.", e)
            return Result.success()
        }

        repo.resumeInterruptedDownloads()
        return Result.success()
    }
}
