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
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File

/** Behaves like the native registry: handles are per process and finished ones refuse control. */
private class FakeEngine : TransferEngine {
    val states = mutableMapOf<Long, String>()
    val started = mutableListOf<String>()
    var downloaded = 0L
    var total = 0L
    private var nextHandle = 0L

    override fun start(url: String, output: String, connections: Int): Long {
        started += output
        states[++nextHandle] = "running"
        return nextHandle
    }

    override fun pause(id: Long) = move(id, "paused")
    override fun resume(id: Long) = move(id, "running")
    override fun cancel(id: Long) = states.remove(id) != null
    override fun status(id: Long) =
        JyroxaNative.StatusPayload(id, states[id] ?: "unknown", downloaded, total)

    private fun move(id: Long, to: String): Boolean {
        if (states[id] != "running" && states[id] != "paused") return false
        states[id] = to
        return true
    }
}

private class FakeNetwork : NetworkState {
    override val isUnmetered = MutableStateFlow(true)
    override fun checkIsUnmetered() = isUnmetered.value
}

class PauseResumeTest {
    @get:Rule
    val temp = TemporaryFolder()

    private val scopes = mutableListOf<CoroutineScope>()

    @After
    fun stopRepositories() = scopes.forEach { it.cancel() }

    private fun storage() = File(temp.root, "downloads_cache.json")

    /** One per simulated process. Unconfined makes saves and network changes synchronous. */
    private fun repository(engine: FakeEngine, network: NetworkState? = null): DownloadRepository {
        val scope = CoroutineScope(Dispatchers.Unconfined + Job()).also { scopes += it }
        return DownloadRepository(scope, storage(), network, engine = engine, persistDispatcher = Dispatchers.Unconfined)
    }

    private fun DownloadRepository.add(name: String) =
        startDownload("https://example.com/$name", File(temp.root, name).absolutePath)

    private fun DownloadRepository.row(id: Long) = downloads.value.single { it.id == id }

    private fun DownloadRepository.states(vararg ids: Long) = ids.map { row(it).state }

    /** Half a transfer on disk with its checkpoint, saved as the engine would leave it. */
    private fun savePartial(name: String) {
        File(temp.root, name).writeText("partial")
        File(temp.root, "$name.jxstate").writeText("checkpoint")
    }

    @Test
    fun perItemPauseAndResumeReuseTheLiveTransfer() {
        val engine = FakeEngine()
        val repo = repository(engine)
        val a = repo.add("a.bin")
        val b = repo.add("b.bin")

        repo.pauseDownload(a)
        repo.pauseDownload(a)
        assertEquals(listOf(DownloadState.PAUSED, DownloadState.STARTING), repo.states(a, b))
        assertEquals(false, repo.row(a).interrupted)

        repo.resumeDownload(a)
        repo.resumeDownload(a)
        assertEquals(DownloadState.RUNNING, repo.row(a).state)
        assertEquals("running", engine.states[1L])
        assertEquals(2, engine.started.size)
    }

    @Test
    fun pausedCardKeepsDownloadedBytesAfterTheEngineHasProgress() {
        val engine = FakeEngine()
        val repo = repository(engine)
        val id = repo.add("a.bin")
        engine.states[1L] = "running"
        engine.total = 48L * 1024 * 1024
        engine.downloaded = 0
        repo.updateActiveDownloads() // Size is known before the first byte count arrives.
        assertEquals("0 B", repo.row(id).formattedDownloaded)
        assertEquals("48.00 MB", repo.row(id).formattedTotal)

        engine.downloaded = 12L * 1024 * 1024
        repo.pauseDownload(id)

        assertEquals(DownloadState.PAUSED, repo.row(id).state)
        assertEquals(engine.downloaded, repo.row(id).downloadedBytes)
        assertEquals("12.00 MB", repo.row(id).formattedDownloaded)
        assertEquals("48.00 MB", repo.row(id).formattedTotal)
        assertEquals(25f, repo.row(id).progressPercent, 0f)
    }

    @Test
    fun pauseAllAndResumeAllMoveEveryUnfinishedTransfer() {
        val engine = FakeEngine()
        val repo = repository(engine)
        val a = repo.add("a.bin")
        val b = repo.add("b.bin")
        val gone = repo.add("c.bin")
        repo.cancelDownload(gone)

        repo.pauseAll()
        assertEquals(
            listOf(DownloadState.PAUSED, DownloadState.PAUSED, DownloadState.CANCELLED),
            repo.states(a, b, gone)
        )
        repo.resumeAll()
        repo.resumeAll()
        repo.resumeDownload(gone)
        assertEquals(
            listOf(DownloadState.RUNNING, DownloadState.RUNNING, DownloadState.CANCELLED),
            repo.states(a, b, gone)
        )
        assertEquals(3, engine.started.size)
    }

