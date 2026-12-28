// Pure LinkGrabber review helpers: filtering, duplicate detection and manifests.
import type { FileCategory } from "./api";
import { getFileCategory } from "./formatters.ts";

export interface ReviewLink {
  url: string;
  filename?: string | null;
  mime?: string | null;
  size?: number | null;
  category?: FileCategory;
  package?: string | null;
  packageName?: string | null;
}

/* ------------------------------------------------------------------ */
/* Filtering                                                           */
/* ------------------------------------------------------------------ */

export const MAX_REGEX_LENGTH = 200;
const MAX_REGEX_SUBJECT_LENGTH = 2048;

export interface LinkFilter {
  categories?: readonly FileCategory[];
  domain?: string;
  search?: string;
  useRegex?: boolean;
  hideDuplicates?: boolean;
}

export type SearchPattern =
  | { ok: true; mode: "none" | "substring" | "regex"; test: (value: string) => boolean }
  | { ok: false; mode: "substring"; error: string; test: (value: string) => boolean };

export interface FilterResult<T> {
  items: T[];
  search: SearchPattern;
}

function substringTest(query: string): (value: string) => boolean {
  const needle = query.toLowerCase();
  return (value) => value.toLowerCase().includes(needle);
}

function invalidRegex(query: string, error: string): SearchPattern {
  return { ok: false, mode: "substring", error, test: substringTest(query) };
}

/** Detects repeated groups that contain repetition or alternation, e.g. (a+)+ or (a|aa)*. */
function hasNestedQuantifier(pattern: string): boolean {
  const groups: boolean[] = [];
  let inClass = false;
  for (let i = 0; i < pattern.length; i++) {
    const ch = pattern[i];
    if (ch === "\\") {
      i++;
      continue;
    }
    if (inClass) {
      if (ch === "]") inClass = false;
      continue;
    }
    if (ch === "[") {
      inClass = true;
    } else if (ch === "(") {
      groups.push(false);
      if (pattern[i + 1] === "?") i++;
    } else if (ch === ")") {
      const inner = groups.pop() ?? false;
      const next = pattern[i + 1];
      const repeated = next === "+" || next === "*" || (next === "{" && /^\{\d+,\d*\}|^\{\d{2,}\}/.test(pattern.slice(i + 1)));
      if (inner && repeated) return true;
      if (groups.length && (inner || repeated)) groups[groups.length - 1] = true;
    } else if (groups.length && (ch === "+" || ch === "*" || ch === "|" || ch === "{")) {
      groups[groups.length - 1] = true;
    }
  }
  return false;
}

export function parseSearch(query: string, useRegex = false): SearchPattern {
  const trimmed = (query ?? "").trim();
  if (!trimmed) return { ok: true, mode: "none", test: () => true };
  if (!useRegex) return { ok: true, mode: "substring", test: substringTest(trimmed) };

  if (trimmed.length > MAX_REGEX_LENGTH) {
    return invalidRegex(trimmed, `Regex is too long (maximum ${MAX_REGEX_LENGTH} characters).`);
  }

  let source = trimmed;
  let flags = "i";
  const literal = /^\/(.+)\/([a-z]*)$/s.exec(trimmed);
  if (literal) {
    source = literal[1];
    flags = literal[2];
  }

  if (hasNestedQuantifier(source)) {
    return invalidRegex(trimmed, "Regex is too complex (nested repetition).");
  }

  try {
    // Validate the flags as written, then drop the stateful ones.
    new RegExp(source, flags);
    const regex = new RegExp(source, flags.replace(/[gy]/g, ""));
    return {
      ok: true,
      mode: "regex",
      test: (value) => regex.test(value.slice(0, MAX_REGEX_SUBJECT_LENGTH)),
    };
  } catch (e) {
    return invalidRegex(trimmed, e instanceof Error ? e.message : "Invalid regular expression.");
  }
}

