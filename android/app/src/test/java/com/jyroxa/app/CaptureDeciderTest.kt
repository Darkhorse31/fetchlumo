package com.jyroxa.app

import com.jyroxa.app.capture.CaptureDecider
import com.jyroxa.app.capture.CaptureDecisionKind
import com.jyroxa.app.capture.CaptureSettingsView
import com.jyroxa.app.capture.IntentHandlePolicy
import com.jyroxa.app.capture.LinkCaptureParser
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class CaptureDeciderTest {

    private val enabled = CaptureSettingsView(
        linkCaptureEnabled = true,
        clipboardEnabled = true,
        autoStart = false,
        exclusions = emptyList()
    )

    @Test
    fun explicitHttpSharePrefillsAddWhenAutoStartOff() {
        val parsed = LinkCaptureParser.parseUriString("https://cdn.example.com/file.zip")
        val decision = CaptureDecider.decideIntent(parsed, enabled, originalText = parsed.value)
        assertEquals(CaptureDecisionKind.PREFILL_ADD, decision.kind)
        assertEquals("https://cdn.example.com/file.zip", decision.url)
    }

    @Test
    fun autoStartStartsDownloadableHttpLinks() {
        val parsed = LinkCaptureParser.parseUriString("https://cdn.example.com/file.zip")
        val decision = CaptureDecider.decideIntent(
            parsed,
            enabled.copy(autoStart = true),
            originalText = parsed.value
        )
        assertEquals(CaptureDecisionKind.START_DOWNLOAD, decision.kind)
    }

    @Test
    fun autoStartDoesNotStartOrdinaryWebPages() {
        val parsed = LinkCaptureParser.parseUriString("https://example.com/about")
        val decision = CaptureDecider.decideIntent(
            parsed,
            enabled.copy(autoStart = true),
            originalText = parsed.value
        )
        assertEquals(CaptureDecisionKind.PREFILL_ADD, decision.kind)
    }

    @Test
    fun disabledCaptureShowsMessageWithoutAutoStart() {
        val parsed = LinkCaptureParser.parseUriString("https://cdn.example.com/file.zip")
        val decision = CaptureDecider.decideIntent(
            parsed,
            enabled.copy(linkCaptureEnabled = false, autoStart = true),
            originalText = parsed.value
        )
        assertEquals(CaptureDecisionKind.CAPTURE_DISABLED, decision.kind)
        assertEquals("https://cdn.example.com/file.zip", decision.url)
        assertTrue(decision.message!!.isNotBlank())
    }

    @Test
    fun excludedSiteShowsMessageWithoutAutoStart() {
        val parsed = LinkCaptureParser.parseUriString("https://cdn.example.com/file.zip")
        val decision = CaptureDecider.decideIntent(
            parsed,
            enabled.copy(autoStart = true, exclusions = listOf("example.com")),
            originalText = parsed.value
        )
        assertEquals(CaptureDecisionKind.SITE_EXCLUDED, decision.kind)
        assertTrue(decision.message!!.isNotBlank())
    }

    @Test
    fun magnetAndTorrentIntentsReportUnavailable() {
        val magnet = LinkCaptureParser.parseUriString(
            "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567"
        )
        val magnetDecision = CaptureDecider.decideIntent(magnet, enabled.copy(autoStart = true), magnet.value)
        assertEquals(CaptureDecisionKind.TORRENT_UNAVAILABLE, magnetDecision.kind)
        assertTrue(magnetDecision.message!!.contains("not yet available", ignoreCase = true))

        val torrent = LinkCaptureParser.parseUriString("content://downloads/linux.torrent")
        val torrentDecision = CaptureDecider.decideIntent(torrent, enabled, torrent.value)
        assertEquals(CaptureDecisionKind.TORRENT_UNAVAILABLE, torrentDecision.kind)
    }

    @Test
    fun multilineShareOpensLinkGrabber() {
        val text = "https://a.example.com/a.zip\nhttps://b.example.com/b.iso"
        val parsed = LinkCaptureParser.parseSharedText(text)
        val decision = CaptureDecider.decideIntent(parsed, enabled, originalText = text)
        assertEquals(CaptureDecisionKind.OPEN_LINK_GRABBER, decision.kind)
        assertEquals(text, decision.sharedText)
    }

    @Test
    fun rejectedIntentDoesNotPrefill() {
        val parsed = LinkCaptureParser.parseUriString("javascript:alert(1)")
        val decision = CaptureDecider.decideIntent(parsed, enabled, originalText = "javascript:alert(1)")
        assertEquals(CaptureDecisionKind.REJECTED, decision.kind)
    }

    @Test
    fun skipsIntentOnHistoryRelaunchAndRecreation() {
        assertFalse(
            IntentHandlePolicy.shouldProcess(
                action = "android.intent.action.VIEW",
                launchedFromHistory = true,
                activityRestored = false
            )
        )
        assertFalse(
            IntentHandlePolicy.shouldProcess(
                action = "android.intent.action.SEND",
                launchedFromHistory = false,
                activityRestored = true
            )
        )
        assertTrue(
            IntentHandlePolicy.shouldProcess(
                action = "android.intent.action.VIEW",
                launchedFromHistory = false,
                activityRestored = false
            )
        )
        assertFalse(
            IntentHandlePolicy.shouldProcess(
                action = "android.intent.action.MAIN",
                launchedFromHistory = false,
                activityRestored = false
            )
        )
    }
}
