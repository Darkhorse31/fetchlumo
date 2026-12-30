package com.jyroxa.app

import com.jyroxa.app.capture.CaptureLinkKind
import com.jyroxa.app.capture.LinkCaptureParser
import com.jyroxa.app.capture.TorrentBytes
import com.jyroxa.app.data.model.AppSettings
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.ByteArrayInputStream
import java.io.File

class LinkCaptureParserTest {

    @get:Rule
    val tempFolder = TemporaryFolder()

    @Test
    fun parsesHttpDownloadUrlAndMarksItDownloadable() {
        val parsed = LinkCaptureParser.parseUriString("https://cdn.example.com/files/archive.zip")
        assertEquals(CaptureLinkKind.HTTP, parsed.kind)
        assertEquals("https://cdn.example.com/files/archive.zip", parsed.value)
        assertEquals("cdn.example.com", parsed.host)
        assertTrue(parsed.downloadCandidate)
    }

    @Test
    fun parsesHttpUrlWithQueryStringDownloadExtension() {
        val parsed = LinkCaptureParser.parseUriString("https://files.example.com/get/app.apk?token=abc")
        assertEquals(CaptureLinkKind.HTTP, parsed.kind)
        assertTrue(parsed.downloadCandidate)
    }

    @Test
    fun ordinaryWebPageIsHttpButNotADownloadCandidate() {
        val parsed = LinkCaptureParser.parseUriString("https://example.com/articles/hello")
        assertEquals(CaptureLinkKind.HTTP, parsed.kind)
        assertFalse(parsed.downloadCandidate)
    }

    @Test
    fun typicalDownloadQueryIsADownloadCandidate() {
        assertTrue(LinkCaptureParser.isDownloadCandidateHttpUrl("https://example.com/out?download=1"))
        assertTrue(LinkCaptureParser.isDownloadCandidateHttpUrl("https://drive.example.com/uc?export=download&id=1"))
    }

    @Test
    fun rejectsJavascriptIntentAndCredentialedUrls() {
        assertEquals(CaptureLinkKind.REJECTED, LinkCaptureParser.parseUriString("javascript:alert(1)").kind)
        assertEquals(CaptureLinkKind.REJECTED, LinkCaptureParser.parseUriString("intent://scan/#Intent;end").kind)
        assertEquals(
            CaptureLinkKind.REJECTED,
            LinkCaptureParser.parseUriString("https://user:secret@example.com/file.zip").kind
        )
        assertEquals(CaptureLinkKind.REJECTED, LinkCaptureParser.parseUriString("https://").kind)
        assertEquals(CaptureLinkKind.REJECTED, LinkCaptureParser.parseUriString("not a url").kind)
    }

    @Test
    fun parsesMagnetLinksFromUriAndSharedText() {
        val magnet = "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=ubuntu"
        val fromUri = LinkCaptureParser.parseUriString(magnet)
        assertEquals(CaptureLinkKind.MAGNET, fromUri.kind)
        assertEquals(magnet, fromUri.value)

        val fromText = LinkCaptureParser.parseSharedText("Grab this $magnet please")
        assertEquals(CaptureLinkKind.MAGNET, fromText.kind)
        assertEquals(magnet, fromText.value)
    }

    @Test
    fun rejectsMalformedMagnet() {
        assertEquals(CaptureLinkKind.REJECTED, LinkCaptureParser.parseUriString("magnet:?dn=missing-hash").kind)
        assertEquals(CaptureLinkKind.REJECTED, LinkCaptureParser.parseUriString("magnet:").kind)
    }

    @Test
    fun parsesTorrentFileAndContentUris() {
        val fileUri = LinkCaptureParser.parseUriString("file:///sdcard/Download/linux.torrent")
        assertEquals(CaptureLinkKind.TORRENT_URI, fileUri.kind)

        val contentUri = LinkCaptureParser.parseUriString(
            "content://com.android.providers.downloads.documents/document/12",
            mimeType = "application/x-bittorrent"
        )
        assertEquals(CaptureLinkKind.TORRENT_URI, contentUri.kind)

        val contentName = LinkCaptureParser.parseUriString("content://media/external/file/ubuntu.torrent")
        assertEquals(CaptureLinkKind.TORRENT_URI, contentName.kind)
    }

