// Pure LinkGrabber package helpers: grouping, safe paths, priority and stats.
import { reviewCategory, type ReviewLink } from "./linkgrabber-filters.ts";

export const DEFAULT_PACKAGE_NAME = "Package";
export const MAX_SEGMENT_LENGTH = 100;
export const MAX_RELATIVE_PATH_LENGTH = 240;
export const DEFAULT_NAMING_TEMPLATE = "{package}/{name}";

/* ------------------------------------------------------------------ */
/* Safe path segments                                                  */
/* ------------------------------------------------------------------ */

const INVALID_CHARS = new Set(["<", ">", ":", '"', "/", "\\", "|", "?", "*"]);
const RESERVED_NAME = /^(con|prn|aux|nul|com[0-9¹²³]|lpt[0-9¹²³]|conin\$|conout\$)$/i;

function isControl(code: number): boolean {
  return code < 0x20 || (code >= 0x7f && code <= 0x9f);
}

function trimSegment(value: string): string {
  return value.trim().replace(/[.\s]+$/, "");
}

function truncateSegment(value: string, max: number): string {
  if (value.length <= max) return value;
  const dot = value.lastIndexOf(".");
  const ext = dot > 0 && value.length - dot <= 16 && value.length - dot < max ? value.slice(dot) : "";
  let stem = value.slice(0, max - ext.length);
  const last = stem.charCodeAt(stem.length - 1);
  if (last >= 0xd800 && last <= 0xdbff) stem = stem.slice(0, -1);
  return trimSegment(ext ? `${trimSegment(stem)}${ext}` : stem);
}

/** Returns a safe single path segment, or "" when nothing usable remains. */
function cleanSegment(raw: string, max = MAX_SEGMENT_LENGTH): string {
  let value = raw.trim().replace(/^[\\/]+/, "");
  value = value.replace(/^[a-z]:(?=[\\/]|$)/i, "").replace(/^[\\/]+/, "");
  value = Array.from(value, (ch) => (INVALID_CHARS.has(ch) || isControl(ch.charCodeAt(0)) ? "_" : ch)).join("");
  value = truncateSegment(trimSegment(value), max);
  if (!value) return "";
  const base = value.split(".")[0].trimEnd();
  if (RESERVED_NAME.test(base)) value = truncateSegment(`_${value}`, max);
  return value;
}

export function sanitizePathSegment(value: string | null | undefined): string {
  return cleanSegment(typeof value === "string" ? value : "") || DEFAULT_PACKAGE_NAME;
}

export function sanitizePackageName(value: string | null | undefined): string {
  return sanitizePathSegment(value);
}

function splitPath(value: string): string[] {
  return value.split(/[\\/]+/);
}

/** Joins already-clean segments within the total length bound. */
function boundSegments(segments: readonly string[], keepLast = false): string[] {
  const length = (list: readonly string[]) => list.reduce((n, s, i) => n + s.length + (i > 0 ? 1 : 0), 0);
  if (length(segments) <= MAX_RELATIVE_PATH_LENGTH) return [...segments];

  const tail = keepLast && segments.length > 1 ? segments[segments.length - 1] : "";
  const head = tail ? segments.slice(0, -1) : segments;
  let budget = MAX_RELATIVE_PATH_LENGTH - (tail ? tail.length + 1 : 0);
  const out: string[] = [];
  for (const segment of head) {
    const cost = out.length > 0 ? 1 : 0;
    const room = budget - cost;
    if (room <= 0) break;
    const fitted = segment.length <= room ? segment : cleanSegment(segment, room);
    if (!fitted) break;
    out.push(fitted);
    budget -= fitted.length + cost;
    if (fitted !== segment) break;
  }
  if (tail) out.push(tail);
  return out;
}

export function sanitizeRelativePath(value: string | null | undefined): string {
  if (typeof value !== "string") return "";
  return boundSegments(splitPath(value).map((s) => cleanSegment(s)).filter(Boolean)).join("/");
}

