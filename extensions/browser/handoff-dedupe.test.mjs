import test from "node:test";
import assert from "node:assert/strict";
import {
  urlHasKnownExtension,
  extOf,
} from "./handoff-dedupe.js";

test("extOf reads path segment before query", () => {
  assert.equal(extOf("https://x/y/file.zip?dl=1"), "zip");
  assert.equal(extOf("https://pixeldrain.dev/u/id"), "");
});

test("urlHasKnownExtension", () => {
  assert.equal(urlHasKnownExtension("https://cdn/a.bin"), true);
  assert.equal(urlHasKnownExtension("https://pixeldrain.dev/api/file/x?download"), false);
});
