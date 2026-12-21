package com.jyroxa.app

import com.jyroxa.app.native.JyroxaNative
import com.jyroxa.app.data.model.DownloadState
import com.jyroxa.app.data.repository.DownloadRepository
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.cancel
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertNotNull
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File

class JyroxaNativeTest {
    @get:Rule
    val temp = TemporaryFolder()

    @Test
    fun missingLibraryCannotCreateOrControlATransfer() {
        val output = File(temp.root, "payload.bin")
        assertEquals(0L, JyroxaNative.start("https://example.invalid/test.bin", output.path, 4))
        assertFalse(JyroxaNative.pause(1001))
        assertFalse(JyroxaNative.resume(1001))
        assertFalse(JyroxaNative.cancel(1001))
        assertFalse(output.exists())
    }

    @Test
    fun unavailableEngineReportsAnErrorForStatus() {
        val status = JyroxaNative.status(999_999L)
        assertEquals(999_999L, status.id)
        assertEquals(DownloadState.FAILED, DownloadState.fromNative(status.state))
        assertEquals(0L, status.downloaded)
    }

    @Test
    fun repositoryRecordsStartAndResumeFailureWithoutJni() {
        val scope = CoroutineScope(Dispatchers.Default)
        try {
            val repository = DownloadRepository(scope = scope)
            val output = File(temp.root, "payload.bin")
            val id = repository.startDownload("https://example.invalid/test.bin", output.path)
            val first = repository.downloads.value.single()
            assertEquals(id, first.id)
            assertEquals(DownloadState.FAILED, first.state)
            assertNotNull(first.errorMessage)
            assertNull(first.completedAt)
            repository.resumeDownload(id)
            assertEquals(DownloadState.FAILED, repository.downloads.value.single().state)
            assertFalse(output.exists())
        } finally {
            scope.cancel()
        }
    }
}