/** Appends a safe relative path to a destination folder using that folder's separator. */
export function joinDestination(destination: string, relative: string): string {
  const safe = sanitizeRelativePath(relative);
  if (!safe) return destination;
  const windows = destination.includes("\\") || /^[a-z]:$/i.test(destination);
  const sep = windows ? "\\" : "/";
  const base = destination.replace(/[\\/]+$/, "");
  return `${base}${sep}${safe.split("/").join(sep)}`;
}

/* ------------------------------------------------------------------ */
/* Grouping                                                            */
/* ------------------------------------------------------------------ */

export type PackageGrouping = "host" | "category" | "user";
export type PackagePriority = "high" | "normal" | "low";

export interface PackageLink extends ReviewLink {
  selected?: boolean;
  status?: string | null;
}

export type PackagedLink<T extends ReviewLink = PackageLink> = T & { relativePath: string };

export interface LinkPackage<T extends ReviewLink = PackageLink> {
  name: string;
  items: PackagedLink<T>[];
  priority: PackagePriority;
}

export interface GroupOptions {
  by: PackageGrouping;
  userPackageName?: string;
}

function parseUrl(url: string): URL | null {
  try {
    return new URL(url.trim());
  } catch {
    return null;
  }
}

export function linkDomain(url: string): string {
  const host = parseUrl(url)?.hostname.toLowerCase().replace(/\.$/, "") ?? "";
  return host.replace(/^www\./, "");
}

function decodeSegment(value: string): string {
  try {
    return decodeURIComponent(value);
  } catch {
    return value;
  }
}

/** Safe relative folder path built from the directories of a URL path. */
export function relativePathFromUrl(url: string): string {
  const parsed = parseUrl(url);
  if (!parsed) return "";
  const dirs = parsed.pathname.split("/").slice(0, -1);
  const segments = dirs.map((dir) => cleanSegment(decodeSegment(dir))).filter(Boolean);
  return boundSegments(segments).join("/");
}

function groupName(item: ReviewLink, options: GroupOptions): string {
  if (options.by === "host") return sanitizePackageName(linkDomain(item.url) || "Unknown host");
  if (options.by === "category") return sanitizePackageName(reviewCategory(item));
  const user = options.userPackageName?.trim();
  return sanitizePackageName(user || item.package || item.packageName);
}

export function groupPackageLinks<T extends ReviewLink>(items: readonly T[], options: GroupOptions): LinkPackage<T>[] {
  const groups = new Map<string, LinkPackage<T>>();
  for (const item of items) {
    const name = groupName(item, options);
    let pkg = groups.get(name);
    if (!pkg) {
      pkg = { name, items: [], priority: "normal" };
      groups.set(name, pkg);
    }
    pkg.items.push({ ...item, relativePath: relativePathFromUrl(item.url) });
  }
  return Array.from(groups.values());
}

/* ------------------------------------------------------------------ */
/* Naming templates                                                    */
/* ------------------------------------------------------------------ */

export interface NamingContext {
  package?: string | null;
  category?: string | null;
  domain?: string | null;
  name?: string | null;
  ext?: string | null;
  index?: number | string | null;
}

export interface ResolvedPath {
  path: string;
  segments: string[];
  sanitized: boolean;
}

const TOKENS = new Set(["package", "category", "domain", "name", "ext", "index"]);

export function resolveNamingTemplate(template: string, context: NamingContext): ResolvedPath {
  const source = typeof template === "string" ? template : "";
  let sanitized = false;
  const segments: string[] = [];

  if (/^[\\/]/.test(source.trim())) sanitized = true;
  for (const part of splitPath(source)) {
    if (part === "") continue;
    const expanded = part.replace(/\{([^{}]*)\}/g, (_match, token: string) => {
      if (!TOKENS.has(token)) {
        sanitized = true;
        return "";
      }
      const value = context[token as keyof NamingContext];
      return value == null ? "" : String(value);
    });
    const clean = cleanSegment(expanded);
    if (clean !== expanded) sanitized = true;
    if (clean) segments.push(clean);
  }

  if (segments.length === 0) {
    return { path: DEFAULT_PACKAGE_NAME, segments: [DEFAULT_PACKAGE_NAME], sanitized: true };
  }
  const bounded = boundSegments(segments, true);
  const path = bounded.join("/");
  if (path !== segments.join("/")) sanitized = true;
  return { path, segments: bounded, sanitized };
}

