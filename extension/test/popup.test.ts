import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

import { MEDIA_ORIGINS } from "../src/media.ts";
import type { MediaEntry } from "../src/media.ts";
import { formatBytes, formatDuration, labelOf, popupView, shouldProbe } from "../src/popup.ts";
import type { DownloadState, PopupState, Translate } from "../src/popup.ts";
import type { ErrorCode } from "../src/protocol.ts";

const MIB = 1024 * 1024;
const SEEN = 1_700_000_000_000;

interface Message {
  message: string;
  placeholders?: Record<string, { content: string }>;
}

function readJson(path: string): unknown {
  return JSON.parse(readFileSync(new URL(path, import.meta.url), "utf8"));
}

/** `i18n.getMessage` over the real English strings; "" for a missing name, as browsers answer. */
function english(): Translate {
  const messages = readJson("../_locales/en/messages.json") as Record<string, Message>;
  return (name, substitutions = []) => {
    const found = messages[name];
    if (found === undefined) return "";
    return found.message.replace(/\$([a-z0-9_@]*)\$/gi, (_whole, placeholder: string) => {
      if (placeholder === "") return "$";
      const content = found.placeholders?.[placeholder.toLowerCase()]?.content ?? "";
      return content.replace(/\$(\d)/g, (_match, index: string) => substitutions[Number(index) - 1] ?? "");
    });
  };
}

const t = english();

function stream(url: string, extra: Partial<MediaEntry> = {}): MediaEntry {
  return { url, kind: "hls", referrer: "https://video.test/", seen_at: SEEN, ...extra };
}

function file(url: string, extra: Partial<MediaEntry> = {}): MediaEntry {
  return { url, kind: "file", media: "video", mime: "video/mp4", seen_at: SEEN, ...extra };
}

function state(extra: Partial<PopupState> = {}): PopupState {
  return { access: true, list: [], probe: { state: "idle" }, downloads: new Map(), ...extra };
}

test("with access and nothing listed, the popup says how media gets listed", () => {
  assert.deepEqual(popupView(state(), t), {
    empty: "No video or audio found on this page yet. Start playing it, or reload the page.",
    rows: [],
  });
});

test("without host access the popup asks for it, and still lists what it has", () => {
  const asking = {
    text: "Sluice lists the video and audio that pages load. To see them, it needs access to all sites. Addresses go to the Sluice app only when you open this list or press Download.",
    button: "Allow on all sites",
  };
  assert.deepEqual(popupView(state({ access: false }), t), { access: asking, rows: [] });
  const kept = popupView(state({ access: false, list: [file("https://cdn.test/film.mp4")] }), t);
  assert.deepEqual(kept.access, asking);
  assert.equal(kept.empty, undefined);
  assert.deepEqual(
    kept.rows.map((row) => row.label),
    ["film.mp4"],
  );
});

test("while Sluice is down the list stays flat and bare, and Download still starts it (D3)", () => {
  const master = stream("https://cdn.test/talk/master.m3u8");
  const variant = stream("https://cdn.test/talk/v1080/index.m3u8");
  const view = popupView(
    state({ list: [master, variant], probe: { state: "failed", problem: { code: "app_unavailable", message: "x" } } }),
    t,
  );
  assert.deepEqual(view.notice, {
    text: "Sluice is not running, so details are missing. Download starts it.",
    tone: "info",
  });
  assert.deepEqual(
    view.rows.map((row) => [row.label, row.kind, row.details, row.download?.text, row.variants.length]),
    [
      ["master.m3u8", "Stream", "", "Download", 0],
      ["index.m3u8", "Stream", "", "Download", 0],
    ],
  );
});

test("the notice follows the probe", () => {
  const list = [stream("https://cdn.test/a.m3u8")];
  assert.equal(popupView(state({ list }), t).notice, undefined);
  assert.deepEqual(popupView(state({ list, probe: { state: "running" } }), t).notice, {
    text: "Getting details from Sluice…",
    tone: "info",
  });
  assert.deepEqual(
    popupView(state({ list, probe: { state: "failed", problem: { code: "version_mismatch", message: "x" } } }), t)
      .notice,
    { text: "This extension and the Sluice app are different versions. Update Sluice.", tone: "error" },
  );
  assert.deepEqual(
    popupView(state({ list, probe: { state: "failed", problem: { code: "made_up" as ErrorCode, message: "x" } } }), t)
      .notice,
    { text: "Something went wrong inside Sluice.", tone: "error" },
  );
});

