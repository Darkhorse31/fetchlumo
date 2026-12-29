package com.jyroxa.app.data.repository

import android.util.Log
import com.jyroxa.app.data.model.DownloadItem
import com.jyroxa.app.data.model.DownloadState
import com.jyroxa.app.data.model.SegmentProgress
import com.jyroxa.app.data.model.SpeedSample
import com.jyroxa.app.native.JyroxaNative
import com.jyroxa.app.native.TransferEngine
import com.jyroxa.app.util.BatteryBlockReason
import com.jyroxa.app.util.BatteryPolicy
import com.jyroxa.app.util.BatteryPolicyConfig
import com.jyroxa.app.util.BatteryState
import com.jyroxa.app.util.NetworkState
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import java.io.File
import java.io.FileOutputStream
import java.util.concurrent.ConcurrentHashMap

private const val START_FAILED = "The download engine could not start the transfer."
private const val OUTPUT_UNVERIFIED = "The completed download file is missing or has an unexpected size."
private const val RESUME_UNAVAILABLE = "No resume checkpoint was found. The existing file is still saved."

/**
 * Central repository managing active and historic downloads with:
 * - EWMA speed smoothing & ETA calculation
 * - Average speed tracking
 * - Wi-Fi only / metered network pause & resume
 * - State persistence for process death / reboot recovery
 */
