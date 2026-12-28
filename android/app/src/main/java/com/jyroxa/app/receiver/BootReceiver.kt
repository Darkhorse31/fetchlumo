package com.jyroxa.app.receiver

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.util.Log
import com.jyroxa.app.JyroxaApp
import com.jyroxa.app.worker.WorkManagerHelper

/**
 * The receiver is exported, so anything else is ignored. All three actions are protected
 * broadcasts: Android refuses to let ordinary apps send them, even with an explicit intent.
 */
internal fun isResumeTrigger(action: String?): Boolean =
    action == Intent.ACTION_BOOT_COMPLETED ||
        action == Intent.ACTION_LOCKED_BOOT_COMPLETED ||
        action == Intent.ACTION_MY_PACKAGE_REPLACED

/**
 * Listens for system boot completion to schedule WorkManager fallback recovery
 * of interrupted downloads.
 */
class BootReceiver : BroadcastReceiver() {

    companion object {
        private const val TAG = "BootReceiver"
    }

    override fun onReceive(context: Context, intent: Intent?) {
        val action = intent?.action ?: return
        Log.i(TAG, "Received broadcast action: $action")

        if (isResumeTrigger(action)) {
            val app = context.applicationContext as? JyroxaApp
            val settings = app?.settings?.value
            WorkManagerHelper.enqueueResumeWork(
                context = context,
                wifiOnly = settings?.wifiOnly ?: false,
                chargingOnly = settings?.chargingOnly ?: false,
                pauseOnLowBattery = settings?.pauseOnLowBattery ?: false
            )
        }
    }
}