test("details show quality, length and size, and variants fold under their master", () => {
  const master = stream("https://cdn.test/talk/master.m3u8", {
    info: { media: "video", quality: "1080p", duration_ms: 2_843_000 },
  });
  const video = stream("https://cdn.test/talk/v1080/index.m3u8", {
    master: master.url,
    info: { duration_ms: 2_843_000 },
  });
  const audio = stream("https://cdn.test/talk/audio/en.m3u8", {
    master: master.url,
    info: { media: "audio", quality: "128 kb/s", duration_ms: 2_843_000 },
  });
  const podcast = stream("https://cdn.test/show.mpd", {
    kind: "dash",
    info: { media: "audio", quality: "96 kb/s", duration_ms: 3_725_400 },
  });
  const clip = file("https://cdn.test/clips/intro%20cut.webm", { mime: "video/webm", size: 15_938_355 });
  const song = file("https://cdn.test/song.mp3", { media: "audio", mime: "audio/mpeg" });
  const view = popupView(state({ list: [master, video, audio, podcast, clip, song] }), t);
  assert.equal(view.notice, undefined);
  assert.equal(view.empty, undefined);
  assert.deepEqual(
    view.rows.map((row) => [row.url, row.label, row.kind, row.details]),
    [
      [master.url, "master.m3u8", "Video stream", "1080p · 47:23"],
      [podcast.url, "show.mpd", "Audio stream", "96 kb/s · 1:02:05"],
      [clip.url, "intro cut.webm", "Video", "15.2 MB"],
      [song.url, "song.mp3", "Audio", ""],
    ],
  );
  assert.equal(view.rows[0]?.variantsText, "Playlists in this stream: 2");
  assert.deepEqual(view.rows[0]?.variants, [
    { url: video.url, label: "index.m3u8", details: "47:23" },
    { url: audio.url, label: "en.m3u8", details: "128 kb/s · 47:23" },
  ]);
  for (const row of view.rows.slice(1)) {
    assert.equal(row.variantsText, undefined);
    assert.deepEqual(row.variants, []);
  }
});

test("a refused stream has no Download button and says why", () => {
  // Sluice's own words follow only a text that gives no reason of its own.
  const refusals: [ErrorCode, string, string | undefined][] = [
    ["protected", "This stream is protected, so Sluice will not download it.", undefined],
    ["live_stream", "Sluice does not record live streams.", undefined],
    ["unsupported_stream", "Sluice cannot download this stream.", "The app's own words"],
    ["ffmpeg_missing", "FFmpeg is needed to join this stream's video and audio.", undefined],
  ];
  for (const [code, text, detail] of refusals) {
    const listed = stream("https://cdn.test/a.m3u8", {
      info: { media: "video", quality: "1080p", problem: { code, message: "The app's own words" } },
    });
    const [row] = popupView(state({ list: [listed] }), t).rows;
    assert.equal(row?.download, undefined, code);
    assert.equal(row?.problem, text, code);
    assert.equal(row?.problemDetail, detail, code);
    assert.equal(row?.details, "1080p", "what is known still shows");
  }
  // Why a lookup failed is shown too, but a download may still work.
  for (const code of ["network", "http_status", "invalid_request"] as const) {
    const said = (message: string) =>
      popupView(state({ list: [stream("https://cdn.test/a.m3u8", { info: { problem: { code, message } } })] }), t)
        .rows[0];
    const row = said("No answer within 12 seconds");
    assert.equal(row?.download?.text, "Download", code);
    assert.equal(row?.problem, t(`error_${code}`), code);
    assert.notEqual(row?.problem, "", code);
    assert.equal(row?.problemDetail, "No answer within 12 seconds", code);
    assert.equal(said("")?.problemDetail, undefined, "an empty message adds nothing");
  }
  // A refused variant says so under its master.
  const master = stream("https://cdn.test/master.m3u8", { info: { media: "video" } });
  const variant = stream("https://cdn.test/v1.m3u8", {
    master: master.url,
    info: { problem: { code: "protected", message: "x" } },
  });
  assert.deepEqual(popupView(state({ list: [master, variant] }), t).rows[0]?.variants, [
    {
      url: variant.url,
      label: "v1.m3u8",
      details: "",
      problem: "This stream is protected, so Sluice will not download it.",
    },
  ]);
});

test("a download shows that it is on its way, then its result", () => {
  const target = file("https://cdn.test/film.mp4", { size: 2 * MIB });
  const other = file("https://cdn.test/other.mp4");
  const at = (download?: DownloadState) =>
    popupView(
      state({
        list: [target, other],
        downloads: new Map(download === undefined ? [] : [[target.url, download]]),
      }),
      t,
    ).rows;
  const named = "Download film.mp4";
  assert.deepEqual(at()[0]?.download, { text: "Download", label: named, disabled: false });
  assert.equal(at()[0]?.result, undefined);

  const sending = at({ state: "sending" });
  assert.deepEqual(sending[0]?.download, { text: "Download", label: named, disabled: true });
  assert.deepEqual(sending[0]?.result, { text: "Sending to Sluice…", tone: "info" });
  assert.deepEqual(sending[1]?.download, { text: "Download", label: "Download other.mp4", disabled: false });
  assert.equal(sending[1]?.result, undefined, "a result belongs to its own entry");

  const [added] = at({ state: "done", result: { decision: "accepted", download_id: 57 } });
  assert.equal(added?.download?.disabled, true, "pressing again would add it twice");
  assert.deepEqual(added?.result, { text: "Added to Sluice.", tone: "ok" });

  const [declined] = at({
    state: "done",
    result: { decision: "declined", reason: { code: "app_unavailable", message: "x" } },
  });
  assert.equal(declined?.download?.disabled, false, "it can be tried again");
  assert.deepEqual(declined?.result, {
    text: "Sluice is not running and could not be started. Is Sluice installed?",
    tone: "error",
  });
  const [unexplained] = at({ state: "done", result: { decision: "declined" } });
  assert.deepEqual(unexplained?.result, { text: "Something went wrong inside Sluice.", tone: "error" });
});

