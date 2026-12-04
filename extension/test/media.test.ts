import assert from "node:assert/strict";
import { test } from "node:test";

import {
  MAX_ENTRIES,
  MIN_AUDIO_BYTES,
  MIN_VIDEO_BYTES,
  addEntry,
  afterResponse,
  badgeFor,
  classify,
  fold,
  mediaKey,
  needsProbe,
  offerTitle,
  popupMessage,
  popupOffer,
  probeRequest,
  probeTargets,
  tabIdFromKey,
  withProbeAnswers,
} from "../src/media.ts";
import type { MediaEntry, ResponseFacts } from "../src/media.ts";
import { MAX_PROBE_ITEMS, MAX_TITLE_BYTES } from "../src/protocol.ts";

const MIB = 1024 * 1024;
const SEEN = 1_700_000_000_123;

function response(
  url: string,
  type: string,
  headers: Record<string, string> = {},
  extra: Partial<ResponseFacts> = {},
): ResponseFacts {
  return {
    url,
    type,
    statusCode: 200,
    responseHeaders: Object.entries(headers).map(([name, value]) => ({ name, value })),
    timeStamp: SEEN + 0.75,
    ...extra,
  };
}

function entry(url: string, extra: Partial<MediaEntry> = {}): MediaEntry {
  return { url, kind: "hls", seen_at: SEEN, ...extra };
}

test("an HLS playlist is known by its type, whatever fetched it", () => {
  const types = ["application/vnd.apple.mpegurl", "application/x-mpegurl", "audio/mpegurl", "audio/x-mpegurl"];
  for (const type of types) {
    for (const request of ["xmlhttprequest", "media", "object", "other", "sub_frame", "main_frame"]) {
      const found = classify(response("https://cdn.test/live/master", request, { "Content-Type": type }));
      assert.equal(found?.kind, "hls", `${type} from ${request}`);
      assert.equal(found?.mime, type);
    }
  }
  assert.deepEqual(
    classify(response("https://cdn.test/a", "xmlhttprequest", { "content-type": " Application/X-MpegURL ; charset=UTF-8" })),
    { url: "https://cdn.test/a", kind: "hls", mime: "application/x-mpegurl", seen_at: SEEN },
  );
});

test("an HLS playlist is known by its path when its type says nothing", () => {
  assert.equal(
    classify(response("https://cdn.test/v/index.M3U8?token=abc", "xmlhttprequest", { "Content-Type": "text/plain" }))?.kind,
    "hls",
  );
  assert.deepEqual(classify(response("https://cdn.test/v/index.m3u8?token=abc", "other")), {
    url: "https://cdn.test/v/index.m3u8?token=abc",
    kind: "hls",
    seen_at: SEEN,
  });
  // The query is not the path.
  assert.equal(
    classify(response("https://cdn.test/watch?list=a.m3u8", "xmlhttprequest", { "Content-Type": "text/html" })),
    undefined,
  );
});

test("a DASH manifest is known by its type or its path", () => {
  assert.deepEqual(
    classify(response("https://cdn.test/v/manifest", "xmlhttprequest", { "Content-Type": "application/dash+xml" })),
    { url: "https://cdn.test/v/manifest", kind: "dash", mime: "application/dash+xml", seen_at: SEEN },
  );
  assert.equal(
    classify(response("https://cdn.test/v/stream.MPD", "other", { "Content-Type": "application/octet-stream" }))?.kind,
    "dash",
  );
  assert.equal(classify(response("https://cdn.test/v/stream.mpd", "main_frame"))?.kind, "dash");
  // The type wins over the path.
  assert.equal(
    classify(response("https://cdn.test/v/stream.mpd", "xmlhttprequest", { "Content-Type": "application/vnd.apple.mpegurl" }))?.kind,
    "hls",
  );
});

test("a manifest counts only when it was served", () => {
  const playlist = (statusCode: number) =>
    classify(response("https://cdn.test/v/index.m3u8", "xmlhttprequest", {}, { statusCode }))?.kind;
  for (const statusCode of [200, 203, 206, 304]) assert.equal(playlist(statusCode), "hls", String(statusCode));
  for (const statusCode of [0, 199, 300, 403, 404, 500]) assert.equal(playlist(statusCode), undefined, String(statusCode));
});

