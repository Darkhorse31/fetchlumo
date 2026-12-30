package com.jyroxa.app.capture

import com.jyroxa.app.data.model.AppSettings

data class IncomingCaptureState(
    val token: Long = 0L,
    val prefillUrl: String? = null,
    val grabberText: String? = null,
    val message: String? = null,
    val navigateToDownloads: Boolean = false
)

fun AppSettings.toCaptureSettings(): CaptureSettingsView =
    CaptureSettingsView(
        linkCaptureEnabled = linkCaptureEnabled,
        clipboardEnabled = clipboardAutoCapture,
        autoStart = startCapturedLinksAutomatically,
        exclusions = siteExclusions
    )
