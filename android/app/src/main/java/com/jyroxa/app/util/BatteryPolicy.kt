package com.jyroxa.app.util

data class BatterySnapshot(
    val levelPercent: Int,
    val isCharging: Boolean
) {
    companion object {
        val UNKNOWN = BatterySnapshot(levelPercent = -1, isCharging = false)
    }
}

enum class BatteryBlockReason {
    NONE,
    LOW_BATTERY,
    NOT_CHARGING
}

data class BatteryPolicyConfig(
    val pauseOnLowBattery: Boolean = false,
    val lowBatteryThresholdPercent: Int = 20,
    val chargingOnly: Boolean = false
)

object BatteryPolicy {
    const val MIN_THRESHOLD_PERCENT = 5
    const val MAX_THRESHOLD_PERCENT = 50
    const val DEFAULT_THRESHOLD_PERCENT = 20

    fun clampThreshold(percent: Int): Int =
        percent.coerceIn(MIN_THRESHOLD_PERCENT, MAX_THRESHOLD_PERCENT)

    fun evaluate(config: BatteryPolicyConfig, snapshot: BatterySnapshot): BatteryBlockReason {
        if (snapshot.levelPercent !in 0..100) {
            return BatteryBlockReason.NONE
        }
        if (config.chargingOnly && !snapshot.isCharging) {
            return BatteryBlockReason.NOT_CHARGING
        }
        if (config.pauseOnLowBattery &&
            !snapshot.isCharging &&
            snapshot.levelPercent <= clampThreshold(config.lowBatteryThresholdPercent)
        ) {
            return BatteryBlockReason.LOW_BATTERY
        }
        return BatteryBlockReason.NONE
    }
}