test("a video or audio file comes from a media or object request", () => {
  assert.deepEqual(
    classify(response("https://cdn.test/v/film.mp4", "media", { "Content-Type": "video/mp4", "Content-Length": String(5 * MIB) })),
    { url: "https://cdn.test/v/film.mp4", kind: "file", media: "video", mime: "video/mp4", size: 5 * MIB, seen_at: SEEN },
  );
  assert.deepEqual(
    classify(response("https://cdn.test/song", "object", { "Content-Type": "Audio/MPEG", "Content-Length": String(300 * 1024) })),
    { url: "https://cdn.test/song", kind: "file", media: "audio", mime: "audio/mpeg", size: 300 * 1024, seen_at: SEEN },
  );
  // An unknown size never blocks, and a size that cannot be read is unknown.
  assert.deepEqual(classify(response("https://cdn.test/clip.webm", "media", { "Content-Type": "video/webm" })), {
    url: "https://cdn.test/clip.webm",
    kind: "file",
    media: "video",
    mime: "video/webm",
    seen_at: SEEN,
  });
  const unreadable = classify(
    response("https://cdn.test/clip.webm", "media", { "Content-Type": "video/webm", "Content-Length": "12abc" }),
  );
  assert.equal(unreadable?.kind, "file");
  assert.equal(unreadable?.size, undefined);
  const unsafe = classify(
    response("https://cdn.test/clip.webm", "media", { "Content-Type": "video/webm", "Content-Length": "99999999999999999999" }),
  );
  assert.equal(unsafe?.kind, "file");
  assert.equal(unsafe?.size, undefined, "past 2^53 a count is not exact");
});

test("a video file fetched by a script is ignored while a script's manifest is kept", () => {
  const video = { "Content-Type": "video/mp4", "Content-Length": String(5 * MIB) };
  for (const request of ["xmlhttprequest", "other", "sub_frame", "main_frame"]) {
    assert.equal(classify(response("https://cdn.test/v/film.mp4", request, video)), undefined, request);
  }
  assert.equal(
    classify(response("https://cdn.test/v/master", "xmlhttprequest", { "Content-Type": "application/vnd.apple.mpegurl" }))?.kind,
    "hls",
  );
});

test("a file is the whole body, or a range from byte 0 that names the total", () => {
  const answer = (statusCode: number, range?: string) =>
    classify(
      response(
        "https://cdn.test/film.mp4",
        "media",
        range === undefined ? { "Content-Type": "video/mp4" } : { "Content-Type": "video/mp4", "Content-Range": range },
        { statusCode },
      ),
    );
  assert.equal(answer(206, `bytes 0-1023/${10 * MIB}`)?.size, 10 * MIB);
  assert.equal(answer(206, "bytes 0-1023/*")?.kind, "file");
  assert.equal(answer(206, "bytes 0-1023/*")?.size, undefined);
  assert.equal(answer(206, `bytes 1024-2047/${10 * MIB}`), undefined);
  assert.equal(answer(206, "bytes */1000"), undefined);
  assert.equal(answer(206), undefined);
  for (const statusCode of [203, 304, 404, 500]) assert.equal(answer(statusCode), undefined, String(statusCode));
});

test("segment types and segment paths are ignored", () => {
  const big = String(5 * MIB);
  for (const type of ["video/mp2t", "video/iso.segment", "Video/MP2T; codecs=x"]) {
    assert.equal(classify(response("https://cdn.test/v/seg-1", "media", { "Content-Type": type, "Content-Length": big })), undefined, type);
  }
  for (const path of ["seg-1.ts", "chunk-1.m4s", "chunk-1.CMFV"]) {
    assert.equal(
      classify(response(`https://cdn.test/v/${path}`, "media", { "Content-Type": "video/mp4", "Content-Length": big })),
      undefined,
      path,
    );
  }
  assert.equal(
    classify(response("https://cdn.test/a/chunk-1.cmfa", "media", { "Content-Type": "audio/mp4", "Content-Length": big })),
    undefined,
  );
});

