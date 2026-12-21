package com.jyroxa.app

import com.jyroxa.app.data.model.DownloadState
import com.jyroxa.app.data.repository.resolveTransferState
import com.jyroxa.app.native.JyroxaNative.StatusPayload
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File

class DownloadCompletionTest {
    @get:Rule
    val temp = TemporaryFolder()

    @Test
    fun fullByteCountCannotOverrideEngineState() {
        val output = temp.newFile()
        output.writeBytes(ByteArray(4))
        val full = StatusPayload(downloaded = 4, total = 4)
        assertEquals(DownloadState.RUNNING, resolveTransferState(full.copy(state = "running"), output))
        assertEquals(DownloadState.FAILED, resolveTransferState(full.copy(state = "failed: checksum"), output))
        assertEquals(DownloadState.CANCELLED, resolveTransferState(full.copy(state = "cancelled"), output))
        assertEquals(DownloadState.FAILED, resolveTransferState(full.copy(state = "unknown"), output))
        assertEquals(DownloadState.RUNNING, resolveTransferState(full.copy(state = "running", total = 0), output))
    }

    @Test
    fun engineCompletionRequiresTheExpectedOutputFileAndSize() {
        val status = StatusPayload(state = "completed", downloaded = 4, total = 4)
        val output = File(temp.root, "payload.bin")
        assertEquals(DownloadState.FAILED, resolveTransferState(status, output))
        assertEquals(DownloadState.FAILED, resolveTransferState(status, temp.root))
        output.writeBytes(ByteArray(3))
        assertEquals(DownloadState.FAILED, resolveTransferState(status, output))
        output.writeBytes(ByteArray(4))
        assertEquals(DownloadState.FAILED, resolveTransferState(status.copy(downloaded = 3), output))
        assertEquals(DownloadState.COMPLETED, resolveTransferState(status, output))
    }

    @Test
    fun engineCanCompleteARealEmptyFile() {
        val output = temp.newFile()
        assertEquals(DownloadState.COMPLETED, resolveTransferState(StatusPayload(state = "completed"), output))
    }
}
