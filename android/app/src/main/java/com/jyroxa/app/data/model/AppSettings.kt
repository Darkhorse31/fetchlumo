package com.jyroxa.app.data.model

import kotlinx.serialization.Serializable

@Serializable
enum class DarkThemeConfig {
    FOLLOW_SYSTEM,
    LIGHT,
    DARK
}

@Serializable
data class AppSettings(
    val downloadDirectory: String = "/storage/emulated/0/Download/Fetchlumo",
    val defaultConnections: Int = 8,
    val speedLimitKbps: Int = 0, // 0 = unlimited
    val wifiOnly: Boolean = false,
    val clipboardAutoCapture: Boolean = true,
    val linkCaptureEnabled: Boolean = true,
    val startCapturedLinksAutomatically: Boolean = false,
    val siteExclusions: List<String> = emptyList(),
    val darkThemeConfig: DarkThemeConfig = DarkThemeConfig.FOLLOW_SYSTEM,
    val dynamicColors: Boolean = false,
    val autoCategorizeFolders: Boolean = true,
    val pauseOnLowBattery: Boolean = false,
    val lowBatteryThresholdPercent: Int = 20,
    val chargingOnly: Boolean = false,
    val notifyOnCompletion: Boolean = true,
    val notifyOnFailure: Boolean = true,
    val notificationPrivacyMode: Boolean = false
)
