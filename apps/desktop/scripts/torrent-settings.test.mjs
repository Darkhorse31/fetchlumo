import assert from "node:assert/strict";
import fs from "node:fs";
import { test } from "node:test";
import {
  MAX_PEER_LIMIT,
  MIN_PEER_LIMIT,
  MIN_RATIO_LIMIT,
  normalizeTorrentSettings,
  parsePeerLimitInput,
  parseRatioLimitInput,
  TORRENT_DEFAULTS,
} from "../src/torrent-settings.ts";

const fields = ["torrent_seeding", "torrent_ratio_limit", "torrent_peer_limit", "torrent_merge_trackers"];
const ratio = (torrent_ratio_limit) => normalizeTorrentSettings({ torrent_ratio_limit }).torrent_ratio_limit;
const peers = (torrent_peer_limit) => normalizeTorrentSettings({ torrent_peer_limit }).torrent_peer_limit;

test("torrent defaults match the backend defaults", () => {
  assert.deepEqual({ ...TORRENT_DEFAULTS }, {
    torrent_seeding: false,
    torrent_ratio_limit: 1,
    torrent_peer_limit: 200,
    torrent_merge_trackers: true,
  });
});

test("missing settings fall back to defaults", () => {
  for (const input of [undefined, null, {}, { max_concurrent: 3 }, { torrent_seeding: undefined }]) {
    assert.deepEqual(normalizeTorrentSettings(input), { ...TORRENT_DEFAULTS });
  }
  assert.deepEqual(normalizeTorrentSettings({ torrent_peer_limit: 50 }), { ...TORRENT_DEFAULTS, torrent_peer_limit: 50 });
});

test("valid settings are preserved and only torrent fields are returned", () => {
  const valid = { torrent_seeding: true, torrent_ratio_limit: 2.5, torrent_peer_limit: 80, torrent_merge_trackers: false };
  assert.deepEqual(normalizeTorrentSettings({ ...valid, theme: "dark" }), valid);
  assert.notEqual(normalizeTorrentSettings({}), TORRENT_DEFAULTS);
});

test("invalid ratio limits use the default", () => {
  for (const value of [NaN, Infinity, -Infinity, -1, -0.01, null, "2", true, {}]) {
    assert.equal(ratio(value), 1, String(value));
  }
});

test("stored ratio limits keep zero and tiny positive values, and round to two decimals", () => {
  assert.equal(ratio(0), 0);
  assert.ok(Object.is(ratio(-0), 0));
  assert.equal(ratio(0.004), 0.004);
  assert.equal(ratio(0.05), 0.05);
  assert.equal(ratio(0.01), 0.01);
  assert.equal(ratio(1.234), 1.23);
  assert.equal(ratio(1.236), 1.24);
  assert.equal(ratio(0.1 + 0.2), 0.3);
  assert.equal(ratio(Number.MAX_VALUE), Number.MAX_VALUE);
});

test("invalid peer limits use the default", () => {
  for (const value of [NaN, Infinity, -Infinity, null, "50", false, {}]) {
    assert.equal(peers(value), 200, String(value));
  }
});

test("peer limits are clamped to an integer in range", () => {
  assert.equal(MIN_PEER_LIMIT, 1);
  assert.equal(MAX_PEER_LIMIT, 2000);
  assert.equal(peers(0), 1);
  assert.equal(peers(-10), 1);
  assert.equal(peers(0.2), 1);
  assert.equal(peers(5000), 2000);
  assert.equal(peers(2000), 2000);
  assert.equal(peers(42.4), 42);
  assert.equal(peers(42.6), 43);
});

test("booleans are coerced and default when missing", () => {
  const flags = (torrent_seeding, torrent_merge_trackers) => {
    const out = normalizeTorrentSettings({ torrent_seeding, torrent_merge_trackers });
    return [out.torrent_seeding, out.torrent_merge_trackers];
  };
  assert.deepEqual(flags(undefined, undefined), [false, true]);
  assert.deepEqual(flags(null, null), [false, true]);
  assert.deepEqual(flags(true, false), [true, false]);
  assert.deepEqual(flags(false, true), [false, true]);
  assert.deepEqual(flags(1, 0), [true, false]);
});