test("short video and audio files are ignored when their size is known", () => {
  const file = (type: string, size: number) =>
    classify(response("https://cdn.test/f", "media", { "Content-Type": type, "Content-Length": String(size) }))?.kind;
  assert.equal(MIN_VIDEO_BYTES, MIB);
  assert.equal(MIN_AUDIO_BYTES, 256 * 1024);
  assert.equal(file("video/mp4", MIN_VIDEO_BYTES - 1), undefined);
  assert.equal(file("video/mp4", MIN_VIDEO_BYTES), "file");
  assert.equal(file("audio/ogg", MIN_AUDIO_BYTES - 1), undefined);
  assert.equal(file("audio/ogg", MIN_AUDIO_BYTES), "file");
  // The total of a range counts, not the range.
  assert.equal(
    classify(
      response("https://cdn.test/f", "media", { "Content-Type": "video/mp4", "Content-Range": `bytes 0-99/${MIB - 1}` }, {
        statusCode: 206,
      }),
    ),
    undefined,
  );
});

test("pages, images, untyped bodies and other schemes are not media", () => {
  const big = String(5 * MIB);
  assert.equal(classify(response("https://page.test/watch", "main_frame", { "Content-Type": "text/html" })), undefined);
  assert.equal(classify(response("https://cdn.test/poster.png", "media", { "Content-Type": "image/png", "Content-Length": big })), undefined);
  assert.equal(classify(response("https://api.test/list", "xmlhttprequest", { "Content-Type": "application/json" })), undefined);
  assert.equal(classify(response("https://cdn.test/film.mp4", "media", { "Content-Length": big })), undefined);
  assert.equal(classify(response("blob:https://page.test/1d2c.m3u8", "media", { "Content-Type": "application/x-mpegurl" })), undefined);
});

test("an address is kept without its fragment", () => {
  assert.equal(classify(response("https://cdn.test/v/index.m3u8?a=1#t=30", "xmlhttprequest"))?.url, "https://cdn.test/v/index.m3u8?a=1");
});

test("the referrer is the requesting document, else its origin, else the tab", () => {
  const referrer = (extra: Partial<ResponseFacts>, type = "xmlhttprequest") =>
    classify(response("https://cdn.test/v/index.m3u8", type, {}, extra))?.referrer;
  // Firefox names the document.
  assert.equal(referrer({ documentUrl: "https://page.test/watch?v=1", tabUrl: "https://page.test/" }), "https://page.test/watch?v=1");
  // Chrome and Edge name its origin, which is what they send across origins.
  assert.equal(referrer({ initiator: "https://page.test", tabUrl: "https://page.test/watch?v=1" }), "https://page.test/");
  // Neither is an http(s) address: the tab's.
  assert.equal(referrer({ initiator: "null", tabUrl: "https://page.test/watch?v=1" }), "https://page.test/watch?v=1");
  assert.equal(referrer({ documentUrl: "about:blank", tabUrl: "https://page.test/watch?v=1" }), "https://page.test/watch?v=1");
  assert.equal(referrer({ tabUrl: "chrome://newtab/" }), undefined);
  assert.equal(referrer({}), undefined);
  // A referrer never carries a fragment.
  assert.equal(referrer({ documentUrl: "https://page.test/watch?v=1#t=5" }), "https://page.test/watch?v=1");
  assert.equal(referrer({ tabUrl: "https://page.test/watch#comments" }), "https://page.test/watch");
  // A page load: the tab still shows the page before it.
  assert.equal(referrer({ tabUrl: "https://page.test/old" }, "main_frame"), undefined);
  assert.equal(referrer({ initiator: "https://page.test", tabUrl: "https://page.test/old" }, "main_frame"), "https://page.test/");
});

