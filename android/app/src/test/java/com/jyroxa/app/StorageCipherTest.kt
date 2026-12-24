package com.jyroxa.app

import com.jyroxa.app.data.model.DownloadItem
import com.jyroxa.app.data.model.DownloadState
import com.jyroxa.app.data.repository.AesGcmStorageCipher
import com.jyroxa.app.data.repository.DownloadRepository
import com.jyroxa.app.data.repository.StorageCipher
import com.jyroxa.app.data.repository.isSealed
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.cancel
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey

/** Real AES-GCM with an in-memory key standing in for the Android Keystore. */
class StorageCipherTest {
    @get:Rule
    val temp = TemporaryFolder()

    private fun newKey(): SecretKey = KeyGenerator.getInstance("AES").apply { init(256) }.generateKey()

    private val key = newKey()
    private val cipher = AesGcmStorageCipher { key }

    private val saved = Json.encodeToString(
        listOf(
            DownloadItem(
                id = 5, url = "https://example.com/file?sig=SECRET", outputFile = "/tmp/file",
                fileName = "file", state = DownloadState.PAUSED
            )
        )
    )

    private fun load(file: File, with: StorageCipher?): List<DownloadItem> {
        val scope = CoroutineScope(Dispatchers.Unconfined + Job())
        return try {
            DownloadRepository(scope, file, cipher = with, persistDispatcher = Dispatchers.Unconfined)
                .downloads.value
        } finally {
            scope.cancel()
        }
    }

    @Test
    fun plaintextListIsEncryptedOnFirstLoadAndStillReadable() {
        val file = temp.newFile("downloads_cache.json").apply { writeText(saved) }

        assertEquals(5L, load(file, cipher).single().id)
        assertTrue(isSealed(file.readBytes()))
        assertFalse("SECRET" in file.readText())
        assertEquals("https://example.com/file?sig=SECRET", load(file, cipher).single().url)
    }

    @Test
    fun changedOrForeignCiphertextIsRejectedAndKept() {
        val sealed = cipher.encrypt(saved.toByteArray())
        assertThrows(Exception::class.java) { cipher.decrypt(sealed.copyOf().also { it[it.lastIndex]++ }) }

        val file = temp.newFile("downloads_cache.json").apply { writeBytes(sealed) }
        val otherKey = newKey()
        assertTrue(load(file, AesGcmStorageCipher { otherKey }).isEmpty())
        assertArrayEquals(sealed, File(file.path + ".corrupt").readBytes())
    }

    @Test
    fun unreadablePlaintextIsKeptAsideEncrypted() {
        val file = temp.newFile("downloads_cache.json").apply { writeText("[{\"url\":\"SECRET") }

        assertTrue(load(file, cipher).isEmpty())
        val copy = File(file.path + ".corrupt").readBytes()
        assertEquals("[{\"url\":\"SECRET", cipher.decrypt(copy).decodeToString())
    }

    @Test
    fun unavailableKeyFallsBackToPlaintextWithoutLosingTheList() {
        val broken = AesGcmStorageCipher { error("keystore unavailable") }
        val file = temp.newFile("downloads_cache.json").apply { writeText(saved) }

        assertEquals(5L, load(file, broken).single().id)
        assertEquals(5L, load(file, broken).single().id)
        assertFalse(isSealed(file.readBytes()))
    }
}
