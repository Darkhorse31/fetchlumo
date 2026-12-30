package com.jyroxa.app.capture

object CaptureMessages {
    const val TORRENT_UNAVAILABLE = "Magnet and torrent downloads are not yet available on Android."
    const val CAPTURE_DISABLED = "Link capture is turned off."
    const val SITE_EXCLUDED = "This site is on the exclusion list."
    const val REJECTED = "This link cannot be opened."
    const val INVALID_TORRENT = "This torrent file is not valid."
}

object CaptureDecider {
    fun decideIntent(
        parsed: ParsedCapture,
        settings: CaptureSettingsView,
        originalText: String?
    ): CaptureDecision {
        return when (parsed.kind) {
            CaptureLinkKind.MULTI_LINE -> CaptureDecision(
                kind = CaptureDecisionKind.OPEN_LINK_GRABBER,
                sharedText = parsed.value ?: originalText
            )
            CaptureLinkKind.REJECTED -> CaptureDecision(
                kind = CaptureDecisionKind.REJECTED,
                message = CaptureMessages.REJECTED
            )
            CaptureLinkKind.NONE -> CaptureDecision(CaptureDecisionKind.IGNORE)
            CaptureLinkKind.MAGNET, CaptureLinkKind.TORRENT_URI -> torrentDecision(parsed, settings)
            CaptureLinkKind.HTTP -> httpDecision(parsed, settings)
        }
    }

    private fun torrentDecision(parsed: ParsedCapture, settings: CaptureSettingsView): CaptureDecision {
        if (!settings.linkCaptureEnabled) {
            return CaptureDecision(
                kind = CaptureDecisionKind.CAPTURE_DISABLED,
                url = parsed.value,
                message = CaptureMessages.CAPTURE_DISABLED
            )
        }
        if (LinkCaptureParser.isSiteExcluded(parsed.host, settings.exclusions)) {
            return CaptureDecision(
                kind = CaptureDecisionKind.SITE_EXCLUDED,
                url = parsed.value,
                message = CaptureMessages.SITE_EXCLUDED
            )
        }
        return CaptureDecision(
            kind = CaptureDecisionKind.TORRENT_UNAVAILABLE,
            url = parsed.value,
            message = CaptureMessages.TORRENT_UNAVAILABLE
        )
    }

    private fun httpDecision(parsed: ParsedCapture, settings: CaptureSettingsView): CaptureDecision {
        val url = parsed.value
        if (!settings.linkCaptureEnabled) {
            return CaptureDecision(
                kind = CaptureDecisionKind.CAPTURE_DISABLED,
                url = url,
                message = CaptureMessages.CAPTURE_DISABLED
            )
        }
        if (LinkCaptureParser.isSiteExcluded(parsed.host, settings.exclusions)) {
            return CaptureDecision(
                kind = CaptureDecisionKind.SITE_EXCLUDED,
                url = url,
                message = CaptureMessages.SITE_EXCLUDED
            )
        }
        if (settings.autoStart && parsed.downloadCandidate && !url.isNullOrBlank()) {
            return CaptureDecision(kind = CaptureDecisionKind.START_DOWNLOAD, url = url)
        }
        return CaptureDecision(kind = CaptureDecisionKind.PREFILL_ADD, url = url)
    }
}

object IntentHandlePolicy {
    fun shouldProcess(
        action: String?,
        launchedFromHistory: Boolean,
        activityRestored: Boolean
    ): Boolean {
        if (launchedFromHistory || activityRestored) return false
        return action == "android.intent.action.VIEW" || action == "android.intent.action.SEND"
    }
}