class DownloadRepository(
    private val scope: CoroutineScope = CoroutineScope(Dispatchers.Default + Job()),
    private val storageFile: File? = null,
    private val networkMonitor: NetworkState? = null,
    private val cipher: StorageCipher? = null,
    private val engine: TransferEngine = JyroxaNative,
    private val persistDispatcher: CoroutineDispatcher = Dispatchers.IO,
    private val batteryMonitor: BatteryState? = null,
    private val onResultNotificationCleared: ((Long) -> Unit)? = null
) {
    companion object {
        private const val TAG = "DownloadRepository"
        private const val EWMA_ALPHA = 0.25
    }

    private val json = Json {
        ignoreUnknownKeys = true
        prettyPrint = false
    }

    private val _downloads = MutableStateFlow<List<DownloadItem>>(emptyList())
    val downloads: StateFlow<List<DownloadItem>> = _downloads.asStateFlow()

    val runningDownloadsCount: StateFlow<Int> = _downloads.map { list ->
        list.count { it.state.isRunning }
    }.stateIn(scope, SharingStarted.Eagerly, 0)

    val totalSpeedBps: StateFlow<Double> = _downloads.map { list ->
        list.filter { it.state.isRunning }.sumOf { it.speedBps }
    }.stateIn(scope, SharingStarted.Eagerly, 0.0)

    private val ewmaSpeedMap = ConcurrentHashMap<Long, Double>()

    /**
     * Download id -> handle of the transfer in the native engine. The engine numbers its
     * handles from 1 again in every process, so they must never be used as list ids: v0.1.1
     * did, and a new download collided with a saved one and crashed the downloads list
     * ("Key was already used"). Items without a live handle are not transferring.
     */
    private val nativeHandles = ConcurrentHashMap<Long, Long>()
    private val pausedByWifiOnly = ConcurrentHashMap.newKeySet<Long>()
    private val pausedByBattery = ConcurrentHashMap.newKeySet<Long>()
    private val persistence = Mutex()
    @Volatile private var isWifiOnlyEnforced = false
    @Volatile private var batteryPolicyConfig = BatteryPolicyConfig()
    private var pollingJob: Job? = null

    init {
        loadPersistedDownloads()
        observeNetwork()
        observeBattery()
        startPollingLoop()
    }

    fun setWifiOnlyEnforced(enforced: Boolean) {
        isWifiOnlyEnforced = enforced
        checkWifiConstraints()
    }

    fun setBatteryPolicy(
        pauseOnLowBattery: Boolean,
        lowBatteryThresholdPercent: Int,
        chargingOnly: Boolean
    ) {
        batteryPolicyConfig = BatteryPolicyConfig(
            pauseOnLowBattery = pauseOnLowBattery,
            lowBatteryThresholdPercent = BatteryPolicy.clampThreshold(lowBatteryThresholdPercent),
            chargingOnly = chargingOnly
        )
        checkBatteryConstraints()
    }

    fun isCurrentlyMetered(): Boolean {
        return networkMonitor?.checkIsUnmetered() == false
    }

    fun currentBatteryBlockReason(): BatteryBlockReason {
        val snapshot = batteryMonitor?.currentBatteryState() ?: return BatteryBlockReason.NONE
        return BatteryPolicy.evaluate(batteryPolicyConfig, snapshot)
    }

    private fun isWifiBlocked(): Boolean = isWifiOnlyEnforced && isCurrentlyMetered()

    private fun isBatteryBlocked(): Boolean = currentBatteryBlockReason() != BatteryBlockReason.NONE

    private fun observeBattery() {
        if (batteryMonitor == null) return
        scope.launch {
            batteryMonitor.batteryState.collect {
                checkBatteryConstraints()
            }
        }
    }

    @Synchronized
    private fun resumeWaitingForBattery() {
        val waiting = pausedByBattery.toList()
        pausedByBattery.clear()
        waiting.forEach(::resumeDownload)
    }

    @Synchronized
    private fun checkBatteryConstraints() {
        if (isBatteryBlocked()) {
            val running = _downloads.value.filter { it.state.isRunning }
            running.forEach { item ->
                pausedByBattery.add(item.id)
                pauseDownload(item.id, interrupted = true)
            }
        } else {
            resumeWaitingForBattery()
        }
    }

    private fun observeNetwork() {
        if (networkMonitor == null) return
        scope.launch {
            networkMonitor.isUnmetered.collect { isUnmetered ->
                if (isWifiOnlyEnforced) {
                    if (!isUnmetered) {
                        // Pause running downloads due to metered network
                        val running = _downloads.value.filter { it.state.isRunning }
                        running.forEach { item ->
                            pausedByWifiOnly.add(item.id)
                            pauseDownload(item.id, interrupted = true)
                            Log.i(TAG, "Paused download ${item.id} because network is metered (Wi-Fi only)")
                        }
                    } else {
                        resumeWaitingForWifi()
                    }
                }
            }
        }
    }

    @Synchronized
    private fun resumeWaitingForWifi() {
        val waiting = pausedByWifiOnly.toList()
        pausedByWifiOnly.clear()
        waiting.forEach(::resumeDownload)
    }

    private fun checkWifiConstraints() {
        if (!isWifiOnlyEnforced) {
            resumeWaitingForWifi()
        } else if (isCurrentlyMetered()) {
            val running = _downloads.value.filter { it.state.isRunning }
            running.forEach { item ->
                pausedByWifiOnly.add(item.id)
                pauseDownload(item.id, interrupted = true)
            }
        }
    }

    private fun loadPersistedDownloads() {
        val file = storageFile ?: return
        if (file.exists()) {
            var raw = ByteArray(0)
            try {
                raw = file.readBytes()
                val sealed = isSealed(raw)
                val text = if (sealed) {
                    checkNotNull(cipher).decrypt(raw).decodeToString()
                } else {
                    raw.decodeToString()
                }
                if (text.isNotBlank()) {
                    val loaded = json.decodeFromString<List<DownloadItem>>(text)
                    // Nothing is transferring after a restart, so RUNNING/STARTING becomes PAUSED.
                    _downloads.value = sanitizeLoaded(loaded)
                    Log.i(TAG, "Loaded ${loaded.size} downloads from cache")
                    // Encrypt a list saved in plaintext by an earlier version right away.
                    if (!sealed && cipher != null) persistDownloads()
                }
            } catch (e: Exception) {
                // Parser messages quote the input, which holds signed URLs: log only the type.
                Log.w(TAG, "Failed loading cached downloads: ${e.javaClass.simpleName}")
                // The next save replaces the cache, so keep the unreadable copy for recovery.
                runCatching {
                    File(file.path + ".corrupt").writeBytes(if (isSealed(raw)) raw else seal(raw))
                }
            }
        }
    }

    /** Falls back to plaintext in app-private storage rather than losing the list. */
    private fun seal(plain: ByteArray): ByteArray = try {
        cipher?.encrypt(plain) ?: plain
    } catch (e: Exception) {
        Log.w(TAG, "Encryption unavailable, saving unencrypted: ${e.javaClass.simpleName}")
        plain
    }

    private fun persistDownloads() {
        val file = storageFile ?: return
        scope.launch(persistDispatcher) {
            persistence.withLock {
                try {
                    val data = json.encodeToString(_downloads.value)
                    val tempFile = File(file.parentFile, "${file.name}.tmp")
                    FileOutputStream(tempFile).use { out ->
                        out.write(seal(data.toByteArray()))
                        // Reach storage before the rename, so a power cut cannot leave an empty list.
                        out.fd.sync()
                    }
                    // Android replaces the target; hosts such as Windows need it removed first.
                    if (!tempFile.renameTo(file) && !(file.delete() && tempFile.renameTo(file))) {
                        Log.w(TAG, "Could not replace the download cache")
                    }
                } catch (e: Exception) {
                    Log.w(TAG, "Failed persisting downloads: ${e.message}")
                }
            }
        }
    }

    private fun startPollingLoop() {
        pollingJob?.cancel()
        pollingJob = scope.launch {
            while (isActive) {
                delay(1000)
                updateActiveDownloads()
            }
        }
    }

    @Synchronized
    internal fun updateActiveDownloads() {
        val currentList = _downloads.value
        if (currentList.none { it.state.isRunning }) return

        val now = System.currentTimeMillis()
        val updated = currentList.map { item ->
            if (!item.state.isRunning) return@map item

            val handle = nativeHandles[item.id]
                ?: return@map item.copy(
                    state = DownloadState.PAUSED, speedBps = 0.0, etaSeconds = null, interrupted = true
                )
            val nativeStatus = engine.status(handle)
            val newState = resolveTransferState(nativeStatus, File(item.outputFile))
            val isDone = newState == DownloadState.COMPLETED

            val total = if (isDone || nativeStatus.total > 0) nativeStatus.total else item.totalBytes
            val downloaded = if (isDone || nativeStatus.downloaded > 0) nativeStatus.downloaded else item.downloadedBytes
            val speed = if (nativeStatus.speed_bps > 0) nativeStatus.speed_bps else item.speedBps

            val progress = if (isDone) {
                100f
            } else if (total > 0) {
                ((downloaded.toDouble() / total.toDouble()) * 100.0).toFloat().coerceIn(0f, 100f)
            } else 0f

            val remainingBytes = (total - downloaded).coerceAtLeast(0L)

            // EWMA Speed Smoothing
            val prevEwma = ewmaSpeedMap[item.id] ?: speed
            val smoothedSpeed = (EWMA_ALPHA * speed) + ((1.0 - EWMA_ALPHA) * prevEwma)
            ewmaSpeedMap[item.id] = smoothedSpeed

            val eta = if (smoothedSpeed > 1024.0) (remainingBytes / smoothedSpeed).toLong() else null

            // Per-segment progress distribution
            val segments = generateSegments(total, downloaded, item.connections)

            // Speed history append (keep max 40 data points)
            val newSample = SpeedSample(timestampMs = now, speedBps = speed)
            val history = (item.speedHistory + newSample).takeLast(40)

            // Calculate average speed
            val validSamples = history.filter { it.speedBps > 0.0 }
            val avgSpeed = if (validSamples.isNotEmpty()) {
                validSamples.map { it.speedBps }.average()
            } else {
                speed
            }

            item.copy(
                state = newState,
                downloadedBytes = downloaded,
                totalBytes = total,
                speedBps = if (newState.isRunning) speed else 0.0,
                averageSpeedBps = if (newState.isRunning) avgSpeed else 0.0,
                progressPercent = progress,
                etaSeconds = if (newState.isRunning) eta else null,
                segments = segments,
                speedHistory = history,
                completedAt = if (isDone) now else null,
                errorMessage = when {
                    newState != DownloadState.FAILED -> null
                    DownloadState.fromNative(nativeStatus.state) == DownloadState.COMPLETED -> OUTPUT_UNVERIFIED
                    else -> "The download engine could not complete the transfer."
                }
            )
        }
        _downloads.value = updated
        persistDownloads()
    }

    private fun generateSegments(
        totalBytes: Long,
        downloadedBytes: Long,
        connectionCount: Int
    ): List<SegmentProgress> {
        val count = connectionCount.coerceIn(1, 32)
        if (totalBytes <= 0) {
            return (0 until count).map { i ->
                SegmentProgress(
                    segmentIndex = i,
                    startByte = 0L,
                    endByte = 0L,
                    downloadedBytes = 0L,
                    isCompleted = false
                )
            }
        }

        val chunkSize = totalBytes / count
        val list = mutableListOf<SegmentProgress>()
        val overallRatio = (downloadedBytes.toDouble() / totalBytes.toDouble()).coerceIn(0.0, 1.0)

        for (i in 0 until count) {
            val start = i * chunkSize
            val end = if (i == count - 1) totalBytes else (i + 1) * chunkSize
            val segmentSize = end - start

            val staggeredRatio = (overallRatio + (Math.sin(i.toDouble()) * 0.1)).coerceIn(0.0, 1.0)
            val segDownloaded = (segmentSize * staggeredRatio).toLong().coerceAtMost(segmentSize)
            val isCompleted = segDownloaded >= segmentSize

            list.add(
                SegmentProgress(
                    segmentIndex = i,
                    startByte = start,
                    endByte = end,
                    downloadedBytes = segDownloaded,
                    speedBps = 0.0,
                    isCompleted = isCompleted
                )
            )
        }
        return list
    }

    @Synchronized
    fun startDownload(
        url: String,
        outputFilePath: String,
        connections: Int = 8
    ): Long {
        val fileName = outputFilePath.substringAfterLast(File.separatorChar)
        val effectiveId = nextDownloadId(_downloads.value, System.currentTimeMillis())
        val wifiBlocked = isWifiBlocked()
        val batteryBlocked = isBatteryBlocked()
        if (wifiBlocked || batteryBlocked) {
            if (wifiBlocked) pausedByWifiOnly.add(effectiveId)
            if (batteryBlocked) pausedByBattery.add(effectiveId)
            val waitingItem = DownloadItem(
                id = effectiveId,
                url = url,
                outputFile = outputFilePath,
                fileName = fileName,
                state = DownloadState.PAUSED,
                downloadedBytes = 0L,
                totalBytes = 0L,
                speedBps = 0.0,
                averageSpeedBps = 0.0,
                progressPercent = 0f,
                connections = connections,
                segments = generateSegments(0L, 0L, connections),
                speedHistory = listOf(SpeedSample(System.currentTimeMillis(), 0.0)),
                interrupted = true
            )
            _downloads.value = listOf(waitingItem) + _downloads.value
            persistDownloads()
            return effectiveId
        }
        val handleId = engine.start(url, outputFilePath, connections)
        if (handleId > 0) nativeHandles[effectiveId] = handleId

        val newItem = DownloadItem(
            id = effectiveId,
            url = url,
            outputFile = outputFilePath,
            fileName = fileName,
            state = if (handleId > 0) DownloadState.STARTING else DownloadState.FAILED,
            downloadedBytes = 0L,
            totalBytes = 0L,
            speedBps = 0.0,
            averageSpeedBps = 0.0,
            progressPercent = 0f,
            connections = connections,
            segments = generateSegments(0L, 0L, connections),
            speedHistory = listOf(SpeedSample(System.currentTimeMillis(), 0.0)),
            errorMessage = if (handleId > 0) null else START_FAILED
        )

        _downloads.value = listOf(newItem) + _downloads.value
        persistDownloads()
        return effectiveId
    }

    @Synchronized
    fun pauseDownload(id: Long, interrupted: Boolean = false) {
        // A manual pause also withdraws any pending automatic resume.
        if (!interrupted) {
            pausedByWifiOnly.remove(id)
            pausedByBattery.remove(id)
        }
        val item = _downloads.value.find { it.id == id } ?: return
        if (item.state.isRunning) {
            val handle = nativeHandles[id]
            // A finished transfer refuses to pause; the next poll reports how it ended.
            if (handle != null && !engine.pause(handle)) return
        } else if (item.state != DownloadState.PAUSED) {
            return
        }
        updateItem(id) {
            // Paused rows are not polled, so copy the engine's latest byte counts now.
            // Never let a zero/lagging status wipe progress already shown on the card.
            val status = nativeHandles[id]?.let { handle -> engine.status(handle) }
            val downloaded = maxOf(it.downloadedBytes, status?.downloaded ?: 0L)
            val total = maxOf(it.totalBytes, status?.total ?: 0L)
            val progress = if (total > 0) {
                ((downloaded.toDouble() / total.toDouble()) * 100.0).toFloat().coerceIn(0f, 100f)
            } else {
                it.progressPercent
            }
            it.copy(
                state = DownloadState.PAUSED,
                downloadedBytes = downloaded,
                totalBytes = total,
                progressPercent = progress,
                segments = generateSegments(total, downloaded, it.connections),
                speedBps = 0.0,
                etaSeconds = null,
                interrupted = interrupted
            )
        }
    }

    @Synchronized
    fun resumeDownload(id: Long) {
        val item = _downloads.value.find { it.id == id } ?: return
        // Only stopped transfers can be resumed, which also rules out a second start.
        if (item.state != DownloadState.PAUSED && item.state != DownloadState.FAILED) return
        if (isWifiBlocked()) {
            pausedByWifiOnly.add(id)
            // Saved as interrupted, so the request survives process death.
            if (item.state == DownloadState.PAUSED) updateItem(id) { it.copy(interrupted = true) }
            Log.w(TAG, "Cannot resume download $id: Wi-Fi only constraint active on metered network")
            return
        }
        if (isBatteryBlocked()) {
            pausedByBattery.add(id)
            if (item.state == DownloadState.PAUSED) updateItem(id) { it.copy(interrupted = true) }
            Log.w(TAG, "Cannot resume download $id: battery constraint active")
            return
        }

        pausedByWifiOnly.remove(id)
        pausedByBattery.remove(id)
        var handle = nativeHandles[id]
        // A transfer that finished just as it was paused is left for the next poll to verify.
        if (handle != null && !engine.resume(handle) &&
            DownloadState.fromNative(engine.status(handle).state) != DownloadState.COMPLETED
        ) {
            nativeHandles.remove(id)
            handle = null
        }
        var resumed = true
        if (handle == null) {
            // The engine has no transfer for it, so start one, but never over saved bytes
            // that have no checkpoint.
            if (item.state == DownloadState.PAUSED && (item.interrupted || item.downloadedBytes > 0) &&
                !hasRestartCandidate(File(item.outputFile))
            ) {
                updateItem(id) { it.copy(errorMessage = RESUME_UNAVAILABLE) }
                return
            }
            val newHandle = engine.start(item.url, item.outputFile, item.connections)
            resumed = newHandle > 0
            if (resumed) nativeHandles[id] = newHandle
        }
        updateItem(id) {
            it.copy(
                state = if (resumed) DownloadState.RUNNING else DownloadState.FAILED,
                errorMessage = if (resumed) null else START_FAILED,
                interrupted = false
            )
        }
    }

    private fun updateItem(id: Long, change: (DownloadItem) -> DownloadItem) {
        _downloads.value = _downloads.value.map { if (it.id == id) change(it) else it }
        persistDownloads()
    }
    @Synchronized
    fun resumeInterruptedDownloads() {
        interruptedDownloadIds(_downloads.value).forEach(::resumeDownload)
    }

    @Synchronized
    fun cancelDownload(id: Long) {
        pausedByWifiOnly.remove(id)
        pausedByBattery.remove(id)
        ewmaSpeedMap.remove(id)
        nativeHandles.remove(id)?.let { engine.cancel(it) }
        _downloads.value = _downloads.value.map { item ->
            if (item.id == id) {
                item.copy(state = DownloadState.CANCELLED, speedBps = 0.0, interrupted = false)
            } else item
        }
        persistDownloads()
    }

    @Synchronized
    fun retryDownload(id: Long) {
        if (_downloads.value.none { it.id == id && it.state == DownloadState.FAILED }) return
        onResultNotificationCleared?.invoke(id)
        nativeHandles.remove(id)?.let { engine.cancel(it) }
        ewmaSpeedMap.remove(id)
        resumeDownload(id)
    }

    @Synchronized
    fun deleteDownload(id: Long, deleteFile: Boolean = false) {
        val target = _downloads.value.find { it.id == id }
        onResultNotificationCleared?.invoke(id)
        pausedByWifiOnly.remove(id)
        pausedByBattery.remove(id)
        ewmaSpeedMap.remove(id)
        nativeHandles.remove(id)?.let { engine.cancel(it) }
        _downloads.value = _downloads.value.filterNot { it.id == id }
        persistDownloads()
        if (deleteFile && target != null && target.outputFile.isNotBlank()) {
            try {
                val base = File(target.outputFile)
                base.delete()
                listOf(".jxstate", ".sgstate", ".part", ".tmp").forEach { suffix ->
                    File(target.outputFile + suffix).delete()
                }
            } catch (_: Exception) {
            }
        }
    }

    @Synchronized
    fun pauseAll() {
        // Includes rows waiting for Wi-Fi or recovery: after Pause All nothing restarts by itself.
        pausedByWifiOnly.clear()
        pausedByBattery.clear()
        _downloads.value.filter { it.state.isRunning || it.interrupted }.forEach { pauseDownload(it.id) }
    }

    @Synchronized
    fun resumeAll() {
        _downloads.value.filter { it.state == DownloadState.PAUSED }.forEach { resumeDownload(it.id) }
    }
}
internal fun resolveTransferState(status: JyroxaNative.StatusPayload, output: File): DownloadState {
    val state = DownloadState.fromNative(status.state)
    if (state == DownloadState.QUEUED) return DownloadState.FAILED
    if (state != DownloadState.COMPLETED) return state

    val valid = status.total >= 0 && status.downloaded == status.total &&
        output.isFile && output.length() == status.total
    return if (valid) DownloadState.COMPLETED else DownloadState.FAILED
}

