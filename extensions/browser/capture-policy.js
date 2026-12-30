import { categoryForExtension } from "./intercept.js";
import { extOf } from "./handoff-dedupe.js";

export const CAPTURE_POLICY_KEY = "fetchlumoCapturePolicy";

export const CATEGORY_KEYS = ["archives", "programs", "video", "audio", "documents", "iso"];

export function normalizeDomain(input) {
  if (typeof input !== "string") return "";
  let s = input.trim().toLowerCase();
  if (!s) return "";
  s = s.replace(/^[a-z][a-z0-9+.-]*:\/\//, "");
  s = s.split(/[/?#]/)[0];
  s = s.replace(/^(\*\.)+/, "").replace(/^\.+/, "");
  s = s.replace(/:\d+$/, "");
  s = s.replace(/\.+$/, "");
  if (!s || /\s/.test(s)) return "";
  if (!/^[a-z0-9.-]+$/.test(s)) return "";
  if (s.startsWith("-") || s.endsWith("-") || s.includes("..")) return "";
  return s;
}

export function normalizeDomainList(input) {
  const items = Array.isArray(input)
    ? input
    : typeof input === "string"
      ? input.split(/[\s,;]+/)
      : [];
  const seen = new Set();
  const out = [];
  for (const raw of items) {
    const d = normalizeDomain(raw);
    if (d && !seen.has(d)) {
      seen.add(d);
      out.push(d);
    }
  }
  return out;
}

export function isDomainExcluded(hostname, excludedDomains) {
  const host = normalizeDomain(hostname);
  if (!host || !Array.isArray(excludedDomains) || excludedDomains.length === 0) {
    return false;
  }
  for (const domain of excludedDomains) {
    if (!domain) continue;
    if (host === domain || host.endsWith("." + domain)) {
      return true;
    }
  }
  return false;
}

export function normalizeExtension(input) {
  if (typeof input !== "string") return "";
  const s = input.trim().toLowerCase().replace(/^\.+/, "");
  if (!s || /[\s/\\]/.test(s)) return "";
  return s;
}

export function normalizeExtensionList(input) {
  const items = Array.isArray(input)
    ? input
    : typeof input === "string"
      ? input.split(/[\s,;]+/)
      : [];
  const seen = new Set();
  const out = [];
  for (const raw of items) {
    const ext = normalizeExtension(raw);
    if (ext && !seen.has(ext)) {
      seen.add(ext);
      out.push(ext);
    }
  }
  return out;
}

export function normalizeMinSizeMB(value) {
  if (value === "" || value === null || value === undefined) return 0;
  const n = Number(value);
  if (!Number.isFinite(n) || n <= 0) return 0;
  return n;
}

export function normalizeCapturePolicy(raw) {
  const src = raw && typeof raw === "object" ? raw : {};
  let fileTypes = null;
  if (src.fileTypes && typeof src.fileTypes === "object") {
    fileTypes = {};
    for (const k of CATEGORY_KEYS) {
      if (typeof src.fileTypes[k] === "boolean") {
        fileTypes[k] = src.fileTypes[k];
      }
    }
    if (Object.keys(fileTypes).length === 0) fileTypes = null;
  }
  return {
    excludedDomains: normalizeDomainList(src.excludedDomains),
    includeExtensions: normalizeExtensionList(src.includeExtensions),
    excludeExtensions: normalizeExtensionList(src.excludeExtensions),
    minSizeMB: normalizeMinSizeMB(src.minSizeMB),
    fileTypes,
  };
}

function hostnameOf(item) {
  if (item?.hostname) return item.hostname;
  if (!item?.url) return "";
  try {
    return new URL(item.url).hostname;
  } catch {
    return "";
  }
}

export function resolveCategoryOverrides(existingFileTypes, displayedCategories, currentCategories) {
  if (existingFileTypes && typeof existingFileTypes === "object") {
    return { ...currentCategories };
  }
  const changed = Object.keys(currentCategories || {}).some(
    (key) => Boolean(currentCategories[key]) !== Boolean(displayedCategories?.[key])
  );
  return changed ? { ...currentCategories } : null;
}

function matchesExtensionEntry(name, ext, entry) {
  if (!entry) return false;
  if (ext && ext === entry) return true;
  const lowerName = String(name || "").split(/[?#]/)[0].trim().toLowerCase();
  return lowerName.endsWith(`.${entry}`);
}

export function evaluateCapturePolicy(item, settings, rawPolicy) {
  if (!settings?.enabled) return false;
  const policy = normalizeCapturePolicy(rawPolicy);
  const allExcluded = normalizeDomainList([
    ...(Array.isArray(settings.disabledHosts) ? settings.disabledHosts : []),
    ...policy.excludedDomains,
  ]);
  if (isDomainExcluded(hostnameOf(item), allExcluded)) {
    return false;
  }

  const name = item?.filename || item?.suggestedFilename || item?.url || "";
  const ext = extOf(name);

  if (
    policy.excludeExtensions.length > 0 &&
    policy.excludeExtensions.some((entry) => matchesExtensionEntry(name, ext, entry))
  ) {
    return false;
  }

  const policyMinBytes = Math.round(policy.minSizeMB * 1024 * 1024);
  const appMinBytes = settings.minSizeBytes ?? 0;
  const effectiveMinBytes = policyMinBytes > 0 ? policyMinBytes : appMinBytes;

  if (policy.includeExtensions.length > 0) {
    if (!policy.includeExtensions.some((entry) => matchesExtensionEntry(name, ext, entry))) {
      return false;
    }
    const bytes = item?.totalBytes ?? item?.bytesReceived ?? 0;
    if (effectiveMinBytes > 0 && bytes > 0 && bytes < effectiveMinBytes) {
      return false;
    }
    return true;
  }

  const bytes = item?.totalBytes ?? item?.bytesReceived ?? 0;
  if (effectiveMinBytes > 0 && bytes > 0 && bytes < effectiveMinBytes) {
    return false;
  }

  // Capture any file type unless the user unchecked that category in the popup.
  if (policy.fileTypes) {
    const category = categoryForExtension(ext);
    if (category && policy.fileTypes[category] === false) {
      return false;
    }
  }

  return true;
}
