package com.jyroxa.app

import com.jyroxa.app.data.model.DownloadState
import com.jyroxa.app.data.repository.DownloadRepository
import com.jyroxa.app.native.JyroxaNative
import com.jyroxa.app.native.TransferEngine
import com.jyroxa.app.util.BatterySnapshot
import com.jyroxa.app.util.BatteryState
import com.jyroxa.app.util.NetworkState
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.MutableStateFlow
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File

private class BatteryTestEngine : TransferEngine {
    val states = mutableMapOf<Long, String>()
    val started = mutableListOf<String>()
    private var nextHandle = 0L

    override fun start(url: String, output: String, connections: Int): Long {
        started += output
        states[++nextHandle] = "running"
        return nextHandle
    }

    override fun pause(id: Long) = move(id, "paused")
    override fun resume(id: Long) = move(id, "running")
    override fun cancel(id: Long) = states.remove(id) != null
    override fun status(id: Long) = JyroxaNative.StatusPayload(id, states[id] ?: "unknown", 0L, 0L)

    private fun move(id: Long, to: String): Boolean {
        if (states[id] != "running" && states[id] != "paused") return false
        states[id] = to
        return true
    }
}

private class FakeBattery(initial: BatterySnapshot = BatterySnapshot(80, false)) : BatteryState {
    override val batteryState = MutableStateFlow(initial)
    override fun currentBatteryState() = batteryState.value
}

private class FakeNetworkState(unmetered: Boolean = true) : NetworkState {
    override val isUnmetered = MutableStateFlow(unmetered)
    override fun checkIsUnmetered() = isUnmetered.value
}

class BatterySchedulingTest {
    @get:Rule
    val temp = TemporaryFolder()

    private val scope = CoroutineScope(Dispatchers.Unconfined + Job())

    @After
    fun tearDown() {
        scope.cancel()
    }

    private fun newRepo(
        engine: BatteryTestEngine = BatteryTestEngine(),
        battery: FakeBattery = FakeBattery(),
        network: FakeNetworkState = FakeNetworkState(),
        storage: File = File(temp.root, "downloads.json")
    ): DownloadRepository = DownloadRepository(
        scope = scope,
        storageFile = storage,
        networkMonitor = network,
        engine = engine,
        persistDispatcher = Dispatchers.Unconfined,
        batteryMonitor = battery
    )

    @Test
    fun `low battery pauses running downloads as interrupted and charging resumes them`() {
        val battery = FakeBattery(BatterySnapshot(50, false))
        val repo = newRepo(battery = battery)
        repo.setBatteryPolicy(pauseOnLowBattery = true, lowBatteryThresholdPercent = 20, chargingOnly = false)

        val id = repo.startDownload("https://example.com/a.bin", File(temp.root, "a.bin").absolutePath)
        assertEquals(DownloadState.STARTING, repo.downloads.value.first { it.id == id }.state)

        battery.batteryState.value = BatterySnapshot(20, false)
        val paused = repo.downloads.value.first { it.id == id }
        assertEquals(DownloadState.PAUSED, paused.state)
        assertTrue(paused.interrupted)

        battery.batteryState.value = BatterySnapshot(20, true)
        val resumed = repo.downloads.value.first { it.id == id }
        assertEquals(DownloadState.RUNNING, resumed.state)
        assertFalse(resumed.interrupted)
    }

    @Test
    fun `chargingOnly pauses when unplugged and resumes on plug`() {
        val battery = FakeBattery(BatterySnapshot(80, true))
        val repo = newRepo(battery = battery)
        repo.setBatteryPolicy(pauseOnLowBattery = false, lowBatteryThresholdPercent = 20, chargingOnly = true)

        val id = repo.startDownload("https://example.com/b.bin", File(temp.root, "b.bin").absolutePath)
        assertEquals(DownloadState.STARTING, repo.downloads.value.first { it.id == id }.state)

        battery.batteryState.value = BatterySnapshot(80, false)
        val paused = repo.downloads.value.first { it.id == id }
        assertEquals(DownloadState.PAUSED, paused.state)
        assertTrue(paused.interrupted)

        battery.batteryState.value = BatterySnapshot(80, true)
        assertEquals(DownloadState.RUNNING, repo.downloads.value.first { it.id == id }.state)
    }

    @Test
    fun `manual pause is not auto-resumed when battery constraint clears`() {
        val battery = FakeBattery(BatterySnapshot(80, true))
        val repo = newRepo(battery = battery)
        repo.setBatteryPolicy(pauseOnLowBattery = false, lowBatteryThresholdPercent = 20, chargingOnly = true)

        val id = repo.startDownload("https://example.com/c.bin", File(temp.root, "c.bin").absolutePath)
        repo.pauseDownload(id, interrupted = false)
        assertEquals(DownloadState.PAUSED, repo.downloads.value.first { it.id == id }.state)

        battery.batteryState.value = BatterySnapshot(80, false)
        battery.batteryState.value = BatterySnapshot(80, true)
        assertEquals(DownloadState.PAUSED, repo.downloads.value.first { it.id == id }.state)
    }

