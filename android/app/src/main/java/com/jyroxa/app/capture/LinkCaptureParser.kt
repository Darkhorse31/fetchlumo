package com.jyroxa.app.capture

import java.io.File
import java.io.InputStream
import java.net.URI
import java.util.Locale

enum class CaptureLinkKind {
    HTTP,
    MAGNET,
    TORRENT_URI,
    MULTI_LINE,
    REJECTED,
    NONE
}

data class ParsedCapture(
    val kind: CaptureLinkKind,
    val value: String? = null,
    val host: String? = null,
    val rejectReason: String? = null,
    val downloadCandidate: Boolean = false
)

object LinkCaptureParser {
    private val UNSAFE_SCHEMES = setOf(
        "javascript", "intent", "data", "vbscript", "about", "blob", "mailto", "sms", "tel"
    )

    private val DOWNLOAD_EXTENSIONS = setOf(
        "zip", "rar", "7z", "tar", "gz", "tgz", "bz2", "xz", "zst",
        "exe", "msi", "apk", "xapk", "iso", "img", "dmg", "bin",
        "mp4", "mkv", "webm", "avi", "mov", "mp3", "flac", "wav", "aac", "ogg", "m4a",
        "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx",
        "torrent", "deb", "rpm", "cab", "jar"
    )

    private val DOWNLOAD_QUERY_KEYS = setOf(
        "download", "dl", "attachment", "export", "filename", "response-content-disposition"
    )

    private val HTTP_IN_TEXT = Regex("""https?://[^\s<>"']+""", RegexOption.IGNORE_CASE)
    private val MAGNET_IN_TEXT = Regex("""magnet:\?[^\s<>"']+""", RegexOption.IGNORE_CASE)
    private val MAGNET_HASH = Regex("""urn:bt(?:ih|mh):([a-z0-9]+)""", RegexOption.IGNORE_CASE)

    fun parseUriString(raw: String, mimeType: String? = null): ParsedCapture {
        val trimmed = raw.trim()
        if (trimmed.isEmpty()) return rejected("empty")
        val uri = try {
            URI(trimmed)
        } catch (_: Exception) {
            return rejected("malformed")
        }
        val scheme = uri.scheme?.lowercase(Locale.ROOT) ?: return rejected("missing scheme")
        if (scheme in UNSAFE_SCHEMES) return rejected("unsafe scheme")

        return when (scheme) {
            "http", "https" -> parseHttp(trimmed, uri)
            "magnet" -> parseMagnet(trimmed, uri)
            "file", "content" -> parseLocalTorrent(trimmed, uri, mimeType)
            else -> rejected("unsupported scheme")
        }
    }

    fun parseSharedText(text: String): ParsedCapture {
        val trimmed = text.trim()
        if (trimmed.isEmpty()) return ParsedCapture(CaptureLinkKind.NONE)
        if (trimmed.contains('\n')) {
            return ParsedCapture(CaptureLinkKind.MULTI_LINE, value = text)
        }
        MAGNET_IN_TEXT.find(trimmed)?.let { match ->
            return parseUriString(stripTrailingPunctuation(match.value))
        }
        HTTP_IN_TEXT.find(trimmed)?.let { match ->
            return parseUriString(stripTrailingPunctuation(match.value))
        }
        return parseUriString(trimmed)
    }

    fun isDownloadCandidateHttpUrl(url: String): Boolean {
        val uri = try {
            URI(url.trim())
        } catch (_: Exception) {
            return false
        }
        val scheme = uri.scheme?.lowercase(Locale.ROOT) ?: return false
        if (scheme != "http" && scheme != "https") return false
        val path = (uri.path ?: "").lowercase(Locale.ROOT)
        val fileName = path.substringAfterLast('/')
        val extension = fileName.substringAfterLast('.', missingDelimiterValue = "")
        if (extension.isNotEmpty() && extension in DOWNLOAD_EXTENSIONS) return true
        if (path.contains("/download") || path.contains("/downloads") || path.contains("/attachment")) {
            return true
        }
        val query = uri.rawQuery ?: return false
        return query.split('&').any { pair ->
            val key = pair.substringBefore('=').lowercase(Locale.ROOT)
            val value = pair.substringAfter('=', missingDelimiterValue = "").lowercase(Locale.ROOT)
            key in DOWNLOAD_QUERY_KEYS ||
                (key == "dl" && (value == "1" || value == "true")) ||
                DOWNLOAD_EXTENSIONS.any { ext -> value.endsWith(".$ext") }
        }
    }

