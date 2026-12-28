package com.jyroxa.app

import com.jyroxa.app.data.model.DownloadItem
import com.jyroxa.app.data.model.DownloadState
import com.jyroxa.app.data.repository.DownloadRepository
import com.jyroxa.app.native.JyroxaNative
import com.jyroxa.app.native.TransferEngine
import com.jyroxa.app.util.NetworkState
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.MutableStateFlow
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File

private class DeleteTestEngine : TransferEngine {
    val states = mutableMapOf<Long, String>()
    val cancelled = mutableListOf<Long>()
    private var nextHandle = 0L

    override fun start(url: String, output: String, connections: Int): Long {
        states[++nextHandle] = "running"
        return nextHandle
    }

    override fun pause(id: Long) = move(id, "paused")
    override fun resume(id: Long) = move(id, "running")
    override fun cancel(id: Long): Boolean {
        cancelled += id
        return states.remove(id) != null
    }

    override fun status(id: Long) =
        JyroxaNative.StatusPayload(id, states[id] ?: "unknown", 0L, 100L)

    private fun move(id: Long, to: String): Boolean {
        if (states[id] != "running" && states[id] != "paused") return false
        states[id] = to
        return true
    }
}

private class DeleteTestNetwork : NetworkState {
    override val isUnmetered = MutableStateFlow(true)
    override fun checkIsUnmetered() = isUnmetered.value
}

class DeleteDownloadTest {
    @get:Rule
    val temp = TemporaryFolder()

    private val scopes = mutableListOf<CoroutineScope>()

    @After
    fun tearDown() {
        scopes.forEach { it.cancel() }
    }

    private fun newRepo(engine: TransferEngine, storageFile: File): DownloadRepository {
        val scope = CoroutineScope(Dispatchers.Unconfined + Job())
        scopes += scope
        return DownloadRepository(
            scope,
            storageFile,
            DeleteTestNetwork(),
            engine = engine,
            persistDispatcher = Dispatchers.Unconfined
        )
    }

    private fun storageFile(name: String = "downloads_cache.json") = File(temp.root, name)

    @Test
    fun deleteActiveDownloadCancelsHandleAndRemovesEntry() {
        val engine = DeleteTestEngine()
        val repo = newRepo(engine, storageFile())
        val out = File(temp.root, "active.bin").apply { writeBytes(byteArrayOf(1, 2, 3)) }
        val id = repo.startDownload("https://example.com/active.bin", out.absolutePath, 4)

        repo.deleteDownload(id, deleteFile = false)

        assertNull(repo.downloads.value.find { it.id == id })
        assertTrue(engine.cancelled.isNotEmpty())
        assertTrue(out.exists())
    }

    @Test
    fun deletePausedDownloadWithDeleteFileRemovesOutputAndSidecars() {
        val engine = DeleteTestEngine()
        val repo = newRepo(engine, storageFile())
        val out = File(temp.root, "paused.bin").apply { writeBytes(byteArrayOf(1, 2, 3)) }
        val jx = File(out.absolutePath + ".jxstate").apply { writeText("state") }
        val sg = File(out.absolutePath + ".sgstate").apply { writeText("state") }
        val id = repo.startDownload("https://example.com/paused.bin", out.absolutePath, 4)
        repo.pauseDownload(id)

        repo.deleteDownload(id, deleteFile = true)

        assertNull(repo.downloads.value.find { it.id == id })
        assertFalse(out.exists())
        assertFalse(jx.exists())
        assertFalse(sg.exists())
    }

    @Test
    fun deleteCompletedDownloadRemovesEntryOnlyWhenDeleteFileFalse() {
        val engine = DeleteTestEngine()
        val repo = newRepo(engine, storageFile())
        val out = File(temp.root, "done.bin").apply { writeBytes(byteArrayOf(1, 2, 3)) }
        val id = repo.startDownload("https://example.com/done.bin", out.absolutePath, 1)
        repo.pauseDownload(id)

        repo.deleteDownload(id, deleteFile = false)

        assertNull(repo.downloads.value.find { it.id == id })
        assertTrue(out.exists())
    }

    @Test
    fun deleteOneItemDoesNotAffectOthersAndPersists() {
        val engine = DeleteTestEngine()
        val storage = storageFile("persist_cache.json")
        val repo1 = newRepo(engine, storage)
        val out1 = File(temp.root, "one.bin").apply { writeBytes(byteArrayOf(1)) }
        val out2 = File(temp.root, "two.bin").apply { writeBytes(byteArrayOf(2)) }
        val firstId = repo1.startDownload("https://example.com/one.bin", out1.absolutePath, 2)
        val secondId = repo1.startDownload("https://example.com/two.bin", out2.absolutePath, 2)

        repo1.deleteDownload(firstId, deleteFile = true)

        assertEquals(1, repo1.downloads.value.size)
        assertEquals(secondId, repo1.downloads.value.first().id)
        assertFalse(out1.exists())
        assertTrue(out2.exists())

        val repo2 = newRepo(DeleteTestEngine(), storage)
        assertEquals(1, repo2.downloads.value.size)
        assertEquals(secondId, repo2.downloads.value.first().id)
    }
}
