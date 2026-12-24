package com.jyroxa.app

import com.jyroxa.app.data.model.DownloadCategory
import com.jyroxa.app.data.model.DownloadItem
import com.jyroxa.app.data.model.DownloadState
import com.jyroxa.app.data.model.classifyDownloadCategory
import com.jyroxa.app.data.model.filterDownloads
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class DownloadCategoryTest {

    private fun item(
        id: Long,
        fileName: String,
        state: DownloadState
    ) = DownloadItem(
        id = id,
        url = "https://example.com/$fileName",
        outputFile = "/tmp/$fileName",
        fileName = fileName,
        state = state
    )

    @Test
    fun classifiesCommonExtensions() {
        assertEquals(DownloadCategory.VIDEOS, classifyDownloadCategory("clip.mp4"))
        assertEquals(DownloadCategory.AUDIO, classifyDownloadCategory("track.mp3"))
        assertEquals(DownloadCategory.ARCHIVES, classifyDownloadCategory("bundle.zip"))
        assertEquals(DownloadCategory.DOCUMENTS, classifyDownloadCategory("notes.pdf"))
        assertEquals(DownloadCategory.IMAGES, classifyDownloadCategory("photo.png"))
        assertEquals(DownloadCategory.APPS, classifyDownloadCategory("app.apk"))
        assertEquals(DownloadCategory.OTHER, classifyDownloadCategory("payload.dat"))
    }

    @Test
    fun uppercaseExtensionsAreCaseInsensitive() {
        assertEquals(DownloadCategory.VIDEOS, classifyDownloadCategory("movie.MP4"))
        assertEquals(DownloadCategory.AUDIO, classifyDownloadCategory("song.FLAC"))
        assertEquals(DownloadCategory.IMAGES, classifyDownloadCategory("shot.JPEG"))
        assertEquals(DownloadCategory.DOCUMENTS, classifyDownloadCategory("report.PDF"))
        assertEquals(DownloadCategory.APPS, classifyDownloadCategory("setup.EXE"))
    }

    @Test
    fun compoundArchiveExtensionsMapToArchives() {
        assertEquals(DownloadCategory.ARCHIVES, classifyDownloadCategory("backup.tar.gz"))
        assertEquals(DownloadCategory.ARCHIVES, classifyDownloadCategory("src.tar.xz"))
        assertEquals(DownloadCategory.ARCHIVES, classifyDownloadCategory("data.tar.bz2"))
        assertEquals(DownloadCategory.ARCHIVES, classifyDownloadCategory("logs.TAR.GZ"))
    }

    @Test
    fun emptyUnknownAndNoExtensionNamesAreOther() {
        assertEquals(DownloadCategory.OTHER, classifyDownloadCategory(""))
        assertEquals(DownloadCategory.OTHER, classifyDownloadCategory("   "))
        assertEquals(DownloadCategory.OTHER, classifyDownloadCategory("README"))
        assertEquals(DownloadCategory.OTHER, classifyDownloadCategory("file."))
        assertEquals(DownloadCategory.OTHER, classifyDownloadCategory("mystery.unknownext"))
        assertEquals(DownloadCategory.OTHER, classifyDownloadCategory(".hidden"))
    }

    @Test
    fun urlsStripQueryStringsAndFragments() {
        assertEquals(
            DownloadCategory.VIDEOS,
            classifyDownloadCategory("https://x.com/a/movie.MP4?token=1#f")
        )
        assertEquals(
            DownloadCategory.AUDIO,
            classifyDownloadCategory("https://cdn.example/track.mp3?dl=1")
        )
        assertEquals(
            DownloadCategory.DOCUMENTS,
            classifyDownloadCategory("https://files.example/guide.pdf#page=2")
        )
    }

    @Test
    fun fullPathsWithSlashOrBackslashAreClassified() {
        assertEquals(
            DownloadCategory.VIDEOS,
            classifyDownloadCategory("/storage/emulated/0/Download/Fetchlumo/clip.MKV")
        )
        assertEquals(
            DownloadCategory.ARCHIVES,
            classifyDownloadCategory("C:\\Users\\me\\Downloads\\backup.tar.gz")
        )
        assertEquals(
            DownloadCategory.IMAGES,
            classifyDownloadCategory("D:/photos/holiday.WEBP")
        )
    }

    @Test
    fun mimeFallbackUsedOnlyWhenFilenameHasNoRecognizableExtension() {
        assertEquals(
            DownloadCategory.VIDEOS,
            classifyDownloadCategory("download", mimeType = "video/mp4")
        )
        assertEquals(
            DownloadCategory.AUDIO,
            classifyDownloadCategory("", mimeType = "audio/mpeg")
        )
        assertEquals(
            DownloadCategory.IMAGES,
            classifyDownloadCategory("unknown.xyz", mimeType = "image/png")
        )
        assertEquals(
            DownloadCategory.DOCUMENTS,
            classifyDownloadCategory("blob", mimeType = "application/pdf")
        )
        assertEquals(
            DownloadCategory.ARCHIVES,
            classifyDownloadCategory("payload", mimeType = "application/zip")
        )
        assertEquals(
            DownloadCategory.APPS,
            classifyDownloadCategory("install", mimeType = "application/vnd.android.package-archive")
        )
        // Filename wins even if MIME disagrees.
        assertEquals(
            DownloadCategory.VIDEOS,
            classifyDownloadCategory("movie.mp4", mimeType = "audio/mpeg")
        )
        assertEquals(
            DownloadCategory.OTHER,
            classifyDownloadCategory("blob", mimeType = "application/octet-stream")
        )
    }

    @Test
    fun filterByCategoryCombinedWithStatusPredicate() {
        val downloads = listOf(
            item(1, "clip.mp4", DownloadState.RUNNING),
            item(2, "clip2.MP4", DownloadState.COMPLETED),
            item(3, "song.mp3", DownloadState.RUNNING),
            item(4, "song2.flac", DownloadState.PAUSED),
            item(5, "notes.pdf", DownloadState.COMPLETED),
            item(6, "backup.tar.gz", DownloadState.PAUSED),
            item(7, "readme", DownloadState.QUEUED)
        )

        val runningVideos = filterDownloads(
            items = downloads,
            category = DownloadCategory.VIDEOS,
            matchesStatus = { it.state.isRunning }
        )
        assertEquals(listOf(1L), runningVideos.map { it.id })

        val completedAll = filterDownloads(
            items = downloads,
            category = DownloadCategory.ALL,
            matchesStatus = { it.state == DownloadState.COMPLETED }
        )
        assertEquals(listOf(2L, 5L), completedAll.map { it.id })

        val pausedArchives = filterDownloads(
            items = downloads,
            category = DownloadCategory.ARCHIVES,
            matchesStatus = { it.state == DownloadState.PAUSED }
        )
        assertEquals(listOf(6L), pausedArchives.map { it.id })

        val completedAudio = filterDownloads(
            items = downloads,
            category = DownloadCategory.AUDIO,
            matchesStatus = { it.state == DownloadState.COMPLETED }
        )
        assertTrue(completedAudio.isEmpty())

        val otherAny = filterDownloads(
            items = downloads,
            category = DownloadCategory.OTHER,
            matchesStatus = { true }
        )
        assertEquals(listOf(7L), otherAny.map { it.id })
    }

    @Test
    fun categoryLabelsMatchUiCopy() {
        assertEquals("All", DownloadCategory.ALL.label)
        assertEquals("Videos", DownloadCategory.VIDEOS.label)
        assertEquals("Audio", DownloadCategory.AUDIO.label)
        assertEquals("Documents", DownloadCategory.DOCUMENTS.label)
        assertEquals("Archives", DownloadCategory.ARCHIVES.label)
        assertEquals("Images", DownloadCategory.IMAGES.label)
        assertEquals("Apps/Programs", DownloadCategory.APPS.label)
        assertEquals("Other", DownloadCategory.OTHER.label)
    }
}