    fun isSiteExcluded(host: String?, exclusions: List<String>): Boolean {
        if (host.isNullOrBlank() || exclusions.isEmpty()) return false
        val normalizedHost = host.trim().lowercase(Locale.ROOT).trimEnd('.')
        return exclusions.any { raw ->
            val excluded = normalizeExclusion(raw) ?: return@any false
            normalizedHost == excluded || normalizedHost.endsWith(".$excluded")
        }
    }

    private fun parseHttp(raw: String, uri: URI): ParsedCapture {
        if (!uri.userInfo.isNullOrEmpty()) return rejected("embedded credentials")
        val host = uri.host?.trim().orEmpty()
        if (host.isEmpty()) return rejected("malformed")
        return ParsedCapture(
            kind = CaptureLinkKind.HTTP,
            value = raw,
            host = host.lowercase(Locale.ROOT),
            downloadCandidate = isDownloadCandidateHttpUrl(raw)
        )
    }

    private fun parseMagnet(raw: String, uri: URI): ParsedCapture {
        val payload = (uri.schemeSpecificPart ?: uri.rawSchemeSpecificPart ?: "").trimStart('?')
        if (payload.isBlank()) return rejected("malformed magnet")
        val hash = MAGNET_HASH.find(payload)?.groupValues?.getOrNull(1).orEmpty()
        if (hash.length < 32) return rejected("malformed magnet")
        return ParsedCapture(kind = CaptureLinkKind.MAGNET, value = raw)
    }

    private fun parseLocalTorrent(raw: String, uri: URI, mimeType: String?): ParsedCapture {
        val path = (uri.path ?: uri.schemeSpecificPart ?: raw).lowercase(Locale.ROOT)
        val mime = mimeType?.substringBefore(';')?.trim()?.lowercase(Locale.ROOT)
        val torrentMime = mime == "application/x-bittorrent" || mime == "application/x-torrent"
        if (path.endsWith(".torrent") || torrentMime) {
            return ParsedCapture(kind = CaptureLinkKind.TORRENT_URI, value = raw)
        }
        return rejected("unsupported local uri")
    }

    private fun normalizeExclusion(raw: String): String? {
        var value = raw.trim().lowercase(Locale.ROOT)
        if (value.isEmpty()) return null
        value = value.removePrefix("https://").removePrefix("http://")
        value = value.substringBefore('/').substringBefore(':').trim().trimEnd('.')
        return value.ifBlank { null }
    }

    private fun stripTrailingPunctuation(value: String): String =
        value.trimEnd('.', ',', ';', ')', ']', '>', '"', '\'')

    private fun rejected(reason: String) = ParsedCapture(
        kind = CaptureLinkKind.REJECTED,
        rejectReason = reason
    )
}

object TorrentBytes {
    const val MAX_BYTES: Int = 16 * 1024 * 1024
    private val INFO_KEY = "4:info".toByteArray(Charsets.US_ASCII)

    fun looksLikeBencodedTorrent(bytes: ByteArray): Boolean {
        if (bytes.isEmpty()) return false
        val start = bytes.indexOfFirst { it.toInt().toChar() > ' ' }
        if (start < 0 || bytes[start] != 'd'.code.toByte()) return false
        return indexOf(bytes, INFO_KEY) >= 0
    }

    fun copyLimited(input: InputStream, dest: File, maxBytes: Int = MAX_BYTES): Boolean {
        dest.parentFile?.mkdirs()
        return try {
            var overflow = false
            dest.outputStream().use { output ->
                val buffer = ByteArray(8 * 1024)
                var total = 0
                while (true) {
                    val read = input.read(buffer)
                    if (read < 0) break
                    total += read
                    if (total > maxBytes) {
                        overflow = true
                        break
                    }
                    output.write(buffer, 0, read)
                }
            }
            if (overflow) {
                dest.delete()
                return false
            }
            dest.exists() && dest.length() > 0L
        } catch (_: Exception) {
            dest.delete()
            false
        }
    }

    private fun indexOf(haystack: ByteArray, needle: ByteArray): Int {
        outer@ for (i in 0..haystack.size - needle.size) {
            for (j in needle.indices) {
                if (haystack[i + j] != needle[j]) continue@outer
            }
            return i
        }
        return -1
    }
}
