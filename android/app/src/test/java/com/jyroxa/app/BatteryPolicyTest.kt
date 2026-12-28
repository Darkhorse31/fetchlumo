package com.jyroxa.app

import androidx.work.NetworkType
import com.jyroxa.app.data.model.AppSettings
import com.jyroxa.app.util.BatteryBlockReason
import com.jyroxa.app.util.BatteryPolicy
import com.jyroxa.app.util.BatteryPolicyConfig
import com.jyroxa.app.util.BatterySnapshot
import com.jyroxa.app.worker.WorkManagerHelper
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class BatteryPolicyTest {

    @Test
    fun `disabled toggles always allow`() {
        val config = BatteryPolicyConfig(
            pauseOnLowBattery = false,
            lowBatteryThresholdPercent = 20,
            chargingOnly = false
        )
        assertEquals(BatteryBlockReason.NONE, BatteryPolicy.evaluate(config, BatterySnapshot(5, false)))
        assertEquals(BatteryBlockReason.NONE, BatteryPolicy.evaluate(config, BatterySnapshot(0, false)))
        assertEquals(BatteryBlockReason.NONE, BatteryPolicy.evaluate(config, BatterySnapshot(100, true)))
    }

    @Test
    fun `low battery threshold boundary`() {
        val config = BatteryPolicyConfig(
            pauseOnLowBattery = true,
            lowBatteryThresholdPercent = 20,
            chargingOnly = false
        )
        assertEquals(BatteryBlockReason.LOW_BATTERY, BatteryPolicy.evaluate(config, BatterySnapshot(20, false)))
        assertEquals(BatteryBlockReason.LOW_BATTERY, BatteryPolicy.evaluate(config, BatterySnapshot(19, false)))
        assertEquals(BatteryBlockReason.NONE, BatteryPolicy.evaluate(config, BatterySnapshot(21, false)))
    }

    @Test
    fun `charging clears low battery block`() {
        val config = BatteryPolicyConfig(
            pauseOnLowBattery = true,
            lowBatteryThresholdPercent = 20,
            chargingOnly = false
        )
        assertEquals(BatteryBlockReason.NONE, BatteryPolicy.evaluate(config, BatterySnapshot(10, true)))
    }

    @Test
    fun `chargingOnly blocks while unplugged and takes precedence over low battery`() {
        val config = BatteryPolicyConfig(
            pauseOnLowBattery = true,
            lowBatteryThresholdPercent = 20,
            chargingOnly = true
        )
        assertEquals(BatteryBlockReason.NOT_CHARGING, BatteryPolicy.evaluate(config, BatterySnapshot(80, false)))
        assertEquals(BatteryBlockReason.NOT_CHARGING, BatteryPolicy.evaluate(config, BatterySnapshot(10, false)))
        assertEquals(BatteryBlockReason.NONE, BatteryPolicy.evaluate(config, BatterySnapshot(10, true)))
    }

    @Test
    fun `unknown or invalid battery readings fail open`() {
        val config = BatteryPolicyConfig(
            pauseOnLowBattery = true,
            lowBatteryThresholdPercent = 20,
            chargingOnly = true
        )
        assertEquals(BatteryBlockReason.NONE, BatteryPolicy.evaluate(config, BatterySnapshot.UNKNOWN))
        assertEquals(BatteryBlockReason.NONE, BatteryPolicy.evaluate(config, BatterySnapshot(-5, false)))
        assertEquals(BatteryBlockReason.NONE, BatteryPolicy.evaluate(config, BatterySnapshot(105, false)))
    }

    @Test
    fun `threshold clamping enforces 5 to 50 range`() {
        assertEquals(5, BatteryPolicy.clampThreshold(1))
        assertEquals(5, BatteryPolicy.clampThreshold(5))
        assertEquals(30, BatteryPolicy.clampThreshold(30))
        assertEquals(50, BatteryPolicy.clampThreshold(50))
        assertEquals(50, BatteryPolicy.clampThreshold(95))

        val lowClamped = BatteryPolicyConfig(pauseOnLowBattery = true, lowBatteryThresholdPercent = 1)
        assertEquals(BatteryBlockReason.LOW_BATTERY, BatteryPolicy.evaluate(lowClamped, BatterySnapshot(5, false)))
        assertEquals(BatteryBlockReason.NONE, BatteryPolicy.evaluate(lowClamped, BatterySnapshot(6, false)))

        val highClamped = BatteryPolicyConfig(pauseOnLowBattery = true, lowBatteryThresholdPercent = 80)
        assertEquals(BatteryBlockReason.LOW_BATTERY, BatteryPolicy.evaluate(highClamped, BatterySnapshot(50, false)))
        assertEquals(BatteryBlockReason.NONE, BatteryPolicy.evaluate(highClamped, BatterySnapshot(51, false)))
    }

    @Test
    fun `appSettings json roundtrip and legacy defaults`() {
        val json = Json { ignoreUnknownKeys = true }
        val custom = AppSettings(
            wifiOnly = true,
            pauseOnLowBattery = true,
            lowBatteryThresholdPercent = 35,
            chargingOnly = true
        )
        val encoded = json.encodeToString(custom)
        val decoded = json.decodeFromString<AppSettings>(encoded)
        assertEquals(custom, decoded)

        val legacyJson = """{"wifiOnly":true,"defaultConnections":4}"""
        val legacyDecoded = json.decodeFromString<AppSettings>(legacyJson)
        assertTrue(legacyDecoded.wifiOnly)
        assertFalse(legacyDecoded.pauseOnLowBattery)
        assertEquals(20, legacyDecoded.lowBatteryThresholdPercent)
        assertFalse(legacyDecoded.chargingOnly)
    }

    @Test
    fun `workManagerHelper builds expected constraints`() {
        val defaultConstraints = WorkManagerHelper.buildResumeConstraints(wifiOnly = false)
        assertEquals(NetworkType.CONNECTED, defaultConstraints.requiredNetworkType)
        assertFalse(defaultConstraints.requiresCharging())
        assertFalse(defaultConstraints.requiresBatteryNotLow())

        val fullConstraints = WorkManagerHelper.buildResumeConstraints(
            wifiOnly = true,
            chargingOnly = true,
            pauseOnLowBattery = true
        )
        assertEquals(NetworkType.UNMETERED, fullConstraints.requiredNetworkType)
        assertTrue(fullConstraints.requiresCharging())
        assertTrue(fullConstraints.requiresBatteryNotLow())
    }
}