export function fileExtension(filename: string): string {
  const dot = filename.lastIndexOf(".");
  return dot > 0 && dot < filename.length - 1 ? filename.slice(dot + 1) : "";
}

export interface PackageLayout {
  /** Full relative path shown to the user. */
  path: string;
  /** Folder path relative to the download destination. */
  subfolder: string;
  filename: string;
  sanitized: boolean;
}

/**
 * Lays out one packaged item: template folders, then the item's URL subfolder,
 * then the filename. A trailing template segment using {name} or {ext} is the filename.
 */
export function resolvePackageLayout(template: string, item: PackagedLink<ReviewLink>, packageName: string, index: number): PackageLayout {
  const original = item.filename || decodeSegment(parseUrl(item.url)?.pathname.split("/").pop() || "") || "download.bin";
  const resolved = resolveNamingTemplate(template, {
    package: packageName,
    category: reviewCategory(item),
    domain: linkDomain(item.url),
    name: original,
    ext: fileExtension(original),
    index,
  });
  const parts = splitPath(typeof template === "string" ? template : "").filter(Boolean);
  const lastPart = parts[parts.length - 1] ?? "";
  const namesFile = /\{(name|ext)\}/.test(lastPart) && resolved.segments.length > 0;
  const folders = namesFile ? resolved.segments.slice(0, -1) : resolved.segments;
  const chosen = namesFile && lastPart !== "{name}" ? resolved.segments[resolved.segments.length - 1] : original;
  const filename = sanitizePathSegment(chosen);
  const nested = item.relativePath ? item.relativePath.split("/") : [];
  const subfolder = boundSegments([...folders, ...nested]).join("/");
  return {
    path: subfolder ? `${subfolder}/${filename}` : filename,
    subfolder,
    filename,
    sanitized: resolved.sanitized || filename !== chosen,
  };
}

/* ------------------------------------------------------------------ */
/* Priority and stats                                                  */
/* ------------------------------------------------------------------ */

function priorityRank(priority: unknown): number {
  if (priority === "high") return 0;
  if (priority === "low") return 2;
  return 1;
}

export function sortPackagesByPriority<T extends { priority?: PackagePriority | string | null }>(packages: readonly T[]): T[] {
  return packages
    .map((pkg, index) => ({ pkg, index }))
    .sort((a, b) => priorityRank(a.pkg.priority) - priorityRank(b.pkg.priority) || a.index - b.index)
    .map(({ pkg }) => pkg);
}

export interface PackageStatsItem {
  size?: number | null;
  selected?: boolean;
  status?: string | null;
}

export interface PackageStats {
  total: number;
  selected: number;
  completed: number;
  failed: number;
  knownBytes: number;
  unknownSizeCount: number;
}

function statusOf(item: PackageStatsItem): string {
  return typeof item.status === "string" ? item.status.trim().toLowerCase() : "";
}

export function computePackageStats(items: readonly PackageStatsItem[]): PackageStats {
  const stats: PackageStats = { total: items.length, selected: 0, completed: 0, failed: 0, knownBytes: 0, unknownSizeCount: 0 };
  for (const item of items) {
    if (item.selected) stats.selected++;
    const status = statusOf(item);
    if (status === "completed" || status === "done") stats.completed++;
    else if (status === "failed") stats.failed++;
    const size = item.size;
    if (typeof size === "number" && Number.isFinite(size) && size > 0) stats.knownBytes += size;
    else stats.unknownSizeCount++;
  }
  return stats;
}

export function failedItemsInPackage<T extends PackageStatsItem>(pkg: { items: readonly T[] }): T[] {
  return pkg.items.filter((item) => statusOf(item) === "failed");
}
