package com.jyroxa.app.util

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.BatteryManager
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

interface BatteryState {
    val batteryState: StateFlow<BatterySnapshot>
    fun currentBatteryState(): BatterySnapshot
}

class BatteryMonitor(context: Context) : BatteryState {

    private val appContext = context.applicationContext

    private val _batteryState = MutableStateFlow(readStickyBatteryState())
    override val batteryState: StateFlow<BatterySnapshot> = _batteryState.asStateFlow()

    private val receiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context?, intent: Intent?) {
            if (intent?.action == Intent.ACTION_BATTERY_CHANGED) {
                _batteryState.value = parseBatteryIntent(intent)
            } else {
                _batteryState.value = readStickyBatteryState()
            }
        }
    }

    init {
        try {
            val filter = IntentFilter().apply {
                addAction(Intent.ACTION_BATTERY_CHANGED)
                addAction(Intent.ACTION_POWER_CONNECTED)
                addAction(Intent.ACTION_POWER_DISCONNECTED)
            }
            appContext.registerReceiver(receiver, filter)
        } catch (_: Exception) {
        }
    }

    override fun currentBatteryState(): BatterySnapshot = readStickyBatteryState()

    fun unregister() {
        try {
            appContext.unregisterReceiver(receiver)
        } catch (_: Exception) {
        }
    }

    private fun readStickyBatteryState(): BatterySnapshot {
        return try {
            val intent = appContext.registerReceiver(
                null,
                IntentFilter(Intent.ACTION_BATTERY_CHANGED)
            )
            if (intent != null) parseBatteryIntent(intent) else BatterySnapshot.UNKNOWN
        } catch (_: Exception) {
            BatterySnapshot.UNKNOWN
        }
    }

    private fun parseBatteryIntent(intent: Intent): BatterySnapshot {
        val level = intent.getIntExtra(BatteryManager.EXTRA_LEVEL, -1)
        val scale = intent.getIntExtra(BatteryManager.EXTRA_SCALE, -1)
        val levelPercent = if (level >= 0 && scale > 0) (level * 100) / scale else -1
        val status = intent.getIntExtra(BatteryManager.EXTRA_STATUS, -1)
        val plugged = intent.getIntExtra(BatteryManager.EXTRA_PLUGGED, 0)
        val isCharging = status == BatteryManager.BATTERY_STATUS_CHARGING ||
            status == BatteryManager.BATTERY_STATUS_FULL ||
            plugged != 0
        return BatterySnapshot(levelPercent = levelPercent, isCharging = isCharging)
    }
}
