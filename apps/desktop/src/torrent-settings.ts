export interface TorrentSettings {
  torrent_seeding: boolean;
  torrent_ratio_limit: number;
  torrent_peer_limit: number;
  torrent_merge_trackers: boolean;
}

export const TORRENT_DEFAULTS: Readonly<TorrentSettings> = Object.freeze({
  torrent_seeding: false,
  torrent_ratio_limit: 1,
  torrent_peer_limit: 200,
  torrent_merge_trackers: true,
});

export const MIN_RATIO_LIMIT = 0.1;
export const MIN_PEER_LIMIT = 1;
export const MAX_PEER_LIMIT = 2000;

function isFiniteNumber(value: unknown): value is number {
  return typeof value === "number" && Number.isFinite(value);
}

function normalizeFlag(value: unknown, fallback: boolean): boolean {
  return value === undefined || value === null ? fallback : Boolean(value);
}

// The backend stops seeding immediately when the ratio is 0. Keep a stored 0,
// and keep tiny positive values unrounded so rounding never turns them into 0.
function normalizeRatioLimit(value: unknown): number {
  if (!isFiniteNumber(value) || value < 0) return TORRENT_DEFAULTS.torrent_ratio_limit;
  if (value === 0) return 0;
  const scaled = Math.round((value + Number.EPSILON) * 100);
  return scaled > 0 && Number.isFinite(scaled) ? scaled / 100 : value;
}

function normalizePeerLimit(value: unknown): number {
  if (!isFiniteNumber(value)) return TORRENT_DEFAULTS.torrent_peer_limit;
  return Math.min(MAX_PEER_LIMIT, Math.max(MIN_PEER_LIMIT, Math.round(value)));
}

function parseNumber(text: string): number {
  const trimmed = String(text ?? "").trim();
  return trimmed ? Number(trimmed) : NaN;
}

export function normalizeTorrentSettings(s?: Partial<TorrentSettings> | null): TorrentSettings {
  return {
    torrent_seeding: normalizeFlag(s?.torrent_seeding, TORRENT_DEFAULTS.torrent_seeding),
    torrent_ratio_limit: normalizeRatioLimit(s?.torrent_ratio_limit),
    torrent_peer_limit: normalizePeerLimit(s?.torrent_peer_limit),
    torrent_merge_trackers: normalizeFlag(s?.torrent_merge_trackers, TORRENT_DEFAULTS.torrent_merge_trackers),
  };
}

// An untouched input keeps the stored ratio; edited values are raised to at least MIN_RATIO_LIMIT.
export function parseRatioLimitInput(text: string, stored?: number): number {
  const value = parseNumber(text);
  if (isFiniteNumber(stored) && stored >= 0 && value === normalizeRatioLimit(stored)) {
    return normalizeRatioLimit(stored);
  }
  return Math.max(MIN_RATIO_LIMIT, normalizeRatioLimit(value));
}

export function parsePeerLimitInput(text: string): number {
  return normalizePeerLimit(parseNumber(text));
}
