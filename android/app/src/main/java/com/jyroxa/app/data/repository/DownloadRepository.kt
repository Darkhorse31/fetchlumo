package com.jyroxa.app.data.repository

import android.util.Log
import com.jyroxa.app.data.model.DownloadItem
import com.jyroxa.app.data.model.DownloadState
import com.jyroxa.app.data.model.SegmentProgress
import com.jyroxa.app.data.model.SpeedSample
import com.jyroxa.app.native.JyroxaNative
import com.jyroxa.app.util.NetworkMonitor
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
    private val networkMonitor: NetworkMonitor? = null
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
    private val persistence = Mutex()
    @Volatile private var isWifiOnlyEnforced = false
    private var pollingJob: Job? = null

    init {
        loadPersistedDownloads()
        observeNetwork()
        startPollingLoop()
    }

    fun setWifiOnlyEnforced(enforced: Boolean) {
        isWifiOnlyEnforced = enforced
        checkWifiConstraints()
    }

    fun isCurrentlyMetered(): Boolean {
        return networkMonitor?.checkIsUnmetered() == false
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
                    } else if (pausedByWifiOnly.isNotEmpty()) {
                        // Resume downloads paused for Wi-Fi only
                        val toResume = pausedByWifiOnly.toList()
                        pausedByWifiOnly.clear()
                        toResume.forEach { id ->
                            resumeDownload(id)
                            Log.i(TAG, "Resumed download $id because unmetered network reconnected")
                        }
                    }
                }
            }
        }
    }

    private fun checkWifiConstraints() {
        if (isWifiOnlyEnforced && isCurrentlyMetered()) {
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
            try {
                val raw = file.readText()
                if (raw.isNotBlank()) {
                    val loaded = json.decodeFromString<List<DownloadItem>>(raw)
                    // Nothing is transferring after a restart, so RUNNING/STARTING becomes PAUSED.
                    _downloads.value = sanitizeLoaded(loaded)
                    Log.i(TAG, "Loaded ${loaded.size} downloads from cache")
                }
            } catch (e: Exception) {
                // Parser messages quote the input, which holds signed URLs: log only the type.
                Log.w(TAG, "Failed loading cached downloads: ${e.javaClass.simpleName}")
                // The next save replaces the cache, so keep the unreadable copy for recovery.
                runCatching { file.copyTo(File(file.path + ".corrupt"), overwrite = true) }
            }
        }
    }

    private fun persistDownloads() {
        val file = storageFile ?: return
        scope.launch(Dispatchers.IO) {
            persistence.withLock {
                try {
                    val data = json.encodeToString(_downloads.value)
                    val tempFile = File(file.parentFile, "${file.name}.tmp")
                    FileOutputStream(tempFile).use { out ->
                        out.write(data.toByteArray())
                        // Reach storage before the rename, so a power cut cannot leave an empty list.
                        out.fd.sync()
                    }
                    if (!tempFile.renameTo(file)) {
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
    private fun updateActiveDownloads() {
        val currentList = _downloads.value
        if (currentList.none { it.state.isRunning }) return

        val now = System.currentTimeMillis()
        val updated = currentList.map { item ->
            if (!item.state.isRunning) return@map item

            val handle = nativeHandles[item.id]
                ?: return@map item.copy(
                    state = DownloadState.PAUSED, speedBps = 0.0, etaSeconds = null, interrupted = true
                )
            val nativeStatus = JyroxaNative.status(handle)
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
        val handleId = JyroxaNative.start(url, outputFilePath, connections)
        val effectiveId = nextDownloadId(_downloads.value, System.currentTimeMillis())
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
        val handle = nativeHandles[id] ?: return
        if (!JyroxaNative.pause(handle)) return
        _downloads.value = _downloads.value.map { item ->
            if (item.id == id) {
                item.copy(state = DownloadState.PAUSED, speedBps = 0.0, interrupted = interrupted)
            } else item
        }
        persistDownloads()
    }

    @Synchronized
    fun resumeDownload(id: Long) {
        val item = _downloads.value.find { it.id == id } ?: return
        if (item.state.isRunning || item.state == DownloadState.COMPLETED) return
        if (isWifiOnlyEnforced && isCurrentlyMetered()) {
            pausedByWifiOnly.add(id)
            Log.w(TAG, "Cannot resume download $id: Wi-Fi only constraint active on metered network")
            return
        }

        pausedByWifiOnly.remove(id)
        val handle = nativeHandles[id]
        if (handle == null && item.interrupted && !hasRestartCandidate(File(item.outputFile))) {
            _downloads.value = _downloads.value.map {
                if (it.id == id) it.copy(errorMessage = RESUME_UNAVAILABLE) else it
            }
            persistDownloads()
            return
        }
        val resumed = if (handle != null) {
            JyroxaNative.resume(handle)
        } else {
            // Saved from an earlier run: the engine has no transfer for it, so start one.
            val newHandle = JyroxaNative.start(item.url, item.outputFile, item.connections)
            if (newHandle > 0) nativeHandles[id] = newHandle
            newHandle > 0
        }
        _downloads.value = _downloads.value.map { item ->
            if (item.id == id) {
                item.copy(
                    state = if (resumed) DownloadState.RUNNING else DownloadState.FAILED,
                    errorMessage = if (resumed) null else START_FAILED,
                    interrupted = false
                )
            } else item
        }
        persistDownloads()
    }

    @Synchronized
    fun resumeInterruptedDownloads() {
        interruptedDownloadIds(_downloads.value).forEach(::resumeDownload)
    }

    @Synchronized
    fun cancelDownload(id: Long) {
        pausedByWifiOnly.remove(id)
        ewmaSpeedMap.remove(id)
        nativeHandles.remove(id)?.let { JyroxaNative.cancel(it) }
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
        nativeHandles.remove(id)?.let { JyroxaNative.cancel(it) }
        ewmaSpeedMap.remove(id)
        resumeDownload(id)
    }

    @Synchronized
    fun deleteDownload(id: Long) {
        pausedByWifiOnly.remove(id)
        ewmaSpeedMap.remove(id)
        nativeHandles.remove(id)?.let { JyroxaNative.cancel(it) }
        _downloads.value = _downloads.value.filterNot { it.id == id }
        persistDownloads()
    }

    fun pauseAll() {
        _downloads.value.filter { it.state.isRunning }.forEach { pauseDownload(it.id) }
    }

    fun resumeAll() {
        if (isWifiOnlyEnforced && isCurrentlyMetered()) {
            Log.w(TAG, "Cannot resume all: Wi-Fi only constraint active on metered network")
            return
        }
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