test("the list keeps one entry per address, newest last, as first seen", () => {
  const a = entry("https://cdn.test/a.m3u8", { info: { quality: "720p" } });
  const b = entry("https://cdn.test/b.mpd", { kind: "dash" });
  const list = addEntry(addEntry([], a), b);
  assert.deepEqual(list, [a, b]);
  const again = addEntry(list, entry("https://cdn.test/a.m3u8", { seen_at: SEEN + 5000 }));
  assert.equal(again, list, "nothing changed, so nothing is written");
  assert.deepEqual(again, [a, b]);
});

test("a tab keeps its newest 50 entries", () => {
  let list: readonly MediaEntry[] = [];
  for (let n = 0; n <= MAX_ENTRIES; n++) list = addEntry(list, entry(`https://cdn.test/${n}.m3u8`));
  assert.equal(MAX_ENTRIES, 50);
  assert.equal(list.length, 50);
  assert.equal(list[0]?.url, "https://cdn.test/1.m3u8");
  assert.equal(list.at(-1)?.url, "https://cdn.test/50.m3u8");
});

test("a page load clears its tab's list before the page itself is classified", () => {
  const list = [entry("https://cdn.test/a.m3u8"), entry("https://cdn.test/b.m3u8")];
  assert.deepEqual(afterResponse(list, response("https://page.test/next", "main_frame", { "Content-Type": "text/html" })), []);
  assert.deepEqual(afterResponse(list, response("https://cdn.test/c.m3u8", "main_frame")), [
    { url: "https://cdn.test/c.m3u8", kind: "hls", seen_at: SEEN },
  ]);
  // Frames and other requests leave the list as it is.
  assert.equal(afterResponse(list, response("https://ads.test/frame", "sub_frame", { "Content-Type": "text/html" })), list);
  assert.equal(afterResponse(list, response("https://api.test/list", "xmlhttprequest", { "Content-Type": "application/json" })), list);
  assert.deepEqual(
    afterResponse(list, response("https://cdn.test/d.mpd", "xmlhttprequest")).map((found) => found.url),
    ["https://cdn.test/a.m3u8", "https://cdn.test/b.m3u8", "https://cdn.test/d.mpd"],
  );
  // An empty list stays the same list, so a page load without media writes nothing.
  const empty: MediaEntry[] = [];
  assert.equal(afterResponse(empty, response("https://page.test/", "main_frame", { "Content-Type": "text/html" })), empty);
});

test("fold puts variants under their master, and without probe answers the list stays flat", () => {
  const master = entry("https://cdn.test/master.m3u8");
  const low = entry("https://cdn.test/360p.m3u8", { master: master.url });
  const film = entry("https://cdn.test/film.mp4", { kind: "file", media: "video" });
  const high = entry("https://cdn.test/1080p.m3u8", { master: master.url });
  const orphan = entry("https://cdn.test/orphan.m3u8", { master: "https://cdn.test/gone.m3u8" });
  assert.deepEqual(fold([low, master, film, high, orphan]), [
    { entry: master, variants: [low, high] },
    { entry: film, variants: [] },
    { entry: orphan, variants: [] },
  ]);
  const flat = [entry("https://cdn.test/a.m3u8"), entry("https://cdn.test/b.m3u8")];
  assert.deepEqual(
    fold(flat),
    flat.map((listed) => ({ entry: listed, variants: [] })),
  );
  // Only an entry that is not a variant itself holds variants.
  const inner = entry("https://cdn.test/inner.m3u8", { master: low.url });
  assert.deepEqual(fold([master, low, inner]), [
    { entry: master, variants: [low] },
    { entry: inner, variants: [] },
  ]);
});

test("the badge shows the tab's count, or the problem instead", () => {
  assert.deepEqual(badgeFor(0, false), { text: "" });
  assert.deepEqual(badgeFor(3, false), { text: "3", colour: "#1d4ed8" });
  assert.deepEqual(badgeFor(3, true), { text: "!", colour: "#b42318" });
  assert.deepEqual(badgeFor(0, true), { text: "!", colour: "#b42318" });
});