test("an entry is labelled by the last segment of its address", () => {
  assert.equal(labelOf("https://cdn.test/a/b/talk%20one.mp4?sig=1#t=3"), "talk one.mp4");
  assert.equal(labelOf("https://cdn.test/a/b/"), "b");
  assert.equal(labelOf("https://cdn.test/"), "cdn.test");
  assert.equal(labelOf("https://cdn.test:8443/?a=1"), "cdn.test:8443");
  assert.equal(labelOf("https://cdn.test/bad%E0%A4%A.mp4"), "bad%E0%A4%A.mp4");
  assert.equal(labelOf("not an address"), "not an address");
});

test("labels that would repeat show their folders until they differ", () => {
  const master = stream("https://cdn.test/talks/42/master.m3u8", { info: { media: "video" } });
  const video = stream("https://cdn.test/talks/42/v1080/index.m3u8", { master: master.url, info: {} });
  const audio = stream("https://cdn.test/talks/42/audio/en/index.m3u8", { master: master.url, info: {} });
  const other = stream("https://cdn.test/other/master.m3u8");
  const mirror = file("https://cdn2.test/a/film.mp4");
  const film = file("https://cdn.test/a/film.mp4");
  const clip = file("https://cdn.test/a/clip.mp4");
  const view = popupView(state({ list: [master, video, audio, other, mirror, film, clip] }), t);
  assert.deepEqual(
    view.rows.map((row) => row.label),
    ["42/master.m3u8", "other/master.m3u8", "cdn2.test/a/film.mp4", "cdn.test/a/film.mp4", "clip.mp4"],
  );
  assert.deepEqual(
    view.rows[0]?.variants.map((variant) => variant.label),
    ["v1080/index.m3u8", "en/index.m3u8"],
  );
  assert.equal(view.rows[0]?.download?.label, "Download 42/master.m3u8");
});

test("sizes and lengths read as the app writes them", () => {
  assert.equal(formatBytes(0), "0 B");
  assert.equal(formatBytes(1023), "1023 B");
  assert.equal(formatBytes(1536), "1.5 KB");
  assert.equal(formatBytes(10 * MIB), "10.0 MB");
  assert.equal(formatBytes(1024 * MIB - 1), "1024.0 MB");
  assert.equal(formatBytes(1024 * MIB), "1.0 GB");
  assert.equal(formatBytes(3 * 1024 * MIB), "3.0 GB");
  assert.equal(formatBytes(5 * 1024 ** 5), "5.0 PB");
  assert.equal(formatBytes(2048 * 1024 ** 5), "2048.0 PB");
  assert.equal(formatDuration(0), "0:00");
  assert.equal(formatDuration(59_400), "0:59");
  assert.equal(formatDuration(59_500), "1:00");
  assert.equal(formatDuration(2_843_000), "47:23");
  assert.equal(formatDuration(3_600_000), "1:00:00");
  assert.equal(formatDuration(36_125_000), "10:02:05");
});

test("the open popup probes each unanswered stream once", () => {
  const a = stream("https://cdn.test/a.m3u8");
  const asked = new Set<string>();
  assert.equal(shouldProbe([], asked), false);
  assert.equal(shouldProbe([file("https://cdn.test/film.mp4")], asked), false, "files need no probe");
  assert.equal(shouldProbe([a], asked), true);
  asked.add(a.url);
  assert.equal(shouldProbe([a], asked), false, "asked already, even if the answer was a failure");
  assert.equal(shouldProbe([a, stream("https://cdn.test/b.mpd", { kind: "dash" })], asked), true, "a new address");
  assert.equal(
    shouldProbe([stream("https://cdn.test/c.m3u8", { info: { quality: "720p" } })], new Set()),
    false,
    "answered already",
  );
});

test("the manifest opens the popup and offers the host access it asks for", () => {
  const manifest = readJson("../manifest.json") as {
    action: { default_popup?: string };
    optional_host_permissions?: string[];
  };
  assert.equal(manifest.action.default_popup, "popup.html");
  assert.deepEqual(MEDIA_ORIGINS, ["http://*/*", "https://*/*"]);
  assert.deepEqual(manifest.optional_host_permissions, MEDIA_ORIGINS);
});
