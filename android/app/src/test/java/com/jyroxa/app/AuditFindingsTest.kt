package com.jyroxa.app

import android.content.Intent
import com.jyroxa.app.data.repository.LinkProbeRepository
import com.jyroxa.app.data.repository.ProbeResult
import com.jyroxa.app.data.model.LinkCategory
import com.jyroxa.app.receiver.isResumeTrigger
import com.jyroxa.app.service.DownloadService
import com.jyroxa.app.service.NotificationAction
import com.jyroxa.app.service.notificationActions
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

class AuditFindingsTest {

    @Test
    fun notificationButtonsDoWhatTheirLabelsSay() {
        assertEquals(listOf(NotificationAction.PAUSE_ALL), notificationActions(waitingForWifi = false))
        assertEquals(
            listOf(NotificationAction.RESUME_ALL, NotificationAction.PAUSE_ALL),
            notificationActions(waitingForWifi = true)
        )
        assertEquals(DownloadService.ACTION_PAUSE_ALL, NotificationAction.PAUSE_ALL.action)
        assertEquals(R.string.notification_action_pause, NotificationAction.PAUSE_ALL.label)
        assertEquals(DownloadService.ACTION_RESUME_ALL, NotificationAction.RESUME_ALL.action)
        assertEquals(R.string.notification_action_resume, NotificationAction.RESUME_ALL.label)

        val strings = File("src/main/res/values/strings.xml").readText()
        assertTrue("<string name=\"notification_action_pause\">Pause All</string>" in strings)
        assertTrue("<string name=\"notification_action_resume\">Resume All</string>" in strings)
    }

    @Test
    fun bootReceiverIgnoresEverythingButBootAndPackageReplaced() {
        assertTrue(isResumeTrigger(Intent.ACTION_BOOT_COMPLETED))
        assertTrue(isResumeTrigger(Intent.ACTION_LOCKED_BOOT_COMPLETED))
        assertTrue(isResumeTrigger(Intent.ACTION_MY_PACKAGE_REPLACED))
        assertFalse(isResumeTrigger("android.intent.action.QUICKBOOT_POWERON"))
        assertFalse(isResumeTrigger("com.example.SPOOF"))
        assertFalse(isResumeTrigger(null))
    }

    private fun probed(length: Long?, online: Boolean) = runBlocking {
        val repo = LinkProbeRepository { url ->
            ProbeResult(url, url, "file.zip", LinkCategory.ARCHIVE, "Archives", length, null, false, online, 200)
        }
        repo.parseAndProbeText("https://example.com/file.zip")
        repo.grabbedLinks.value.single()
    }

    @Test
    fun linkGrabberShowsOnlySizesThatWereProbed() {
        assertEquals(1234L, probed(1234, online = true).fileSizeBytes)
        assertNull(probed(null, online = true).fileSizeBytes)
        assertEquals("Unknown", probed(null, online = true).formattedSize)
        assertNull(probed(512, online = false).fileSizeBytes) // e.g. the length of a 404 page
    }

    @Test
    fun failedProbeIsOfflineWithUnknownSize() = runBlocking {
        val repo = LinkProbeRepository { error("probe failed") }
        repo.parseAndProbeText("https://example.com/file.zip")
        val link = repo.grabbedLinks.value.single()
        assertNull(link.fileSizeBytes)
        assertFalse(link.isOnline)
    }
}
