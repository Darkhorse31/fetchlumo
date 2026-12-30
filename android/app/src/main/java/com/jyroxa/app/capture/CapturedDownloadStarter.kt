package com.jyroxa.app.capture

import android.content.Context
import com.jyroxa.app.JyroxaApp
import com.jyroxa.app.data.model.DownloadCategory
import com.jyroxa.app.data.model.classifyDownloadCategory
import com.jyroxa.app.data.repository.UrlProber
import com.jyroxa.app.service.DownloadService
import java.io.File

object CapturedDownloadStarter {
    fun start(context: Context, app: JyroxaApp, url: String) {
        val settings = app.settings.value
        val fileName = UrlProber.sanitizeFileName(
            UrlProber.extractFileNameFromUrl(url).ifBlank { "download_${System.currentTimeMillis()}" }
        )
        var targetDir = File(settings.downloadDirectory)
        if (settings.autoCategorizeFolders) {
            val subfolder = subfolderFor(classifyDownloadCategory(fileName))
            if (subfolder.isNotEmpty()) {
                targetDir = File(targetDir, subfolder)
            }
        }
        if (!targetDir.exists()) {
            targetDir.mkdirs()
        }
        val dedupedName = UrlProber.deduplicateFileName(targetDir, fileName)
        val fullPath = File(targetDir, dedupedName).absolutePath
        app.downloadRepository.startDownload(
            url = url.trim(),
            outputFilePath = fullPath,
            connections = settings.defaultConnections
        )
        DownloadService.start(context)
    }

    private fun subfolderFor(category: DownloadCategory): String = when (category) {
        DownloadCategory.VIDEOS -> "Videos"
        DownloadCategory.AUDIO -> "Music"
        DownloadCategory.ARCHIVES -> "Archives"
        DownloadCategory.DOCUMENTS -> "Documents"
        DownloadCategory.IMAGES -> "Pictures"
        DownloadCategory.APPS -> "Apps"
        DownloadCategory.ALL, DownloadCategory.OTHER -> ""
    }
}