    @Test
    fun httpTorrentUrlIsTreatedAsHttpDownload() {
        val parsed = LinkCaptureParser.parseUriString("https://example.com/linux.torrent")
        assertEquals(CaptureLinkKind.HTTP, parsed.kind)
        assertTrue(parsed.downloadCandidate)
    }

    @Test
    fun extractsLinkFromSharedPlainText() {
        val parsed = LinkCaptureParser.parseSharedText(
            "Download here: https://cdn.example.com/app.apk thanks"
        )
        assertEquals(CaptureLinkKind.HTTP, parsed.kind)
        assertEquals("https://cdn.example.com/app.apk", parsed.value)
    }

    @Test
    fun multilineShareStaysMultilineForLinkGrabber() {
        val text = "https://a.example.com/a.zip\nhttps://b.example.com/b.zip"
        val parsed = LinkCaptureParser.parseSharedText(text)
        assertEquals(CaptureLinkKind.MULTI_LINE, parsed.kind)
        assertEquals(text, parsed.value)
    }

    @Test
    fun exclusionsMatchDomainAndSubdomains() {
        val exclusions = listOf("Example.COM", "blocked.test")
        assertTrue(LinkCaptureParser.isSiteExcluded("example.com", exclusions))
        assertTrue(LinkCaptureParser.isSiteExcluded("cdn.example.com", exclusions))
        assertTrue(LinkCaptureParser.isSiteExcluded("a.b.blocked.test", exclusions))
        assertFalse(LinkCaptureParser.isSiteExcluded("notexample.com", exclusions))
        assertFalse(LinkCaptureParser.isSiteExcluded("example.org", exclusions))
        assertFalse(LinkCaptureParser.isSiteExcluded("example.com", emptyList()))
    }

    @Test
    fun torrentBytesMustLookBencodedAndRespectSizeLimit() {
        val valid = "d4:infod6:lengthi1eee".toByteArray()
        assertTrue(TorrentBytes.looksLikeBencodedTorrent(valid))
        assertFalse(TorrentBytes.looksLikeBencodedTorrent("not a torrent".toByteArray()))
        assertFalse(TorrentBytes.looksLikeBencodedTorrent(ByteArray(0)))

        val dest = File(tempFolder.root, "copied.torrent")
        val copied = TorrentBytes.copyLimited(ByteArrayInputStream(valid), dest, maxBytes = 1024)
        assertTrue(copied)
        assertTrue(dest.exists())

        val tooBig = ByteArray(32) { 'x'.code.toByte() }
        val oversized = File(tempFolder.root, "big.torrent")
        assertFalse(TorrentBytes.copyLimited(ByteArrayInputStream(tooBig), oversized, maxBytes = 16))
        assertFalse(oversized.exists())
    }

    @Test
    fun appSettingsLinkCaptureDefaultsAndLegacyJson() {
        val json = Json { ignoreUnknownKeys = true }
        val defaults = AppSettings()
        assertTrue(defaults.linkCaptureEnabled)
        assertFalse(defaults.startCapturedLinksAutomatically)
        assertTrue(defaults.siteExclusions.isEmpty())
        assertTrue(defaults.clipboardAutoCapture)

        val legacy = json.decodeFromString<AppSettings>("""{"wifiOnly":true,"clipboardAutoCapture":false}""")
        assertTrue(legacy.wifiOnly)
        assertFalse(legacy.clipboardAutoCapture)
        assertTrue(legacy.linkCaptureEnabled)
        assertFalse(legacy.startCapturedLinksAutomatically)
        assertTrue(legacy.siteExclusions.isEmpty())
    }
}