test("each tab's list has its own key", () => {
  assert.equal(mediaKey(12), "media:12");
  assert.equal(tabIdFromKey("media:12"), 12);
  assert.equal(tabIdFromKey("media:problem"), undefined);
  assert.equal(tabIdFromKey("media:-1"), undefined);
  assert.equal(tabIdFromKey("media:1x"), undefined);
  assert.equal(tabIdFromKey("other:12"), undefined);
});

// The popup's messages (API design H "Popup and background").

function problem(code: string): MediaEntry["info"] {
  return { problem: { code, message: "why" } } as MediaEntry["info"];
}

test("a stream needs a probe until it has an answer that will not change", () => {
  assert.equal(needsProbe(entry("https://cdn.test/a.m3u8")), true);
  assert.equal(needsProbe(entry("https://cdn.test/a.mpd", { kind: "dash" })), true);
  assert.equal(needsProbe(entry("https://cdn.test/a.m3u8", { info: {} })), false);
  assert.equal(needsProbe(entry("https://cdn.test/a.m3u8", { info: { quality: "720p" } })), false);
  // The network, the server and a missing FFmpeg may all be different next time.
  for (const code of ["network", "http_status", "ffmpeg_missing"]) {
    assert.equal(needsProbe(entry("https://cdn.test/a.m3u8", { info: problem(code) })), true, code);
  }
  for (const code of ["protected", "live_stream", "unsupported_stream", "invalid_request", "unsupported_scheme"]) {
    assert.equal(needsProbe(entry("https://cdn.test/a.m3u8", { info: problem(code) })), false, code);
  }
  assert.equal(needsProbe(entry("https://cdn.test/film.mp4", { kind: "file", media: "video" })), false, "files are never probed");
});

test("a probe asks about unanswered streams newest first, then the answered HLS entries that may be masters", () => {
  const master = entry("https://cdn.test/master.m3u8", { info: { media: "video", quality: "1080p" } });
  const film = entry("https://cdn.test/film.mp4", { kind: "file", media: "video" });
  const fresh = entry("https://cdn.test/v720.m3u8");
  const unreachable = entry("https://cdn.test/v1080.m3u8", { info: problem("network") });
  const refused = entry("https://cdn.test/drm.mpd", { kind: "dash", info: problem("protected") });
  const split = entry("https://cdn.test/split.mpd", { kind: "dash", info: problem("ffmpeg_missing") });
  const forbidden = entry("https://cdn.test/v360.m3u8", { info: problem("http_status") });
  const variant = entry("https://cdn.test/v240.m3u8", { master: master.url, info: {} });
  const live = entry("https://cdn.test/live.m3u8", { info: problem("live_stream") });
  const list = [master, film, fresh, unreachable, refused, split, forbidden, variant, live];
  assert.deepEqual(
    probeTargets(list).map((listed) => listed.url),
    [forbidden.url, split.url, unreachable.url, fresh.url, live.url, master.url],
  );
  // With nothing unanswered there is no probe, even with masters listed.
  assert.deepEqual(probeTargets([master, film, refused, variant, live]), []);
  assert.deepEqual(probeTargets([]), []);
});

test("a probe asks about at most 20 addresses, the unanswered ones first", () => {
  const many = Array.from({ length: 25 }, (_, index) => entry(`https://cdn.test/${index}.m3u8`));
  const master = entry("https://cdn.test/master.m3u8", { info: { quality: "1080p" } });
  assert.equal(MAX_PROBE_ITEMS, 20);
  assert.deepEqual(
    probeTargets([master, ...many]).map((listed) => listed.url),
    many.slice(5).reverse().map((listed) => listed.url),
  );
  const few = many.slice(0, 19);
  assert.deepEqual(
    probeTargets([master, ...few]).map((listed) => listed.url),
    [...few].reverse().map((listed) => listed.url).concat(master.url),
  );
});

test("a probe request names each stream's address, kind and referrer", () => {
  assert.deepEqual(
    probeRequest([
      entry("https://cdn.test/a.m3u8", { referrer: "https://page.test/" }),
      entry("https://cdn.test/b.mpd", { kind: "dash" }),
      entry("https://cdn.test/film.mp4", { kind: "file", media: "video" }),
    ]),
    {
      items: [
        { url: "https://cdn.test/a.m3u8", stream: "hls", referrer: "https://page.test/" },
        { url: "https://cdn.test/b.mpd", stream: "dash" },
      ],
    },
  );
});

