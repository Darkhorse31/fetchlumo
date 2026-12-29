package com.jyroxa.app

import android.app.Application
import android.os.Environment
import android.util.Log
import com.jyroxa.app.data.model.AppSettings
import com.jyroxa.app.data.repository.AesGcmStorageCipher
import com.jyroxa.app.data.repository.DownloadRepository
import com.jyroxa.app.data.repository.LinkProbeRepository
import com.jyroxa.app.data.repository.androidKeystoreKey
import com.jyroxa.app.service.DownloadService
import com.jyroxa.app.util.BatteryMonitor
import com.jyroxa.app.util.NetworkMonitor
import com.jyroxa.app.service.ResultNotificationHelper
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import java.io.File

class JyroxaApp : Application() {

    val appScope = CoroutineScope(SupervisorJob() + Dispatchers.Default)

    lateinit var networkMonitor: NetworkMonitor
        private set

    lateinit var batteryMonitor: BatteryMonitor
        private set

    lateinit var downloadRepository: DownloadRepository
        private set

    lateinit var linkProbeRepository: LinkProbeRepository
        private set

    private val json = Json { ignoreUnknownKeys = true }
    private val _settings = MutableStateFlow(AppSettings())
    val settings: StateFlow<AppSettings> = _settings.asStateFlow()

    private val settingsFile: File by lazy { File(filesDir, "settings.json") }
    private val cacheFile: File by lazy { File(filesDir, "downloads_cache.json") }

    override fun onCreate() {
        super.onCreate()
        instance = this

        networkMonitor = NetworkMonitor(this)
        batteryMonitor = BatteryMonitor(this)

        loadSettings()

        downloadRepository = DownloadRepository(
            scope = appScope,
            storageFile = cacheFile,
            networkMonitor = networkMonitor,
            cipher = AesGcmStorageCipher(::androidKeystoreKey),
            batteryMonitor = batteryMonitor,
            onResultNotificationCleared = { id -> DownloadService.cancelResultNotification(this, id) }
        )
        downloadRepository.setWifiOnlyEnforced(_settings.value.wifiOnly)
        downloadRepository.setBatteryPolicy(
            pauseOnLowBattery = _settings.value.pauseOnLowBattery,
            lowBatteryThresholdPercent = _settings.value.lowBatteryThresholdPercent,
            chargingOnly = _settings.value.chargingOnly
        )

        linkProbeRepository = LinkProbeRepository()
    }

    private fun loadSettings() {
        var loaded: AppSettings? = null
        if (settingsFile.exists()) {
            try {
                val content = settingsFile.readText()
                if (content.isNotBlank()) {
                    loaded = json.decodeFromString<AppSettings>(content)
                }
            } catch (e: Exception) {
                Log.w("JyroxaApp", "Failed reading settings file: ${e.message}")
            }
        }

        // The directory name is a storage identity shared with older installations.
        val baseDownloadDir = try {
            val publicDir = Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS)
            val appSub = File(publicDir, DOWNLOAD_DIRECTORY_NAME)
            if (!appSub.exists()) appSub.mkdirs()
            appSub.absolutePath
        } catch (_: Exception) {
            getExternalFilesDir(null)?.resolve(DOWNLOAD_DIRECTORY_NAME)?.absolutePath
                ?: "/storage/emulated/0/Download/$DOWNLOAD_DIRECTORY_NAME"
        }

        _settings.value = (loaded ?: AppSettings()).copy(
            downloadDirectory = loaded?.downloadDirectory?.ifBlank { baseDownloadDir } ?: baseDownloadDir
        )
    }

    fun updateSettings(newSettings: AppSettings) {
        val previousSettings = _settings.value
        _settings.value = newSettings
        ResultNotificationHelper.syncExistingResultNotifications(
            context = this,
            downloads = downloadRepository.downloads.value,
            previousSettings = previousSettings,
            newSettings = newSettings
        )
        downloadRepository.setWifiOnlyEnforced(newSettings.wifiOnly)
        downloadRepository.setBatteryPolicy(
            pauseOnLowBattery = newSettings.pauseOnLowBattery,
            lowBatteryThresholdPercent = newSettings.lowBatteryThresholdPercent,
            chargingOnly = newSettings.chargingOnly
        )
        appScope.launch(Dispatchers.IO) {
            try {
                settingsFile.writeText(json.encodeToString(newSettings))
            } catch (e: Exception) {
                Log.w("JyroxaApp", "Failed saving settings: ${e.message}")
            }
        }
    }

    companion object {
        private const val DOWNLOAD_DIRECTORY_NAME = "Fetchlumo"
        lateinit var instance: JyroxaApp
            private set
    }
}
