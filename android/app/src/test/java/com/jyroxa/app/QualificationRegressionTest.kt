package com.jyroxa.app

import com.jyroxa.app.data.model.DownloadItem
import com.jyroxa.app.data.model.DownloadState
import com.jyroxa.app.data.repository.DownloadRepository
import com.jyroxa.app.data.repository.redactUrlForLog
import com.jyroxa.app.service.batchCompletedSuccessfully
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.cancel
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File

class QualificationRegressionTest {
    @get:Rule
    val temp = TemporaryFolder()

    private fun item(id: Long, state: DownloadState) =
        DownloadItem(id = id, url = "https://example.com/$id", outputFile = "/tmp/$id", fileName = "$id", state = state)

    @Test
    fun completionIsAnnouncedOnlyWhenEveryTransferOfTheBatchCompleted() {
        val old = item(1, DownloadState.COMPLETED)
        // An older completed row must not turn "Pause All" into "all finished".
        assertFalse(batchCompletedSuccessfully(setOf(2L), listOf(old, item(2, DownloadState.PAUSED))))
        assertFalse(batchCompletedSuccessfully(setOf(2L), listOf(old, item(2, DownloadState.FAILED))))
        assertFalse(batchCompletedSuccessfully(setOf(2L), listOf(old, item(2, DownloadState.CANCELLED))))
        assertFalse(batchCompletedSuccessfully(setOf(2L), listOf(old)))
        assertFalse(batchCompletedSuccessfully(emptySet(), listOf(old)))
        assertTrue(batchCompletedSuccessfully(setOf(2L), listOf(old, item(2, DownloadState.COMPLETED))))
    }

    @Test
    fun unreadableDownloadCacheIsKeptAsideInsteadOfBeingOverwritten() {
        val cache = temp.newFile("downloads_cache.json")
        cache.writeText("[{\"id\": 1, \"url\":")
        val scope = CoroutineScope(Dispatchers.Default + Job())
        try {
            DownloadRepository(scope, cache)
            assertEquals("[{\"id\": 1, \"url\":", File(temp.root, "downloads_cache.json.corrupt").readText())
        } finally {
            scope.cancel()
        }
    }

    @Test
    fun loggedUrlsCarryNoCredentialsPathOrQuery() {
        assertEquals(
            "https://cdn.example.com",
            redactUrlForLog("https://user:secret@cdn.example.com/t0ken/file.bin?sig=abc#frag")
        )
        assertEquals("http://127.0.0.1:8080", redactUrlForLog("http://127.0.0.1:8080/a?token=b"))
        assertEquals("<unparseable url>", redactUrlForLog("not a url ?token=abc"))
    }

    @Test
    fun cloudBackupLeavesOutTheDownloadListAndItsSignedUrls() {
        val extraction = File("src/main/res/xml/data_extraction_rules.xml").readText()
        val cloud = extraction.substringAfter("<cloud-backup>").substringBefore("</cloud-backup>")
        val legacy = File("src/main/res/xml/backup_rules.xml").readText()
        for (name in listOf("downloads_cache.json", "downloads_cache.json.tmp", "downloads_cache.json.corrupt")) {
            val rule = "<exclude domain=\"file\" path=\"$name\"/>"
            assertTrue("cloud backup includes $name", rule in cloud)
            assertTrue("legacy backup includes $name", rule in legacy)
        }
        // The list is encrypted with a device-bound key, so transferring it is useless.
        val transfer = extraction.substringAfter("<device-transfer>").substringBefore("</device-transfer>")
        assertTrue("<exclude domain=\"file\" path=\"downloads_cache.json\"/>" in transfer)
    }
}
