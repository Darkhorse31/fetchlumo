package com.jyroxa.app.native

import android.util.Log
import com.jyroxa.app.JyroxaFfi
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

/** The transfer controls the repository needs; tests substitute a fake engine. */
interface TransferEngine {
    fun start(url: String, output: String, connections: Int): Long
    fun pause(id: Long): Boolean
    fun resume(id: Long): Boolean
    fun cancel(id: Long): Boolean
    fun status(id: Long): JyroxaNative.StatusPayload
}

/**
 * Native bridge for the Jyroxa Rust core download engine.
 *
 * This class provides:
 * 1. External JNI declarations matching `Java_com_jyroxa_app_JyroxaNative_*`.
 * 2. Delegation to `com.jyroxa.app.JyroxaFfi` (which matches `crates/jyroxa-ffi`'s `Java_com_jyroxa_app_JyroxaFfi_*`).
 * 3. Typed parsing of the engine's JSON status payloads.
 */
object JyroxaNative : TransferEngine {
    private const val TAG = "JyroxaNative"

    private val jsonParser = Json {
        ignoreUnknownKeys = true
        isLenient = true
    }

    init {
        try {
            System.loadLibrary("jyroxa_ffi")
            Log.i(TAG, "libjyroxa_ffi loaded for JyroxaNative")
        } catch (e: UnsatisfiedLinkError) {
            Log.w(TAG, "libjyroxa_ffi not yet loaded directly in JyroxaNative: ${e.message}")
        } catch (e: Throwable) {
            Log.e(TAG, "Failed loading libjyroxa_ffi in JyroxaNative", e)
        }
    }

    // =========================================================================
    // External JNI Functions matching Java_com_jyroxa_app_JyroxaNative_*
    // =========================================================================

    /**
     * JNI export: Java_com_jyroxa_app_JyroxaNative_nativeStart
     */
    @JvmStatic
    external fun nativeStart(url: String, output: String, connections: Int): Long

    /**
     * JNI export: Java_com_jyroxa_app_JyroxaNative_nativePause
     */
    @JvmStatic
    external fun nativePause(id: Long): Boolean

    /**
     * JNI export: Java_com_jyroxa_app_JyroxaNative_nativeResume
     */
    @JvmStatic
    external fun nativeResume(id: Long): Boolean

    /**
     * JNI export: Java_com_jyroxa_app_JyroxaNative_nativeCancel
     */
    @JvmStatic
    external fun nativeCancel(id: Long): Boolean

    /**
     * JNI export: Java_com_jyroxa_app_JyroxaNative_nativeStatus
     */
    @JvmStatic
    external fun nativeStatus(id: Long): String

    // =========================================================================
    // Status Data Class
    // =========================================================================

    @Serializable
    data class StatusPayload(
        val id: Long = 0,
        val state: String = "unknown",
        val downloaded: Long = 0L,
        val total: Long = 0L,
        val speed_bps: Double = 0.0,
        val progress_pct: Double = 0.0
    )

    // =========================================================================
    // Public High-Level Bridge APIs
    // =========================================================================

    /**
     * Start a download task.
     * @return Positive task handle (>0) on success, or 0 on error.
     */
    override fun start(url: String, output: String, connections: Int): Long {
        // 1. Try crates/jyroxa-ffi export (com.jyroxa.app.JyroxaFfi)
        if (JyroxaFfi.isLoaded()) {
            return try {
                JyroxaFfi.nativeStart(url, output, connections)
            } catch (e: UnsatisfiedLinkError) {
                tryAppJniStart(url, output, connections)
            }
        }

        // 2. Try com.jyroxa.app.native.JyroxaNative JNI export
        return tryAppJniStart(url, output, connections)
    }

    private fun tryAppJniStart(url: String, output: String, connections: Int): Long {
        return try {
            nativeStart(url, output, connections)
        } catch (e: UnsatisfiedLinkError) {
            Log.w(TAG, "Download engine unavailable", e)
            0
        }
    }

    override fun pause(id: Long): Boolean {
        if (JyroxaFfi.isLoaded()) {
            return try {
                JyroxaFfi.nativePause(id)
            } catch (e: UnsatisfiedLinkError) {
                tryAppJniPause(id)
            }
        }
        return tryAppJniPause(id)
    }

    private fun tryAppJniPause(id: Long): Boolean {
        return try {
            nativePause(id)
        } catch (e: UnsatisfiedLinkError) {
            false
        }
    }

    override fun resume(id: Long): Boolean {
        if (JyroxaFfi.isLoaded()) {
            return try {
                JyroxaFfi.nativeResume(id)
            } catch (e: UnsatisfiedLinkError) {
                tryAppJniResume(id)
            }
        }
        return tryAppJniResume(id)
    }

    private fun tryAppJniResume(id: Long): Boolean {
        return try {
            nativeResume(id)
        } catch (e: UnsatisfiedLinkError) {
            false
        }
    }

    override fun cancel(id: Long): Boolean {
        if (JyroxaFfi.isLoaded()) {
            return try {
                JyroxaFfi.nativeCancel(id)
            } catch (e: UnsatisfiedLinkError) {
                tryAppJniCancel(id)
            }
        }
        return tryAppJniCancel(id)
    }

    private fun tryAppJniCancel(id: Long): Boolean {
        return try {
            nativeCancel(id)
        } catch (e: UnsatisfiedLinkError) {
            false
        }
    }

    /**
     * Poll download status and return parsed status payload.
     */
    override fun status(id: Long): StatusPayload {
        val rawJson = if (JyroxaFfi.isLoaded()) {
            try {
                JyroxaFfi.nativeStatus(id)
            } catch (e: UnsatisfiedLinkError) {
                tryAppJniStatus(id)
            }
        } else {
            tryAppJniStatus(id)
        }

        return try {
            val decoded = jsonParser.decodeFromString<StatusPayload>(rawJson)
            if (decoded.id == id) decoded else StatusPayload(id = id, state = "error")
        } catch (e: Exception) {
            StatusPayload(id = id, state = "error")
        }
    }

    private fun tryAppJniStatus(id: Long): String {
        return try {
            nativeStatus(id)
        } catch (e: UnsatisfiedLinkError) {
            """{"id":$id,"state":"error: download engine unavailable"}"""
        }
    }
}