test("probe answers are stored in their entries, and part_of becomes the master's address", () => {
  const master = entry("https://cdn.test/master.m3u8");
  const film = entry("https://cdn.test/film.mp4", { kind: "file", media: "video" });
  const video = entry("https://cdn.test/v1080.m3u8");
  const audio = entry("https://cdn.test/en.m3u8");
  const list = [master, film, video, audio];
  const next = withProbeAnswers(
    list,
    [audio.url, video.url, master.url],
    [
      { duration_ms: 1_000, part_of: 2 },
      { duration_ms: 1_000, part_of: 2 },
      { media: "video", quality: "1080p", duration_ms: 1_000 },
    ],
  );
  assert.deepEqual(next, [
    { ...master, info: { media: "video", quality: "1080p", duration_ms: 1_000 } },
    film,
    { ...video, info: { duration_ms: 1_000 }, master: master.url },
    { ...audio, info: { duration_ms: 1_000 }, master: master.url },
  ]);
  // Answers for entries gone meanwhile, or no answers, change nothing.
  assert.equal(withProbeAnswers(list, ["https://cdn.test/gone.m3u8"], [{ quality: "720p" }]), list);
  assert.equal(withProbeAnswers(list, [video.url], []), list);
  assert.equal(withProbeAnswers(list, [video.url], ["not an answer"]), list);
});

test("part_of names a master only when it is another asked address", () => {
  const master = entry("https://cdn.test/master.m3u8");
  const video = entry("https://cdn.test/v1080.m3u8");
  for (const partOf of [1, -1, 2, 0.5, "0", null]) {
    const [, answered] = withProbeAnswers([master, video], [master.url, video.url], [{}, { part_of: partOf }]);
    assert.equal(answered?.master, undefined, String(partOf));
  }
  const [, folded] = withProbeAnswers([master, video], [master.url, video.url], [{}, { part_of: 0 }]);
  assert.equal(folded?.master, master.url);
});

test("a variant leaves its master only when the master was asked again and no longer lists it", () => {
  const master = entry("https://cdn.test/master.m3u8", { info: {} });
  const folded = entry("https://cdn.test/v1080.m3u8", { master: master.url, info: problem("network") });
  const [, alone] = withProbeAnswers([master, folded], [folded.url, master.url], [{}, {}]);
  assert.equal(alone?.master, undefined);
  const [, kept] = withProbeAnswers([master, folded], [folded.url], [{ duration_ms: 5 }]);
  assert.equal(kept?.master, master.url);
  assert.deepEqual(kept?.info, { duration_ms: 5 });
});

test("only well-formed answer fields are stored", () => {
  const video = entry("https://cdn.test/v1080.m3u8");
  const keep = (answer: unknown) => withProbeAnswers([video], [video.url], [answer])[0]?.info;
  assert.deepEqual(
    keep({ media: "audio", quality: "128 kb/s", duration_ms: 0, problem: { code: "protected", message: "m", field: "url" } }),
    { media: "audio", quality: "128 kb/s", duration_ms: 0, problem: { code: "protected", message: "m", field: "url" } },
  );
  assert.deepEqual(keep({ media: "film", quality: 7, duration_ms: -1, extra: true }), {});
  assert.deepEqual(keep({ quality: "", duration_ms: 2.5 }), {});
  assert.deepEqual(keep({ duration_ms: 2 ** 53 }), {}, "past 2^53 a count is not exact");
  assert.deepEqual(keep({ problem: { code: "made_up", message: "m" } }), {
    problem: { code: "internal", message: "malformed error from the Sluice app" },
  });
  assert.deepEqual(keep({ problem: "protected" }), {
    problem: { code: "internal", message: "malformed error from the Sluice app" },
  });
});

