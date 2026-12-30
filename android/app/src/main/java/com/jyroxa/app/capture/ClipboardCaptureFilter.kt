package com.jyroxa.app.capture

import java.security.MessageDigest
import java.util.Locale

data class CaptureSettingsView(
    val linkCaptureEnabled: Boolean,
    val clipboardEnabled: Boolean,
    val autoStart: Boolean,
    val exclusions: List<String>
)

enum class CaptureDecisionKind {
    IGNORE,
    PREFILL_ADD,
    START_DOWNLOAD,
    OPEN_LINK_GRABBER,
    TORRENT_UNAVAILABLE,
    CAPTURE_DISABLED,
    SITE_EXCLUDED,
    REJECTED
}

data class CaptureDecision(
    val kind: CaptureDecisionKind,
    val url: String? = null,
    val sharedText: String? = null,
    val message: String? = null
)

class SeenLinkHashes(
    initial: List<String> = emptyList(),
    private val maxEntries: Int = 40
) {
    private val hashes = LinkedHashSet<String>().apply {
        initial.map { it.trim().lowercase(Locale.ROOT) }
            .filter { it.isNotEmpty() }
            .takeLast(maxEntries)
            .forEach { add(it) }
    }

    fun encode(): String = hashes.joinToString("\n")

    fun remember(link: String) {
        val hashed = hash(link)
        hashes.remove(hashed)
        hashes.add(hashed)
        while (hashes.size > maxEntries) {
            val oldest = hashes.first()
            hashes.remove(oldest)
        }
    }

    fun contains(link: String): Boolean = hashes.contains(hash(link))

    companion object {
        fun decode(raw: String): SeenLinkHashes =
            SeenLinkHashes(raw.lineSequence().map { it.trim() }.filter { it.isNotEmpty() }.toList())

        fun hash(link: String): String {
            val normalized = link.trim().lowercase(Locale.ROOT)
            val digest = MessageDigest.getInstance("SHA-256").digest(normalized.toByteArray(Charsets.UTF_8))
            return digest.joinToString("") { byte -> "%02x".format(byte) }
        }
    }
}

class ClipboardCaptureFilter(private val seen: SeenLinkHashes) {
    fun evaluate(clipboardText: String?, settings: CaptureSettingsView): CaptureDecision {
        if (!settings.clipboardEnabled || !settings.linkCaptureEnabled) {
            return CaptureDecision(CaptureDecisionKind.IGNORE)
        }
        val text = clipboardText?.trim().orEmpty()
        if (text.isEmpty()) return CaptureDecision(CaptureDecisionKind.IGNORE)

        val parsed = LinkCaptureParser.parseSharedText(text)
        return when (parsed.kind) {
            CaptureLinkKind.MAGNET -> {
                val magnet = parsed.value ?: return CaptureDecision(CaptureDecisionKind.IGNORE)
                if (seen.contains(magnet)) {
                    CaptureDecision(CaptureDecisionKind.IGNORE)
                } else {
                    CaptureDecision(
                        kind = CaptureDecisionKind.TORRENT_UNAVAILABLE,
                        url = magnet,
                        message = CaptureMessages.TORRENT_UNAVAILABLE
                    )
                }
            }
            CaptureLinkKind.HTTP -> {
                val url = parsed.value ?: return CaptureDecision(CaptureDecisionKind.IGNORE)
                if (!parsed.downloadCandidate) return CaptureDecision(CaptureDecisionKind.IGNORE)
                if (LinkCaptureParser.isSiteExcluded(parsed.host, settings.exclusions)) {
                    return CaptureDecision(CaptureDecisionKind.IGNORE)
                }
                if (seen.contains(url)) return CaptureDecision(CaptureDecisionKind.IGNORE)
                CaptureDecision(kind = CaptureDecisionKind.PREFILL_ADD, url = url)
            }
            else -> CaptureDecision(CaptureDecisionKind.IGNORE)
        }
    }

    fun remember(link: String) {
        seen.remember(link)
    }
}