    @Test
    fun `pauseAll withdraws auto resume`() {
        val battery = FakeBattery(BatterySnapshot(80, true))
        val repo = newRepo(battery = battery)
        repo.setBatteryPolicy(pauseOnLowBattery = false, lowBatteryThresholdPercent = 20, chargingOnly = true)

        val id = repo.startDownload("https://example.com/d.bin", File(temp.root, "d.bin").absolutePath)
        battery.batteryState.value = BatterySnapshot(80, false)
        assertTrue(repo.downloads.value.first { it.id == id }.interrupted)

        repo.pauseAll()
        assertFalse(repo.downloads.value.first { it.id == id }.interrupted)

        battery.batteryState.value = BatterySnapshot(80, true)
        assertEquals(DownloadState.PAUSED, repo.downloads.value.first { it.id == id }.state)
    }

    @Test
    fun `user resume while blocked stays paused interrupted and resumes later`() {
        val battery = FakeBattery(BatterySnapshot(15, false))
        val repo = newRepo(battery = battery)
        repo.setBatteryPolicy(pauseOnLowBattery = true, lowBatteryThresholdPercent = 20, chargingOnly = false)

        val id = repo.startDownload("https://example.com/e.bin", File(temp.root, "e.bin").absolutePath)
        assertEquals(DownloadState.PAUSED, repo.downloads.value.first { it.id == id }.state)
        assertTrue(repo.downloads.value.first { it.id == id }.interrupted)

        repo.pauseDownload(id, interrupted = false)
        assertFalse(repo.downloads.value.first { it.id == id }.interrupted)

        repo.resumeDownload(id)
        val afterUserResume = repo.downloads.value.first { it.id == id }
        assertEquals(DownloadState.PAUSED, afterUserResume.state)
        assertTrue(afterUserResume.interrupted)

        battery.batteryState.value = BatterySnapshot(15, true)
        assertEquals(DownloadState.RUNNING, repo.downloads.value.first { it.id == id }.state)
    }

    @Test
    fun `wifi and battery combined stay paused until both clear`() {
        val battery = FakeBattery(BatterySnapshot(80, true))
        val network = FakeNetworkState(unmetered = true)
        val repo = newRepo(battery = battery, network = network)
        repo.setWifiOnlyEnforced(true)
        repo.setBatteryPolicy(pauseOnLowBattery = false, lowBatteryThresholdPercent = 20, chargingOnly = true)

        val id = repo.startDownload("https://example.com/f.bin", File(temp.root, "f.bin").absolutePath)
        assertEquals(DownloadState.STARTING, repo.downloads.value.first { it.id == id }.state)

        network.isUnmetered.value = false
        battery.batteryState.value = BatterySnapshot(80, false)
        assertEquals(DownloadState.PAUSED, repo.downloads.value.first { it.id == id }.state)

        network.isUnmetered.value = true
        assertEquals(DownloadState.PAUSED, repo.downloads.value.first { it.id == id }.state)

        battery.batteryState.value = BatterySnapshot(80, true)
        assertEquals(DownloadState.RUNNING, repo.downloads.value.first { it.id == id }.state)
    }

    @Test
    fun `disabling toggle resumes waiting downloads`() {
        val battery = FakeBattery(BatterySnapshot(10, false))
        val repo = newRepo(battery = battery)
        repo.setBatteryPolicy(pauseOnLowBattery = true, lowBatteryThresholdPercent = 20, chargingOnly = false)

        val id = repo.startDownload("https://example.com/g.bin", File(temp.root, "g.bin").absolutePath)
        assertEquals(DownloadState.PAUSED, repo.downloads.value.first { it.id == id }.state)

        repo.setBatteryPolicy(pauseOnLowBattery = false, lowBatteryThresholdPercent = 20, chargingOnly = false)
        assertEquals(DownloadState.RUNNING, repo.downloads.value.first { it.id == id }.state)
    }

    @Test
    fun `process restart simulation with resumeInterruptedDownloads respects battery block`() {
        val storage = File(temp.root, "restart.json")
        val battery1 = FakeBattery(BatterySnapshot(80, true))
        val repo1 = newRepo(battery = battery1, storage = storage)
        repo1.setBatteryPolicy(pauseOnLowBattery = false, lowBatteryThresholdPercent = 20, chargingOnly = true)
        val id = repo1.startDownload("https://example.com/h.bin", File(temp.root, "h.bin").absolutePath)
        battery1.batteryState.value = BatterySnapshot(80, false)
        assertTrue(repo1.downloads.value.first { it.id == id }.interrupted)

        val engine2 = BatteryTestEngine()
        val battery2 = FakeBattery(BatterySnapshot(80, false))
        val repo2 = newRepo(engine = engine2, battery = battery2, storage = storage)
        repo2.setBatteryPolicy(pauseOnLowBattery = false, lowBatteryThresholdPercent = 20, chargingOnly = true)

        repo2.resumeInterruptedDownloads()
        assertTrue(engine2.started.isEmpty())
        assertEquals(DownloadState.PAUSED, repo2.downloads.value.first { it.id == id }.state)

        battery2.batteryState.value = BatterySnapshot(80, true)
        assertEquals(1, engine2.started.size)
        assertEquals(DownloadState.RUNNING, repo2.downloads.value.first { it.id == id }.state)
    }
}
