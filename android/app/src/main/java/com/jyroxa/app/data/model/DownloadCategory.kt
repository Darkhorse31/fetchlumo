package com.jyroxa.app.data.model

import java.util.Locale

enum class DownloadCategory(val label: String) {
    ALL("All"),
    VIDEOS("Videos"),
    AUDIO("Audio"),
    DOCUMENTS("Documents"),
    ARCHIVES("Archives"),
    IMAGES("Images"),
    APPS("Apps/Programs"),
    OTHER("Other");

    fun toLinkCategory(): LinkCategory = when (this) {
        VIDEOS -> LinkCategory.VIDEO
        AUDIO -> LinkCategory.AUDIO
        DOCUMENTS -> LinkCategory.DOCUMENT
        ARCHIVES -> LinkCategory.ARCHIVE
        IMAGES -> LinkCategory.IMAGE
        APPS -> LinkCategory.EXECUTABLE
        ALL, OTHER -> LinkCategory.OTHER
    }
}

private val COMPOUND_ARCHIVE_SUFFIXES = listOf(".tar.gz", ".tar.xz", ".tar.bz2")

fun classifyDownloadCategory(fileName: String, mimeType: String? = null): DownloadCategory {
    val leaf = leafFileName(fileName)
    val fromName = categoryFromFileName(leaf)
    if (fromName != DownloadCategory.OTHER) return fromName
    return categoryFromMimeType(mimeType) ?: DownloadCategory.OTHER
}

fun filterDownloads(
    items: List<DownloadItem>,
    category: DownloadCategory,
    matchesStatus: (DownloadItem) -> Boolean
): List<DownloadItem> {
    return items.filter { item ->
        matchesStatus(item) && matchesCategory(item, category)
    }
}

fun matchesCategory(item: DownloadItem, category: DownloadCategory): Boolean {
    return category == DownloadCategory.ALL ||
        classifyDownloadCategory(item.fileName) == category
}

fun emptyDownloadsMessage(
    statusLabel: String,
    category: DownloadCategory,
    statusIsAll: Boolean
): String {
    val categoryNoun = category.label.lowercase(Locale.ROOT)
    return when {
        category == DownloadCategory.ALL && statusIsAll -> "No downloads yet"
        category == DownloadCategory.ALL -> "No ${statusLabel.lowercase(Locale.ROOT)} downloads"
        statusIsAll -> "No $categoryNoun downloads"
        else -> "No $categoryNoun downloads in $statusLabel"
    }
}

private fun leafFileName(input: String): String {
    val stripped = input.trim()
        .substringBefore('#')
        .substringBefore('?')
        .trimEnd('/', '\\')
    if (stripped.isEmpty()) return ""
    val separator = maxOf(stripped.lastIndexOf('/'), stripped.lastIndexOf('\\'))
    return if (separator >= 0) stripped.substring(separator + 1) else stripped
}

private fun categoryFromFileName(leaf: String): DownloadCategory {
    if (leaf.isBlank()) return DownloadCategory.OTHER
    val lower = leaf.lowercase(Locale.ROOT)
    if (COMPOUND_ARCHIVE_SUFFIXES.any { lower.endsWith(it) }) {
        return DownloadCategory.ARCHIVES
    }
    val dot = leaf.lastIndexOf('.')
    if (dot <= 0 || dot == leaf.lastIndex) return DownloadCategory.OTHER
    val extension = leaf.substring(dot + 1)
    return fromLinkCategory(GrabbedLink.detectCategory(extension))
}

private fun fromLinkCategory(category: LinkCategory): DownloadCategory = when (category) {
    LinkCategory.VIDEO -> DownloadCategory.VIDEOS
    LinkCategory.AUDIO -> DownloadCategory.AUDIO
    LinkCategory.ARCHIVE -> DownloadCategory.ARCHIVES
    LinkCategory.DOCUMENT -> DownloadCategory.DOCUMENTS
    LinkCategory.IMAGE -> DownloadCategory.IMAGES
    LinkCategory.EXECUTABLE -> DownloadCategory.APPS
    LinkCategory.ALL, LinkCategory.OTHER -> DownloadCategory.OTHER
}

private fun categoryFromMimeType(mimeType: String?): DownloadCategory? {
    val type = mimeType?.substringBefore(';')?.trim()?.lowercase(Locale.ROOT).orEmpty()
    if (type.isEmpty()) return null
    return when {
        type.startsWith("video/") -> DownloadCategory.VIDEOS
        type.startsWith("audio/") -> DownloadCategory.AUDIO
        type.startsWith("image/") -> DownloadCategory.IMAGES
        type.startsWith("text/") -> DownloadCategory.DOCUMENTS
        type in DOCUMENT_MIME_TYPES -> DownloadCategory.DOCUMENTS
        type in ARCHIVE_MIME_TYPES -> DownloadCategory.ARCHIVES
        type in APP_MIME_TYPES -> DownloadCategory.APPS
        else -> null
    }
}

private val DOCUMENT_MIME_TYPES = setOf(
    "application/pdf",
    "application/msword",
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    "application/vnd.ms-excel",
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    "application/vnd.ms-powerpoint",
    "application/vnd.openxmlformats-officedocument.presentationml.presentation",
    "application/epub+zip",
    "application/rtf"
)

private val ARCHIVE_MIME_TYPES = setOf(
    "application/zip",
    "application/x-zip-compressed",
    "application/x-rar-compressed",
    "application/vnd.rar",
    "application/x-7z-compressed",
    "application/gzip",
    "application/x-gzip",
    "application/x-tar",
    "application/x-bzip2",
    "application/x-xz"
)

private val APP_MIME_TYPES = setOf(
    "application/vnd.android.package-archive",
    "application/x-msdownload",
    "application/x-msdos-program",
    "application/x-executable",
    "application/x-apple-diskimage",
    "application/vnd.debian.binary-package"
)