function normalizeDomain(raw: string): string {
  let value = raw.trim().toLowerCase();
  if (!value) return "";
  if (/^[a-z][a-z0-9+.-]*:\/\//.test(value)) {
    try {
      return new URL(value).hostname.replace(/\.$/, "");
    } catch {
      return value;
    }
  }
  value = value.replace(/^\*?\.+/, "").split(/[/?#]/)[0];
  if (value.startsWith("[")) return value.replace(/\]:\d*$/, "]");
  return value.replace(/:\d*$/, "").replace(/\.$/, "");
}

export function matchesDomain(url: string, domain: string): boolean {
  const domains = (domain ?? "").split(",").map(normalizeDomain).filter(Boolean);
  if (domains.length === 0) return true;
  let host: string;
  try {
    host = new URL(url.trim()).hostname.toLowerCase().replace(/\.$/, "");
  } catch {
    return false;
  }
  return domains.some((d) => host === d || host.endsWith(`.${d}`));
}

export function reviewCategory(item: ReviewLink): FileCategory {
  return item.category ?? getFileCategory(item.filename || item.url, item.mime);
}

function packageOf(item: ReviewLink): string {
  return item.package || item.packageName || "";
}

export function filterLinks<T extends ReviewLink>(items: readonly T[], filter: LinkFilter = {}): FilterResult<T> {
  const search = parseSearch(filter.search ?? "", Boolean(filter.useRegex));
  const categories = new Set(filter.categories ?? []);
  const duplicates = filter.hideDuplicates ? markDuplicates(items).entries : null;

  const result = items.filter((item, index) => {
    if (duplicates?.[index].isDuplicate) return false;
    if (categories.size > 0 && !categories.has(reviewCategory(item))) return false;
    if (filter.domain && !matchesDomain(item.url, filter.domain)) return false;
    if (search.mode === "none") return true;
    return [item.filename || "", item.url, packageOf(item)].some((value) => value !== "" && search.test(value));
  });
  return { items: result, search };
}

/* ------------------------------------------------------------------ */
/* Duplicates                                                          */
/* ------------------------------------------------------------------ */

export interface DuplicateEntry<T> {
  item: T;
  index: number;
  isDuplicate: boolean;
  /** Index of the first occurrence when this entry is a duplicate. */
  duplicateOf: number | null;
}

export interface DuplicateReport<T> {
  entries: DuplicateEntry<T>[];
  totalCount: number;
  uniqueCount: number;
  duplicateCount: number;
}

/** Exact request identity: only surrounding whitespace is ignored. */
export function duplicateKey(url: string): string {
  return url.trim();
}

export function markDuplicates<T extends { url: string }>(items: readonly T[]): DuplicateReport<T> {
  const firstSeen = new Map<string, number>();
  let duplicateCount = 0;
  const entries = items.map((item, index) => {
    const key = duplicateKey(item.url);
    const first = firstSeen.get(key);
    if (first === undefined) {
      firstSeen.set(key, index);
      return { item, index, isDuplicate: false, duplicateOf: null };
    }
    duplicateCount++;
    return { item, index, isDuplicate: true, duplicateOf: first };
  });
  return { entries, totalCount: items.length, uniqueCount: firstSeen.size, duplicateCount };
}

export function removeDuplicates<T extends { url: string }>(items: readonly T[]): T[] {
  return markDuplicates(items).entries.filter((e) => !e.isDuplicate).map((e) => e.item);
}

/* ------------------------------------------------------------------ */
/* Manifest import                                                     */
/* ------------------------------------------------------------------ */

export const MANIFEST_FORMAT = "fetchlumo-linkgrabber-manifest";
export const MANIFEST_VERSION = 1;
export const MAX_MANIFEST_LENGTH = 10 * 1024 * 1024;

export type ManifestKind = "txt" | "csv" | "json";

export interface ManifestItem {
  url: string;
  filename?: string;
  package?: string;
  size?: number;
}

export interface LinkManifest {
  format: typeof MANIFEST_FORMAT;
  version: typeof MANIFEST_VERSION;
  items: ManifestItem[];
}

export interface RejectedRow {
  line: number;
  reason: string;
  raw?: string;
}

export interface ImportResult {
  kind: ManifestKind;
  items: ManifestItem[];
  rejected: RejectedRow[];
}

const UNSAFE_SCHEMES = new Set(["javascript", "file", "data", "blob", "vbscript", "about", "chrome", "filesystem"]);

type UrlCheck = { ok: true; url: string } | { ok: false; reason: string };

export function validateManifestUrl(value: unknown): UrlCheck {
  if (typeof value !== "string") return { ok: false, reason: "Missing URL" };
  const url = value.trim();
  if (!url) return { ok: false, reason: "Missing URL" };

  const scheme = /^([a-z][a-z0-9+.-]*):/i.exec(url)?.[1].toLowerCase();
  if (!scheme) return { ok: false, reason: "Not a valid URL" };
  if (UNSAFE_SCHEMES.has(scheme)) return { ok: false, reason: `Unsafe URL scheme "${scheme}:"` };
  if (scheme !== "http" && scheme !== "https") return { ok: false, reason: `Unsupported URL scheme "${scheme}:"` };
  if (!/^https?:\/\/[^/\\]/i.test(url)) return { ok: false, reason: "Malformed URL" };
  if (/\s/.test(url) || Array.from(url).some((c) => c.charCodeAt(0) < 0x20 || c.charCodeAt(0) === 0x7f)) {
    return { ok: false, reason: "Malformed URL" };
  }
  try {
    if (!new URL(url).hostname) return { ok: false, reason: "Malformed URL" };
  } catch {
    return { ok: false, reason: "Malformed URL" };
  }
  return { ok: true, url };
}

function reject(result: ImportResult, line: number, reason: string, raw?: string) {
  result.rejected.push(raw === undefined ? { line, reason } : { line, reason, raw: raw.slice(0, 200) });
}

function stripBom(text: string): string {
  return text.charCodeAt(0) === 0xfeff ? text.slice(1) : text;
}

function parseTxt(text: string, result: ImportResult) {
  text.split(/\r\n|\r|\n/).forEach((rawLine, i) => {
    const line = rawLine.trim();
    if (!line || line.startsWith("#")) return;
    const check = validateManifestUrl(line);
    if (check.ok) result.items.push({ url: check.url });
    else reject(result, i + 1, check.reason, line);
  });
}

interface CsvRow {
  line: number;
  fields: string[];
  error?: string;
}

function parseCsvRows(text: string): CsvRow[] {
  const rows: CsvRow[] = [];
  let fields: string[] = [];
  let field = "";
  let line = 1;
  let rowLine = 1;
  let inQuotes = false;
  let closedQuote = false;
  let error: string | undefined;

  const endField = () => {
    fields.push(field);
    field = "";
    closedQuote = false;
  };
  const endRow = () => {
    endField();
    if (error || fields.some((f) => f.trim() !== "")) rows.push({ line: rowLine, fields, error });
    fields = [];
    error = undefined;
  };

  for (let i = 0; i < text.length; i++) {
    const ch = text[i];
    const isNewline = ch === "\n" || ch === "\r";
    if (inQuotes) {
      if (ch === '"') {
        if (text[i + 1] === '"') {
          field += '"';
          i++;
        } else {
          inQuotes = false;
          closedQuote = true;
        }
      } else {
        if (ch === "\n" || (ch === "\r" && text[i + 1] !== "\n")) line++;
        field += ch;
      }
      continue;
    }
    if (isNewline) {
      if (ch === "\r" && text[i + 1] === "\n") i++;
      endRow();
      line++;
      rowLine = line;
    } else if (ch === ",") {
      endField();
    } else if (closedQuote) {
      if (ch.trim() !== "") error ??= "Unexpected text after closing quote";
    } else if (ch === '"') {
      if (field.trim() === "") {
        field = "";
        inQuotes = true;
      } else {
        error ??= "Unexpected quote in unquoted field";
        field += ch;
      }
    } else {
      field += ch;
    }
  }
  if (inQuotes) error = "Unterminated quoted field";
  if (field !== "" || fields.length > 0 || closedQuote || error) endRow();
  return rows;
}

type CsvColumn = "url" | "filename" | "package" | "size";

const CSV_HEADERS: Record<string, CsvColumn> = {
  url: "url",
  link: "url",
  href: "url",
  uri: "url",
  filename: "filename",
  name: "filename",
  file: "filename",
  package: "package",
  packagename: "package",
  size: "size",
  filesize: "size",
  bytes: "size",
};

function csvHeader(field: string): CsvColumn | undefined {
  const key = field.trim().toLowerCase().replace(/[\s_-]/g, "");
  return Object.prototype.hasOwnProperty.call(CSV_HEADERS, key) ? CSV_HEADERS[key] : undefined;
}

function parseSize(value: unknown): number | null | undefined {
  if (value === undefined || value === null) return undefined;
  if (typeof value === "string") {
    const trimmed = value.trim();
    if (!trimmed) return undefined;
    if (!/^\d+$/.test(trimmed)) return null;
    value = Number(trimmed);
  }
  return typeof value === "number" && Number.isSafeInteger(value) && value >= 0 ? value : null;
}

function buildItem(url: string, filename?: string, pkg?: string, size?: number): ManifestItem {
  const item: ManifestItem = { url };
  if (filename?.trim()) item.filename = filename.trim();
  if (pkg?.trim()) item.package = pkg.trim();
  if (size !== undefined) item.size = size;
  return item;
}

function parseCsv(text: string, result: ImportResult) {
  const rows = parseCsvRows(text);
  if (rows.length === 0) return;

  const first = rows[0];
  const headerCols = first.fields.map(csvHeader);
  const hasHeader = !first.error && headerCols.includes("url");
  const columns = new Map<CsvColumn, number>();
  if (hasHeader) {
    headerCols.forEach((col, idx) => {
      if (col && !columns.has(col)) columns.set(col, idx);
    });
  } else {
    columns.set("url", 0);
  }

  for (const row of hasHeader ? rows.slice(1) : rows) {
    const raw = row.fields.join(",");
    if (row.error) {
      reject(result, row.line, row.error, raw);
      continue;
    }
    const width = hasHeader ? first.fields.length : 1;
    if (row.fields.slice(width).some((f) => f.trim() !== "")) {
      reject(result, row.line, `Expected ${width} column${width === 1 ? "" : "s"}, found ${row.fields.length}`, raw);
      continue;
    }
    const get = (col: CsvColumn) => {
      const idx = columns.get(col);
      return idx === undefined ? undefined : row.fields[idx];
    };
    const check = validateManifestUrl(get("url"));
    if (!check.ok) {
      reject(result, row.line, check.reason, raw);
      continue;
    }
    const size = parseSize(get("size"));
    if (size === null) {
      reject(result, row.line, "Invalid size (expected a whole number of bytes)", raw);
      continue;
    }
    result.items.push(buildItem(check.url, get("filename"), get("package"), size));
  }
}

/** Finds the source line on which each element of the top-level "items" array starts. */
function jsonItemLines(text: string): number[] {
  const lines: number[] = [];
  let depth = 0;
  let line = 1;
  let lastKey = "";
  let inItems = false;
  let expectItem = false;

  for (let i = 0; i < text.length; i++) {
    const ch = text[i];
    if (ch === "\n") {
      line++;
      continue;
    }
    if (ch === " " || ch === "\t" || ch === "\r") continue;

    if (inItems && depth === 2 && expectItem && ch !== "]") {
      lines.push(line);
      expectItem = false;
    }

    if (ch === '"') {
      const start = i;
      i++;
      while (i < text.length && text[i] !== '"') {
        if (text[i] === "\\") i++;
        i++;
      }
      if (depth === 1) {
        try {
          lastKey = JSON.parse(text.slice(start, i + 1)) as string;
        } catch {
          lastKey = "";
        }
      }
    } else if (ch === "{" || ch === "[") {
      if (depth === 1 && ch === "[" && lastKey === "items") {
        inItems = true;
        expectItem = true;
        lines.length = 0;
      }
      depth++;
    } else if (ch === "}" || ch === "]") {
      depth--;
      if (depth === 1) inItems = false;
    } else if (ch === "," && inItems && depth === 2) {
      expectItem = true;
    }
  }
  return lines;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function optionalString(value: unknown): string | null | undefined {
  if (value === undefined || value === null) return undefined;
  return typeof value === "string" ? value : null;
}

function parseJson(text: string, result: ImportResult) {
  let data: unknown;
  try {
    data = JSON.parse(text);
  } catch (e) {
    const message = e instanceof Error ? e.message : "parse error";
    const line = Number(/line (\d+)/.exec(message)?.[1] ?? 1);
    reject(result, line, `Invalid JSON: ${message}`);
    return;
  }
  if (!isRecord(data)) {
    reject(result, 1, "Manifest must be a JSON object");
    return;
  }
  if (data.format !== MANIFEST_FORMAT) {
    reject(result, 1, `Unsupported manifest format (expected "${MANIFEST_FORMAT}")`);
    return;
  }
  if (data.version !== MANIFEST_VERSION) {
    reject(result, 1, `Unsupported manifest version (expected ${MANIFEST_VERSION})`);
    return;
  }
  if (!Array.isArray(data.items)) {
    reject(result, 1, 'Manifest "items" must be an array');
    return;
  }

  const lines = jsonItemLines(text);
  data.items.forEach((entry: unknown, index) => {
    const line = lines[index] ?? 1;
    const label = `Item ${index + 1}`;
    if (!isRecord(entry)) {
      reject(result, line, `${label}: expected an object`);
      return;
    }
    const check = validateManifestUrl(entry.url);
    if (!check.ok) {
      reject(result, line, `${label}: ${check.reason}`, typeof entry.url === "string" ? entry.url : undefined);
      return;
    }
    const filename = optionalString(entry.filename);
    const pkg = optionalString(entry.package ?? entry.packageName);
    if (filename === null || pkg === null) {
      reject(result, line, `${label}: filename and package must be text`, check.url);
      return;
    }
    const size = parseSize(entry.size);
    if (size === null) {
      reject(result, line, `${label}: invalid size`, check.url);
      return;
    }
    result.items.push(buildItem(check.url, filename, pkg, size));
  });
}

export function detectManifestKind(content: string, filename?: string): ManifestKind {
  const ext = filename?.trim().toLowerCase().split(".").pop();
  if (ext === "txt" || ext === "csv" || ext === "json") return ext;
  const head = stripBom(content).trimStart();
  if (head.startsWith("{") || head.startsWith("[")) return "json";
  const firstLine = head.split(/\r\n|\r|\n/, 1)[0];
  if (firstLine.startsWith('"') || firstLine.split(",").some((f) => csvHeader(f) === "url")) return "csv";
  return "txt";
}

export function importManifest(content: string, kindOrFilename?: ManifestKind | string): ImportResult {
  const text = typeof content === "string" ? stripBom(content) : "";
  const kind = detectManifestKind(text, kindOrFilename);
  const result: ImportResult = { kind, items: [], rejected: [] };
  if (typeof content !== "string") {
    reject(result, 1, "Manifest content must be text");
    return result;
  }
  if (text.length > MAX_MANIFEST_LENGTH) {
    reject(result, 1, "Manifest is too large");
    return result;
  }
  try {
    if (kind === "json") parseJson(text, result);
    else if (kind === "csv") parseCsv(text, result);
    else parseTxt(text, result);
  } catch {
    result.items = [];
    result.rejected = [{ line: 1, reason: "Could not read manifest" }];
  }
  return result;
}

/* ------------------------------------------------------------------ */
/* Sanitized export                                                    */
/* ------------------------------------------------------------------ */

const SENSITIVE_NAMES = new Set([
  "token", "accesstoken", "refreshtoken", "idtoken", "authtoken", "bearer", "jwt",
  "auth", "authorization", "oauth", "oauthsignature", "oauthtoken",
  "key", "apikey", "accesskey", "secretkey", "privatekey", "keypairid", "awsaccesskeyid", "googleaccessid",
  "password", "passwd", "pwd", "pass", "passcode", "passphrase",
  "sig", "signature", "sign", "hmac", "hash",
  "secret", "clientsecret",
  "session", "sessionid", "sid", "sessid", "phpsessid", "jsessionid",
  "policy", "credential", "credentials", "cookie", "otp", "code", "ticket",
  "sas", "xamzsignature", "xamzcredential", "xamzsecuritytoken", "xgoogsignature",
]);

const SENSITIVE_WORDS = new Set([
  "token", "auth", "authorization", "key", "password", "passwd", "pwd", "sig", "signature",
  "secret", "session", "credential", "credentials", "jwt", "hmac", "policy", "cookie", "otp",
]);

const SENSITIVE_SUFFIXES = ["token", "secret", "password", "passwd", "signature", "apikey", "accesskey", "sessionid", "credential"];

const SIGNATURE_COMPANIONS = new Set([
  "expires", "expire", "expiry", "expiration", "exp", "expiresat", "validto", "validuntil",
  "se", "st", "sp", "sv", "sr", "ss", "srt", "spr", "sip", "si", "skoid", "sktid", "skt", "ske", "sks", "skv",
  "rscc", "rscd", "rsce", "rscl", "rsct",
]);

function safeDecode(value: string): string {
  try {
    return decodeURIComponent(value.replace(/\+/g, " "));
  } catch {
    return value;
  }
}

function compactName(name: string): string {
  return name.toLowerCase().replace(/[^a-z0-9]/g, "");
}

export function isSensitiveParam(rawName: string): boolean {
  const name = safeDecode(rawName).trim().replace(/\[\]$/, "");
  const compact = compactName(name);
  if (!compact) return false;
  if (SENSITIVE_NAMES.has(compact)) return true;
  if (compact.startsWith("xamz") || compact.startsWith("xgoog") || compact.startsWith("xoss")) return true;
  if (SENSITIVE_SUFFIXES.some((s) => compact.endsWith(s))) return true;
  const words = name
    .replace(/([a-z0-9])([A-Z])/g, "$1 $2")
    .toLowerCase()
    .split(/[^a-z0-9]+/);
  return words.some((w) => SENSITIVE_WORDS.has(w));
}

function paramName(segment: string): string {
  const eq = segment.indexOf("=");
  return eq === -1 ? segment : segment.slice(0, eq);
}

function sanitizeParams(query: string): string {
  const segments = query.split("&").filter((s) => s !== "");
  const signed = segments.some((s) => isSensitiveParam(paramName(s)));
  return segments
    .filter((segment) => {
      const name = paramName(segment);
      if (isSensitiveParam(name)) return false;
      if (signed && SIGNATURE_COMPANIONS.has(compactName(safeDecode(name)))) return false;
      return true;
    })
    .join("&");
}

function sanitizeFragment(fragment: string): string {
  if (!fragment) return "";
  const decoded = safeDecode(fragment);
  if (/^eyJ[\w-]+\.[\w-]+\./.test(decoded)) return "";
  const qIndex = fragment.indexOf("?");
  if (qIndex !== -1) {
    const head = fragment.slice(0, qIndex);
    const params = sanitizeParams(fragment.slice(qIndex + 1));
    return params ? `${head}?${params}` : head;
  }
  if (fragment.includes("=")) return sanitizeParams(fragment);
  if (decoded.includes("=")) {
    const cleaned = sanitizeParams(decoded);
    return cleaned === decoded ? fragment : cleaned;
  }
  return isSensitiveParam(fragment) ? "" : fragment;
}

export function sanitizeUrl(url: string): string {
  const trimmed = url.trim();
  const match = /^([a-z][a-z0-9+.-]*:[/\\]+)([^/\\?#]*)([^?#]*)(\?[^#]*)?(#.*)?$/is.exec(trimmed);
  if (!match) return "";
  const [, scheme, authority, path, query = "", fragment = ""] = match;
  const host = authority.slice(authority.lastIndexOf("@") + 1);
  const params = sanitizeParams(query.slice(1));
  const hash = sanitizeFragment(fragment.slice(1));
  return `${scheme}${host}${path}${params ? `?${params}` : ""}${hash ? `#${hash}` : ""}`;
}

/** Removes credentials from any URL embedded in free text such as a filename or package. */
function sanitizeText(value: string): string {
  return value.replace(/https?:\/\/[^\s"'<>]+/gi, (url) => sanitizeUrl(url));
}

export function createManifest(items: readonly ReviewLink[]): LinkManifest {
  const out: ManifestItem[] = [];
  for (const item of items) {
    const check = validateManifestUrl(item.url);
    if (!check.ok) continue;
    const size = parseSize(item.size);
    out.push(
      buildItem(
        sanitizeUrl(check.url),
        item.filename ? sanitizeText(item.filename) : undefined,
        sanitizeText(packageOf(item)),
        size ?? undefined,
      ),
    );
  }
  return { format: MANIFEST_FORMAT, version: MANIFEST_VERSION, items: out };
}

export function exportManifest(items: readonly ReviewLink[]): string {
  return JSON.stringify(createManifest(items), null, 2);
}
