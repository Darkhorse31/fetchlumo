package com.jyroxa.app

import com.jyroxa.app.data.model.DownloadItem
import com.jyroxa.app.data.model.DownloadState
import com.jyroxa.app.data.repository.DownloadRepository
import com.jyroxa.app.data.repository.hasRestartCandidate
import com.jyroxa.app.data.repository.interruptedDownloadIds
import com.jyroxa.app.data.repository.nextDownloadId
import com.jyroxa.app.data.repository.sanitizeLoaded
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.cancel
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File

class DownloadIdsTest {
    @get:Rule
    val temp = TemporaryFolder()
    private fun item(id: Long, url: String = "https://example.com/$id.bin", state: DownloadState = DownloadState.COMPLETED) =
        DownloadItem(id = id, url = url, outputFile = "/tmp/$id.bin", fileName = "$id.bin", state = state)

    @Test
    fun `v011 demo rows are dropped and duplicate ids collapse`() {
        val saved = listOf(
            item(1, "https://releases.ubuntu.com/24.04/ubuntu-24.04-desktop-amd64.iso", DownloadState.RUNNING),
            item(2, "https://static.rust-lang.org/dist/rust-1.80.0-x86_64-unknown-linux-gnu.tar.gz", DownloadState.RUNNING),
            item(1, "https://proof.ovh.net/files/10Mb.dat", DownloadState.RUNNING),
            item(1, "https://proof.ovh.net/files/10Mb.dat", DownloadState.RUNNING),
        )
        val cleaned = sanitizeLoaded(saved)
        assertEquals(1, cleaned.size)
        assertEquals("https://proof.ovh.net/files/10Mb.dat", cleaned[0].url)
        assertEquals(DownloadState.PAUSED, cleaned[0].state)
    }

    @Test
    fun `new ids never collide with saved ones`() {
        val saved = listOf(item(1), item(5_000))
        assertEquals(5_001L, nextDownloadId(saved, nowMs = 10))
        val id = nextDownloadId(saved, nowMs = 1_700_000_000_000)
        assertTrue(saved.none { it.id == id })
        assertEquals(42L, nextDownloadId(emptyList(), nowMs = 42))
    }

    @Test
    fun `restart recovery selects interrupted rows without reviving manual pauses`() {
        val legacy = listOf(
            item(1, state = DownloadState.RUNNING),
            item(2, state = DownloadState.STARTING),
            item(3, state = DownloadState.PAUSED),
            item(4, state = DownloadState.COMPLETED)
        )
        val loaded = sanitizeLoaded(Json.decodeFromString<List<DownloadItem>>(Json.encodeToString(legacy)))
        assertEquals(listOf(1L, 2L), interruptedDownloadIds(loaded))
        val reopened = sanitizeLoaded(Json.decodeFromString<List<DownloadItem>>(Json.encodeToString(loaded)))
        assertEquals(listOf(1L, 2L), interruptedDownloadIds(reopened))
        assertEquals(DownloadState.PAUSED, reopened[2].state)
        assertEquals(DownloadState.COMPLETED, reopened[3].state)
    }

    @Test
    fun `restart preserves an existing payload with no checkpoint`() {
        val payload = File(temp.root, "partial.bin")
        assertTrue(hasRestartCandidate(payload))
        payload.writeText("saved bytes")
        assertFalse(hasRestartCandidate(payload))
        File(temp.root, "partial.bin.jxstate").mkdir()
        assertFalse(hasRestartCandidate(payload))
        File(temp.root, "partial.bin.sgstate").writeText("validated by the native engine on resume")
        assertTrue(hasRestartCandidate(payload))
        assertEquals("saved bytes", payload.readText())
    }

    @Test
    fun failedRetryKeepsOriginalIdWhenEngineCannotStart() {
        val failed = item(92, "https://example.invalid/retry.bin", DownloadState.FAILED)
            .copy(createdAt = 1234L, outputFile = File(temp.root, "retry.bin").absolutePath)
        val storage = temp.newFile("downloads.json")
        storage.writeText(Json.encodeToString(listOf(failed)))
        val scope = CoroutineScope(Dispatchers.Default + Job())
        try {
            val repository = DownloadRepository(scope, storage)
            repository.retryDownload(failed.id)
            val retried = repository.downloads.value.single()
            assertEquals(failed.id, retried.id)
            assertEquals(failed.outputFile, retried.outputFile)
            assertEquals(failed.createdAt, retried.createdAt)
            assertEquals(DownloadState.FAILED, retried.state)
        } finally {
            scope.cancel()
        }
    }
}
