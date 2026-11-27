import assert from "node:assert/strict";
import { test } from "node:test";

import { captureDecision, fileExtension, offerFromClick } from "../src/capture.ts";
import { browserFromUserAgent, isEnvelope, toErrorBody } from "../src/protocol.ts";
import type { CaptureSettings } from "../src/protocol.ts";

const settings: CaptureSettings = {
  enabled: true,
  extensions: ["zip", "exe", "mp4"],
  min_bytes: 1024,
  private_windows: false,
  start_app: true,
};

test("extensions come from names and from addresses", () => {
  assert.equal(fileExtension("Setup.EXE"), "exe");
  assert.equal(fileExtension("https://example.org/files/tool%202.1.zip?token=1#x"), "zip");
  assert.equal(fileExtension("C:\\Users\\me\\Downloads\\a.tar.gz"), "gz");
  assert.equal(fileExtension(".hidden"), undefined);
  assert.equal(fileExtension("trailing."), undefined);
  assert.equal(fileExtension("https://example.org/"), undefined);
  assert.equal(fileExtension("weird.ext!"), undefined);
});

test("capture takes matching downloads only", () => {
  const item = { url: "https://example.org/a.zip", totalBytes: 4096, incognito: false };
  assert.deepEqual(captureDecision(item, settings), { take: true });
  assert.deepEqual(captureDecision(item, { ...settings, enabled: false }), { take: false, reason: "disabled" });
  assert.deepEqual(captureDecision({ ...item, url: "blob:https://example.org/1" }, settings), { take: false, reason: "scheme" });
  assert.deepEqual(captureDecision({ ...item, incognito: true }, settings), { take: false, reason: "private_window" });
  assert.deepEqual(captureDecision({ ...item, url: "https://example.org/page.html" }, settings), {
    take: false,
    reason: "extension",
  });
  assert.deepEqual(captureDecision({ ...item, totalBytes: 10 }, settings), { take: false, reason: "too_small" });
});

test("the browser's file name wins over the address, and an unknown size never blocks", () => {
  const item = { url: "https://example.org/download?id=7", fileName: "video.MP4", incognito: false };
  assert.deepEqual(captureDecision(item, settings), { take: true });
});

test("a menu click offers the link with its page as referrer", () => {
  const offer = offerFromClick(
    { linkUrl: "https://example.org/a.zip", pageUrl: "https://example.org/downloads" },
    { url: "https://example.org/downloads", incognito: true },
  );
  assert.deepEqual(offer, {
    url: "https://example.org/a.zip",
    source: "context_menu",
    private_window: true,
    start_app: true,
    referrer: "https://example.org/downloads",
    tab_url: "https://example.org/downloads",
  });
});

test("a menu click on media uses its source, and non-http targets are not offered", () => {
  assert.equal(offerFromClick({ srcUrl: "https://cdn.example.org/v.mp4" }, undefined)?.url, "https://cdn.example.org/v.mp4");
  assert.equal(offerFromClick({ linkUrl: "javascript:void(0)" }, undefined), undefined);
  assert.equal(offerFromClick({ srcUrl: "data:image/png;base64,AAAA" }, undefined), undefined);
  const local = offerFromClick({ linkUrl: "https://example.org/a.zip", pageUrl: "file:///C:/page.html" }, undefined);
  assert.equal(local?.referrer, undefined);
});

test("browser names come from the user agent", () => {
  const chrome = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36";
  assert.equal(browserFromUserAgent(chrome), "chrome");
  assert.equal(browserFromUserAgent(`${chrome} Edg/140.0.0.0`), "edge");
  assert.equal(browserFromUserAgent("Mozilla/5.0 (Windows NT 10.0; rv:140.0) Gecko/20100101 Firefox/140.0"), "firefox");
  assert.equal(browserFromUserAgent("curl/8.0"), "other");
});

test("host messages are shape-checked", () => {
  assert.ok(isEnvelope({ v: 1, re: 3, type: "pong" }));
  assert.ok(!isEnvelope({ v: 1, re: "3", type: "pong" }));
  assert.ok(!isEnvelope(["v", 1]));
  assert.deepEqual(toErrorBody({ code: "busy", message: "slow down" }), { code: "busy", message: "slow down" });
  assert.equal(toErrorBody({ code: "made_up" }).code, "internal");
});