test("a popup download offers what the entry and its tab know", () => {
  const tab = { url: "https://video.test/talks/42", title: "Rust at scale", incognito: false };
  assert.deepEqual(
    popupOffer(
      entry("https://cdn.test/talks/42/master.m3u8", {
        mime: "application/vnd.apple.mpegurl",
        referrer: "https://video.test/",
        info: { media: "video", quality: "1080p" },
      }),
      tab,
    ),
    {
      url: "https://cdn.test/talks/42/master.m3u8",
      stream: "hls",
      title: "Rust at scale",
      referrer: "https://video.test/",
      tab_url: "https://video.test/talks/42",
      private_window: false,
      source: "popup",
      start_app: true,
    },
  );
  assert.deepEqual(
    popupOffer(entry("https://cdn.test/film.mp4", { kind: "file", media: "video", mime: "video/mp4", size: 5 * MIB }), {
      ...tab,
      incognito: true,
    }),
    {
      url: "https://cdn.test/film.mp4",
      mime: "video/mp4",
      total_bytes: 5 * MIB,
      tab_url: "https://video.test/talks/42",
      private_window: true,
      source: "popup",
      start_app: true,
    },
  );
  // A tab that shows no web page gives no address, and a stream without a title is named by Sluice.
  assert.deepEqual(popupOffer(entry("https://cdn.test/a.mpd", { kind: "dash" }), { url: "about:blank", incognito: false }), {
    url: "https://cdn.test/a.mpd",
    stream: "dash",
    private_window: false,
    source: "popup",
    start_app: true,
  });
});

test("a tab title is made one Sluice accepts: no control characters, at most 1,024 bytes", () => {
  const x = (count: number) => "x".repeat(count);
  assert.equal(MAX_TITLE_BYTES, 1024);
  assert.equal(offerTitle(undefined), undefined);
  assert.equal(offerTitle(" \t "), undefined);
  assert.equal(offerTitle("  Talk  "), "Talk");
  assert.equal(offerTitle("two\nlines\u0007and\u009fmore\u007f"), "two lines and more");
  assert.equal(offerTitle(x(1024)), x(1024));
  assert.equal(offerTitle(x(1025)), x(1024));
  assert.equal(offerTitle(`${x(1023)} and more`), x(1023), "no space is left at the cut");
  // The cut falls at the end of a character: "é" takes 2 bytes, "😀" 4.
  assert.equal(offerTitle(`${x(1023)}é`), x(1023));
  assert.equal(offerTitle(`${x(1022)}é`), `${x(1022)}é`);
  assert.equal(offerTitle(`${x(1021)}😀`), x(1021));
  assert.equal(offerTitle(`${x(1020)}😀`), `${x(1020)}😀`);
  assert.equal(new TextEncoder().encode(offerTitle("é".repeat(600))).length, 1024);
  // A lone surrogate cannot travel as JSON to Sluice.
  assert.equal(offerTitle("a\ud800b\udc00c"), "a�b�c");
  assert.equal(offerTitle("😀"), "😀");
});

test("popup messages are read strictly", () => {
  assert.deepEqual(popupMessage({ type: "media_probe", tab_id: 7 }), { type: "media_probe", tab_id: 7 });
  assert.deepEqual(popupMessage({ type: "media_download", tab_id: 0, url: "https://cdn.test/a.m3u8", extra: 1 }), {
    type: "media_download",
    tab_id: 0,
    url: "https://cdn.test/a.m3u8",
  });
  const bad: unknown[] = [
    undefined,
    null,
    "media_probe",
    [],
    { type: "media_probe" },
    { type: "media_probe", tab_id: -1 },
    { type: "media_probe", tab_id: 1.5 },
    { type: "media_probe", tab_id: "7" },
    { type: "media_probe", tab_id: 2 ** 53 },
    { type: "media_download", tab_id: 7 },
    { type: "media_download", tab_id: 7, url: 5 },
    { type: "offer", tab_id: 7, url: "https://cdn.test/a.m3u8" },
  ];
  for (const message of bad) {
    assert.equal(popupMessage(message), undefined, JSON.stringify(message));
  }
});