    @Test
    fun manualPauseSurvivesRestartAndResumesFromSavedProgressOnce() {
        val before = FakeEngine()
        val first = repository(before)
        val id = first.add("a.bin")
        before.states[1L] = "running"
        before.downloaded = 50
        before.total = 100
        first.updateActiveDownloads()
        savePartial("a.bin")
        first.pauseDownload(id)

        val after = FakeEngine()
        val second = repository(after)
        second.resumeInterruptedDownloads()
        assertEquals(DownloadState.PAUSED, second.row(id).state)
        assertEquals(0, after.started.size)

        second.resumeDownload(id)
        second.resumeDownload(id)
        second.resumeInterruptedDownloads()
        second.updateActiveDownloads() // The new transfer has not reported bytes yet.
        assertEquals(listOf(File(temp.root, "a.bin").absolutePath), after.started)
        assertEquals(50L, second.row(id).downloadedBytes)
        assertEquals(50f, second.row(id).progressPercent, 0f)
    }

    @Test
    fun processDeathWhileRunningIsRecoveredExactlyOnce() {
        val id = repository(FakeEngine()).add("a.bin")

        val engine = FakeEngine()
        val repo = repository(engine)
        assertEquals(DownloadState.PAUSED, repo.row(id).state)
        assertEquals(true, repo.row(id).interrupted)
        repo.resumeInterruptedDownloads() // sticky service restart
        repo.resumeInterruptedDownloads() // boot worker
        assertEquals(1, engine.started.size)
        assertEquals(DownloadState.RUNNING, repo.row(id).state)
    }

    @Test
    fun pauseAllCancelsPendingRecovery() {
        val id = repository(FakeEngine()).add("a.bin")
        val repo = repository(FakeEngine())
        repo.pauseAll()
        assertEquals(false, repo.row(id).interrupted)

        val engine = FakeEngine()
        repository(engine).resumeInterruptedDownloads()
        assertEquals(0, engine.started.size)
    }

    @Test
    fun savedBytesWithoutACheckpointAreNeverOverwritten() {
        val payload = File(temp.root, "a.bin").apply { writeText("saved bytes") }
        val paused = DownloadItem(
            id = 7, url = "https://example.com/a.bin", outputFile = payload.absolutePath, fileName = "a.bin",
            state = DownloadState.PAUSED, downloadedBytes = 11, totalBytes = 100
        )
        storage().writeText(Json.encodeToString(listOf(paused)))
        val engine = FakeEngine()
        val repo = repository(engine)

        repo.resumeDownload(7)
        assertEquals(DownloadState.PAUSED, repo.row(7).state)
        assertNotNull(repo.row(7).errorMessage)
        assertEquals(0, engine.started.size)
        assertEquals("saved bytes", payload.readText())
    }

    @Test
    fun transferThatFinishedWhilePausingIsCompletedNotFailed() {
        val engine = FakeEngine()
        val repo = repository(engine)
        val id = repo.add("a.bin")
        repo.pauseDownload(id)
        File(temp.root, "a.bin").writeText("done")
        engine.states[1L] = "completed"
        engine.downloaded = 4
        engine.total = 4

        repo.resumeDownload(id)
        repo.updateActiveDownloads()
        assertEquals(DownloadState.COMPLETED, repo.row(id).state)
        assertNull(repo.row(id).errorMessage)
        assertEquals(1, engine.started.size)
    }

    @Test
    fun resumeAfterTheEngineDroppedThePausedTransferStartsItAgain() {
        val engine = FakeEngine()
        val repo = repository(engine)
        val id = repo.add("a.bin")
        repo.pauseDownload(id)
        engine.states[1L] = "failed: connection reset"

        repo.resumeDownload(id)
        assertEquals(DownloadState.RUNNING, repo.row(id).state)
        assertEquals(2, engine.started.size)
    }

    @Test
    fun wifiOnlyPausesAndResumesByItself() {
        val engine = FakeEngine()
        val network = FakeNetwork()
        val repo = repository(engine, network)
        repo.setWifiOnlyEnforced(true)
        val id = repo.add("a.bin")

        network.isUnmetered.value = false
        assertEquals(DownloadState.PAUSED, repo.row(id).state)
        assertEquals(true, repo.row(id).interrupted)
        network.isUnmetered.value = true
        assertEquals(DownloadState.RUNNING, repo.row(id).state)
        assertEquals(1, engine.started.size)
    }

    @Test
    fun manualPauseWhileWaitingForWifiStaysPaused() {
        val network = FakeNetwork()
        val repo = repository(FakeEngine(), network)
        repo.setWifiOnlyEnforced(true)
        val a = repo.add("a.bin")
        val b = repo.add("b.bin")
        network.isUnmetered.value = false

        repo.pauseDownload(a)
        repo.pauseAll()
        network.isUnmetered.value = true
        assertEquals(listOf(DownloadState.PAUSED, DownloadState.PAUSED), repo.states(a, b))
    }

    @Test
    fun resumeAllOnMeteredNetworkWaitsForWifiOrForTheSettingToBeTurnedOff() {
        val network = FakeNetwork()
        val repo = repository(FakeEngine(), network)
        repo.setWifiOnlyEnforced(true)
        val id = repo.add("a.bin")
        repo.pauseAll()
        network.isUnmetered.value = false

        repo.resumeAll()
        assertEquals(DownloadState.PAUSED, repo.row(id).state)
        assertEquals(true, repo.row(id).interrupted)
        repo.setWifiOnlyEnforced(false)
        assertEquals(DownloadState.RUNNING, repo.row(id).state)
    }
}
