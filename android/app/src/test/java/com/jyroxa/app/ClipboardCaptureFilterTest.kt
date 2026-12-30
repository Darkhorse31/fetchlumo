package com.jyroxa.app

import com.jyroxa.app.capture.CaptureDecisionKind
import com.jyroxa.app.capture.CaptureSettingsView
import com.jyroxa.app.capture.ClipboardCaptureFilter
import com.jyroxa.app.capture.SeenLinkHashes
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ClipboardCaptureFilterTest {

    private fun settings(
        clipboard: Boolean = true,
        linkCapture: Boolean = true,
        autoStart: Boolean = false,
        exclusions: List<String> = emptyList()
    ) = CaptureSettingsView(
        linkCaptureEnabled = linkCapture,
        clipboardEnabled = clipboard,
        autoStart = autoStart,
        exclusions = exclusions
    )

    @Test
    fun promptsForNewDownloadLink() {
        val seen = SeenLinkHashes()
        val filter = ClipboardCaptureFilter(seen)
        val decision = filter.evaluate("https://cdn.example.com/file.zip", settings())
        assertEquals(CaptureDecisionKind.PREFILL_ADD, decision.kind)
        assertEquals("https://cdn.example.com/file.zip", decision.url)
    }

    @Test
    fun ignoresDuplicateLinksIncludingAfterReload() {
        val seen = SeenLinkHashes()
        val filter = ClipboardCaptureFilter(seen)
        val first = filter.evaluate("https://cdn.example.com/file.zip", settings())
        assertEquals(CaptureDecisionKind.PREFILL_ADD, first.kind)
        filter.remember("https://cdn.example.com/file.zip")

        val second = filter.evaluate("https://cdn.example.com/file.zip", settings())
        assertEquals(CaptureDecisionKind.IGNORE, second.kind)

        val restored = SeenLinkHashes.decode(seen.encode())
        val afterRestart = ClipboardCaptureFilter(restored)
            .evaluate("https://cdn.example.com/file.zip", settings())
        assertEquals(CaptureDecisionKind.IGNORE, afterRestart.kind)
        assertFalse(restored.encode().contains("cdn.example.com"))
    }

    @Test
    fun ignoresNonDownloadTextAndOrdinaryPages() {
        val filter = ClipboardCaptureFilter(SeenLinkHashes())
        assertEquals(CaptureDecisionKind.IGNORE, filter.evaluate("hello world", settings()).kind)
        assertEquals(
            CaptureDecisionKind.IGNORE,
            filter.evaluate("https://example.com/blog/post", settings()).kind
        )
        assertEquals(CaptureDecisionKind.IGNORE, filter.evaluate("   ", settings()).kind)
        assertEquals(CaptureDecisionKind.IGNORE, filter.evaluate(null, settings()).kind)
    }

    @Test
    fun ignoresWhenClipboardOrLinkCaptureDisabled() {
        val filter = ClipboardCaptureFilter(SeenLinkHashes())
        assertEquals(
            CaptureDecisionKind.IGNORE,
            filter.evaluate("https://cdn.example.com/file.zip", settings(clipboard = false)).kind
        )
        assertEquals(
            CaptureDecisionKind.IGNORE,
            filter.evaluate("https://cdn.example.com/file.zip", settings(linkCapture = false)).kind
        )
    }

    @Test
    fun ignoresExcludedSites() {
        val filter = ClipboardCaptureFilter(SeenLinkHashes())
        val decision = filter.evaluate(
            "https://cdn.blocked.test/file.zip",
            settings(exclusions = listOf("blocked.test"))
        )
        assertEquals(CaptureDecisionKind.IGNORE, decision.kind)
    }

    @Test
    fun magnetClipboardFollowsUnavailableTorrentBehavior() {
        val filter = ClipboardCaptureFilter(SeenLinkHashes())
        val magnet = "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567"
        val decision = filter.evaluate(magnet, settings())
        assertEquals(CaptureDecisionKind.TORRENT_UNAVAILABLE, decision.kind)
        assertEquals(magnet, decision.url)
    }

    @Test
    fun autoStartDoesNotChangeClipboardPromptDecision() {
        val filter = ClipboardCaptureFilter(SeenLinkHashes())
        val decision = filter.evaluate(
            "https://cdn.example.com/file.zip",
            settings(autoStart = true)
        )
        assertEquals(CaptureDecisionKind.PREFILL_ADD, decision.kind)
        assertNull(decision.message)
        assertTrue(decision.url!!.endsWith(".zip"))
    }
}