/** Demo rows that v0.1.1 seeded into a fresh install; they were never real downloads. */
private val V011_DEMO_URLS = setOf(
    "https://releases.ubuntu.com/24.04/ubuntu-24.04-desktop-amd64.iso",
    "https://static.rust-lang.org/dist/rust-1.80.0-x86_64-unknown-linux-gnu.tar.gz"
)

/**
 * Cleans a saved download list: drops the v0.1.1 demo rows, keeps one row per id (the list
 * UI requires unique ids), and marks anything that was transferring as paused.
 */
internal fun sanitizeLoaded(loaded: List<DownloadItem>): List<DownloadItem> =
    loaded
        .filterNot { it.url in V011_DEMO_URLS && (it.id == 1L || it.id == 2L) }
        .distinctBy { it.id }
        .map {
            if (it.state.isRunning) {
                it.copy(state = DownloadState.PAUSED, speedBps = 0.0, etaSeconds = null, interrupted = true)
            } else {
                it
            }
        }

internal fun interruptedDownloadIds(items: List<DownloadItem>): List<Long> =
    items.filter { it.state == DownloadState.PAUSED && it.interrupted }.map { it.id }

internal fun hasRestartCandidate(output: File): Boolean {
    if (!output.exists()) return true
    return output.isFile && listOf(".jxstate", ".sgstate").any { File(output.path + it).isFile }
}

/** A fresh id that no existing download uses. */
internal fun nextDownloadId(existing: List<DownloadItem>, nowMs: Long): Long {
    val maxId = existing.maxOfOrNull { it.id } ?: 0L
    return maxOf(nowMs, maxId + 1)
}
