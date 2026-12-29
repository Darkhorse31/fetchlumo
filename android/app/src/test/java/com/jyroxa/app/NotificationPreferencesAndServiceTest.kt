package com.jyroxa.app

import com.jyroxa.app.data.model.AppSettings
import com.jyroxa.app.data.model.DownloadItem
import com.jyroxa.app.data.model.DownloadState
import com.jyroxa.app.data.repository.DownloadRepository
import com.jyroxa.app.service.batchSummaryTitleRes
import com.jyroxa.app.service.evictableResultNotificationIds
import com.jyroxa.app.service.findNewTerminalDownloads
import com.jyroxa.app.service.parseResultNotificationDownloadId
import com.jyroxa.app.service.planResultNotificationSync
import com.jyroxa.app.service.resultNotificationTag
import com.jyroxa.app.service.retryIntentUriString
import com.jyroxa.app.service.sanitizeErrorMessage
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class NotificationPreferencesAndServiceTest {

    private val json = Json { ignoreUnknownKeys = true }

    @Test
    fun appSettingsBackwardCompatibilityDefaults() {
        val legacyJson = """{"wifiOnly":true,"chargingOnly":true}"""
        val decoded = json.decodeFromString<AppSettings>(legacyJson)
        assertTrue(decoded.wifiOnly)
        assertTrue(decoded.chargingOnly)
        assertTrue(decoded.notifyOnCompletion)
        assertTrue(decoded.notifyOnFailure)
        assertFalse(decoded.notificationPrivacyMode)
    }

    @Test
    fun sanitizeErrorMessageStripsSignedUrlsAndCredentials() {
        val raw = "Failed fetching https://cdn.example.com/file.zip?X-Amz-Signature=secret123 from user:pass@host"
        val sanitized = sanitizeErrorMessage(raw, "Transfer failed")
        assertFalse(sanitized.contains("secret123"))
        assertFalse(sanitized.contains("user:pass"))
        assertTrue(sanitized.contains("[url]"))

        assertEquals("Transfer failed", sanitizeErrorMessage("   ", "Transfer failed"))
        assertEquals("Transfer failed", sanitizeErrorMessage(null, "Transfer failed"))
    }

    @Test
    fun findNewTerminalDownloadsDetectsMixedBatchAndDeduplicates() {
        val notified = mutableMapOf<Long, DownloadState>()
        val item1 = DownloadItem(id = 1L, url = "https://a.test/1", outputFile = "/tmp/1", fileName = "1.bin", state = DownloadState.COMPLETED)
        val item2 = DownloadItem(id = 2L, url = "https://a.test/2", outputFile = "/tmp/2", fileName = "2.bin", state = DownloadState.FAILED, errorMessage = "Timeout")
        val item3 = DownloadItem(id = 3L, url = "https://a.test/3", outputFile = "/tmp/3", fileName = "3.bin", state = DownloadState.CANCELLED)

        val (firstBatch, removed1) = findNewTerminalDownloads(notified, listOf(item1, item2, item3))
        assertEquals(listOf(1L, 2L), firstBatch.map { it.id })
        assertTrue(removed1.isEmpty())

        val (secondBatch, removed2) = findNewTerminalDownloads(notified, listOf(item1, item2, item3))
        assertTrue(secondBatch.isEmpty())
        assertTrue(removed2.isEmpty())

        val (thirdBatch, removed3) = findNewTerminalDownloads(notified, listOf(item2))
        assertTrue(thirdBatch.isEmpty())
        assertEquals(listOf(1L), removed3)
    }

    @Test
    fun resultNotificationTagsAndRetryIntentDataDoNotCollideAcrossModulo() {
        val id1 = 1L
        val id2 = 1_000_001L
        assertNotEquals(resultNotificationTag(id1), resultNotificationTag(id2))
        assertNotEquals(retryIntentUriString(id1), retryIntentUriString(id2))
        assertNotEquals(resultNotificationTag(Long.MAX_VALUE), resultNotificationTag(Long.MAX_VALUE - 1_000_000L))
    }

    @Test
    fun deleteDownloadInvokesResultNotificationClearedCallback() {
        val cleared = mutableListOf<Long>()
        val repo = DownloadRepository(onResultNotificationCleared = { cleared.add(it) })
        repo.deleteDownload(42L)
        assertEquals(listOf(42L), cleared)
    }

    @Test
    fun parseResultNotificationDownloadIdExtractsValidTagIds() {
        assertEquals(42L, parseResultNotificationDownloadId(resultNotificationTag(42L)))
        assertEquals(null, parseResultNotificationDownloadId(null))
        assertEquals(null, parseResultNotificationDownloadId("other_tag_42"))
        assertEquals(null, parseResultNotificationDownloadId("download_result_abc"))
    }

    @Test
    fun evictableResultNotificationIdsEnforcesCapFromOldestActive() {
        val active = listOf(1L, 2L, 3L, 4L, 5L, 6L, 7L, 8L, 9L, 10L)
        assertEquals(listOf(1L), evictableResultNotificationIds(active, incomingId = 11L, maxCount = 10))
        assertEquals(emptyList<Long>(), evictableResultNotificationIds(active, incomingId = 5L, maxCount = 10))
        assertEquals(listOf(1L, 2L), evictableResultNotificationIds(active + 11L, incomingId = 12L, maxCount = 10))
    }

    @Test
    fun batchSummaryTitleResReflectsFailuresAndMixedBatches() {
        assertEquals(R.string.notification_completed_title, batchSummaryTitleRes(completedCount = 5, failedCount = 0))
        assertEquals(R.string.notification_failed_batch_title, batchSummaryTitleRes(completedCount = 0, failedCount = 3))
        assertEquals(R.string.notification_mixed_batch_title, batchSummaryTitleRes(completedCount = 2, failedCount = 1))
    }

    @Test
    fun planResultNotificationSyncOnlyTouchesActiveTrayNotifications() {
        val completed1 = DownloadItem(id = 1L, url = "https://a.test/1", outputFile = "/tmp/1", fileName = "1.bin", state = DownloadState.COMPLETED)
        val completedDismissed = DownloadItem(id = 2L, url = "https://a.test/2", outputFile = "/tmp/2", fileName = "2.bin", state = DownloadState.COMPLETED)
        val failed3 = DownloadItem(id = 3L, url = "https://a.test/3", outputFile = "/tmp/3", fileName = "3.bin", state = DownloadState.FAILED)
        val downloads = listOf(completed1, completedDismissed, failed3)
        val activeTrayIds = listOf(1L, 3L)

        val base = AppSettings(notifyOnCompletion = true, notifyOnFailure = true, notificationPrivacyMode = false)

        val privacyPlan = planResultNotificationSync(
            activeTrayIds = activeTrayIds,
            downloads = downloads,
            previousSettings = base,
            newSettings = base.copy(notificationPrivacyMode = true)
        )
        assertTrue(privacyPlan.cancelIds.isEmpty())
        assertEquals(listOf(1L, 3L), privacyPlan.repostItems.map { it.id })

        val disableCompletionPlan = planResultNotificationSync(
            activeTrayIds = activeTrayIds,
            downloads = downloads,
            previousSettings = base,
            newSettings = base.copy(notifyOnCompletion = false)
        )
        assertEquals(listOf(1L), disableCompletionPlan.cancelIds)
        assertTrue(disableCompletionPlan.repostItems.isEmpty())

        val disableFailureAndPrivacyPlan = planResultNotificationSync(
            activeTrayIds = activeTrayIds,
            downloads = downloads,
            previousSettings = base,
            newSettings = base.copy(notifyOnFailure = false, notificationPrivacyMode = true)
        )
        assertEquals(listOf(3L), disableFailureAndPrivacyPlan.cancelIds)
        assertEquals(listOf(1L), disableFailureAndPrivacyPlan.repostItems.map { it.id })

        val unchangedPlan = planResultNotificationSync(
            activeTrayIds = activeTrayIds,
            downloads = downloads,
            previousSettings = base,
            newSettings = base
        )
        assertTrue(unchangedPlan.cancelIds.isEmpty())
        assertTrue(unchangedPlan.repostItems.isEmpty())
    }
}