test("form inputs parse and normalize numeric text", () => {
  assert.equal(parseRatioLimitInput(" 1.555 "), 1.56);
  assert.equal(parseRatioLimitInput("1e1"), 10);
  for (const text of ["", "  ", "abc", "1.5x", "-2", "Infinity"]) assert.equal(parseRatioLimitInput(text), 1, text);

  assert.equal(parsePeerLimitInput("120"), 120);
  assert.equal(parsePeerLimitInput("0"), 1);
  assert.equal(parsePeerLimitInput("9999"), 2000);
  assert.equal(parsePeerLimitInput("12.7"), 13);
  for (const text of ["", "  ", "abc", "12px", "Infinity"]) assert.equal(parsePeerLimitInput(text), 200, text);
});

test("edited ratio inputs are at least the minimum", () => {
  assert.equal(MIN_RATIO_LIMIT, 0.1);
  for (const text of ["0", "0.0", "-0", "0.004", "0.05", "0.09"]) {
    assert.equal(parseRatioLimitInput(text), 0.1, text);
    assert.equal(parseRatioLimitInput(text, 1), 0.1, text);
  }
  assert.equal(parseRatioLimitInput("0.05", 0), 0.1);
  assert.equal(parseRatioLimitInput("0.1", 0), 0.1);
  assert.equal(parseRatioLimitInput("2.5", 0), 2.5);
  assert.equal(parseRatioLimitInput("0", -1), 0.1);
  assert.equal(parseRatioLimitInput("", 0), 1);
});

test("an untouched ratio input keeps the stored value", () => {
  for (const stored of [0, 0.004, 0.05, 1.234, 2]) {
    assert.equal(parseRatioLimitInput(String(ratio(stored)), stored), ratio(stored), String(stored));
  }
});

test("AppSettings declares the optional torrent fields", () => {
  const api = fs.readFileSync(new URL("../src/api.ts", import.meta.url), "utf8");
  const settings = api.match(/export interface AppSettings \{([\s\S]*?)\n\}/)?.[1] ?? "";
  assert.match(settings, /torrent_seeding\?: boolean;/);
  assert.match(settings, /torrent_ratio_limit\?: number;/);
  assert.match(settings, /torrent_peer_limit\?: number;/);
  assert.match(settings, /torrent_merge_trackers\?: boolean;/);
});

test("settings view renders and saves the torrent controls", () => {
  const view = fs.readFileSync(new URL("../src/settings-view.ts", import.meta.url), "utf8");
  const save = view.slice(view.indexOf("private async handleSave()"));
  const updated = save.match(/const updated: AppSettings = \{([\s\S]*?)\n\s*\};/)?.[1] ?? "";
  assert.ok(updated.includes("...this.settings"));
  assert.match(view, /normalizeTorrentSettings\(this\.settings\)/);
  for (const id of ["set-torrent-seeding", "set-torrent-ratio-limit", "set-torrent-peer-limit", "set-torrent-merge-trackers"]) {
    assert.equal((view.match(new RegExp(`id="${id}"`, "g")) || []).length, 1, id);
    assert.ok(save.includes(`"#${id}"`), `${id} is read on save`);
  }
  for (const field of fields) assert.match(updated, new RegExp(`\\b${field}:`), field);
});

test("torrent ratio and tracker controls describe the backend behavior", () => {
  const view = fs.readFileSync(new URL("../src/settings-view.ts", import.meta.url), "utf8");
  const ratioInput = view.match(/<input[^>]*id="set-torrent-ratio-limit"[^>]*>/)?.[0] ?? "";
  assert.match(ratioInput, /min="\$\{MIN_RATIO_LIMIT\}"/);
  assert.match(ratioInput, /step="0\.1"/);
  assert.match(view, /parseRatioLimitInput\(ratioInput\.value, this\.settings\.torrent_ratio_limit\)/);

  const desc = (id) => view.match(new RegExp(`id="${id}">([^<]*)<`))?.[1] ?? "";
  const ratioDesc = desc("set-torrent-ratio-limit-desc");
  assert.match(ratioDesc, /Seeding stops when this ratio is reached/);
  assert.match(ratioDesc, /0 stops the torrent as soon as the download finishes/);
  assert.doesNotMatch(ratioDesc, /no ratio limit/);
  const trackerDesc = desc("set-torrent-merge-trackers-desc");
  assert.match(trackerDesc, /to every torrent/);
  assert.doesNotMatch(trackerDesc, /public torrents/);
});
