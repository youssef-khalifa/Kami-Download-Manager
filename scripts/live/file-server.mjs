// Local file server for the live check: real downloads without the internet. It serves
// generated files under /files/ on 127.0.0.1 only, honours one byte range and If-Range, and
// caps the total rate, so the browser check quits the app while a transfer is still running
// and the next start has to resume it. GET /stats reports what it served.
// With FFmpeg on PATH it also makes test streams at start (plan T16) and serves them under
// /streams/, with a page at /page that plays a clip and loads the streams' manifests.
// Usage: node file-server.mjs <manifest.json> [bytes per second in total, default 16 MiB]
// It writes the manifest (address, files, sizes, SHA-256, streams) once it listens, then serves
// until stopped. The streams are made in a `streams` folder next to the manifest. Normally run
// by run.ps1.

import { spawnSync } from "node:child_process";
import { createHash, randomBytes } from "node:crypto";
import { mkdirSync, readdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { dirname, extname, join } from "node:path";

const MiB = 1024 * 1024;
const [manifestPath, rateText = String(16 * MiB)] = process.argv.slice(2);
const rate = Number(rateText);
if (!manifestPath || !(rate > 0)) {
  console.error("usage: node file-server.mjs <manifest.json> [bytes per second]");
  process.exit(2);
}

// What the live check downloads: the name in the address, the name Sluice must save it under,
// its size, how it is added (browser offer or window form), and the referrer page of the offer.
const table = [
  { served: "live-check.zip", savedAs: "live-check.zip", size: 64 * MiB, via: "browser", referrer: "/downloads" },
  // A link hiding U+202E (right-to-left override) in its name (audit V1).
  { served: "invoice‮fdp.exe", savedAs: "invoice_fdp.exe", size: 256 * 1024, via: "browser" },
  { served: "ui-check.zip", savedAs: "ui-check.zip", size: 64 * MiB, via: "window" },
  // Handed to the running app by a second launch with --add (AC-07).
  { served: "cli-check.zip", savedAs: "cli-check.zip", size: 4 * MiB, via: "command line" },
];
const lastModified = new Date(Math.floor(Date.now() / 1000) * 1000).toUTCString();
const files = new Map();
for (const entry of table) {
  const body = randomBytes(entry.size);
  const sha256 = createHash("sha256").update(body).digest("hex");
  files.set(entry.served, { ...entry, body, sha256, etag: `"${sha256.slice(0, 32)}"` });
}
// The test streams: 8 s of a test picture and a 440 Hz tone each, made with the local FFmpeg.
// `saved_as` is the name Sluice must give the output (C11: the title or the address, then the
// quality label), and `expect` is `completed` or the code of the refusal. A refused stream must
// never get a request past its playlist: no key, no segment.
const STREAM_SECONDS = 8;
const streamTable = [
  {
    path: "hls-ts/master.m3u8",
    offer: { stream: "hls", title: "Live check HLS", source: "popup" },
    saved_as: "Live check HLS (180p).mp4",
    expect: "completed",
    quality: "180p",
  },
  {
    path: "hls-fmp4/index.m3u8",
    offer: { stream: "hls", title: "Live check fMP4", source: "popup" },
    saved_as: "Live check fMP4.mp4",
    expect: "completed",
    quality: null,
  },
  // No kind and no title: the path makes it a stream, and the address names it (C13).
  {
    path: "dash/manifest.mpd",
    offer: { source: "context_menu" },
    saved_as: "manifest (180p).mp4",
    expect: "completed",
    quality: "180p",
  },
  {
    path: "locked/index.m3u8",
    offer: { stream: "hls", title: "Live check locked", source: "popup" },
    saved_as: "Live check locked.mp4",
    expect: "protected",
  },
  {
    path: "live/index.m3u8",
    offer: { stream: "hls", title: "Live check live", source: "popup" },
    saved_as: "Live check live.mp4",
    expect: "live_stream",
  },
];
const streamTypes = {
  ".m3u8": "application/vnd.apple.mpegurl",
  ".mpd": "application/dash+xml",
  ".ts": "video/mp2t",
  ".m4s": "video/iso.segment",
  ".mp4": "video/mp4",
  ".bin": "application/octet-stream",
};

function ffmpeg(args, cwd) {
  const run = spawnSync("ffmpeg", ["-hide_banner", "-loglevel", "error", "-y", ...args], { cwd, encoding: "utf8" });
  if (run.error || run.status !== 0) {
    throw new Error(`ffmpeg ${args.join(" ")} failed: ${run.error ?? run.stderr}`);
  }
}

/** Makes the streams in `root`; false when FFmpeg is not on PATH. */
function makeStreams(root) {
  const probe = spawnSync("ffmpeg", ["-hide_banner", "-encoders"], { encoding: "utf8" });
  if (probe.error || probe.status !== 0) return false;
  // H.264 plays in every browser (T17); MPEG-4 Part 2 is the fallback of the engine's tests.
  const h264 = /\blibx264\b/.test(probe.stdout);
  const video = h264
    ? ["-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", "-g", "50", "-keyint_min", "50", "-sc_threshold", "0"]
    : ["-c:v", "mpeg4", "-g", "50"];
  const codecs = h264 ? "avc1.42c00d,mp4a.40.2" : "mp4v.20.9,mp4a.40.2";
  const picture = ["-f", "lavfi", "-i", `testsrc2=size=320x180:rate=25:duration=${STREAM_SECONDS}`];
  const tone = ["-f", "lavfi", "-i", `sine=frequency=440:sample_rate=48000:duration=${STREAM_SECONDS}`];
  const audio = ["-c:a", "aac", "-b:a", "96k"];
  const hls = ["-f", "hls", "-hls_time", "2", "-hls_playlist_type", "vod"];
  const folder = (name) => {
    const path = join(root, name);
    mkdirSync(path, { recursive: true });
    return path;
  };

  // HLS in TS with its audio apart: a master, a video playlist and an audio rendition.
  const ts = folder("hls-ts");
  folder("hls-ts/video");
  folder("hls-ts/audio");
  ffmpeg([...picture, ...video, "-an", ...hls, "-hls_segment_filename", "video/%03d.ts", "video/index.m3u8"], ts);
  ffmpeg([...tone, ...audio, "-vn", ...hls, "-hls_segment_filename", "audio/%03d.ts", "audio/index.m3u8"], ts);
  writeFileSync(
    join(ts, "master.m3u8"),
    [
      "#EXTM3U",
      "#EXT-X-VERSION:3",
      '#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="aud",NAME="English",LANGUAGE="en",DEFAULT=YES,AUTOSELECT=YES,URI="audio/index.m3u8"',
      `#EXT-X-STREAM-INF:BANDWIDTH=400000,RESOLUTION=320x180,CODECS="${codecs}",AUDIO="aud"`,
      "video/index.m3u8",
      "",
    ].join("\n"),
  );

  // HLS in fragmented MP4: one playlist, video and audio together, an init section.
  ffmpeg(
    [...picture, ...tone, ...video, ...audio, ...hls, "-hls_segment_type", "fmp4", "-hls_fmp4_init_filename", "init.mp4",
      "-hls_segment_filename", "%03d.m4s", "index.m3u8"],
    folder("hls-fmp4"),
  );

  // DASH with a segment template and timeline: a video set and an audio set.
  ffmpeg(
    [...picture, ...tone, "-map", "0:v", "-map", "1:a", ...video, ...audio, "-f", "dash", "-seg_duration", "2",
      "-use_template", "1", "-use_timeline", "1", "-adaptation_sets", "id=0,streams=v id=1,streams=a", "manifest.mpd"],
    folder("dash"),
  );

  // The two refusals, written by hand over copies of the TS video segments.
  const segments = readdirSync(join(ts, "video")).filter((name) => name.endsWith(".ts")).sort();
  const playlist = (head, tail) =>
    [
      "#EXTM3U",
      "#EXT-X-VERSION:3",
      "#EXT-X-TARGETDURATION:2",
      ...head,
      ...segments.flatMap((name) => ["#EXTINF:2.0,", name]),
      ...tail,
      "",
    ].join("\n");
  for (const [name, head, tail] of [
    ["locked", ["#EXT-X-PLAYLIST-TYPE:VOD", '#EXT-X-KEY:METHOD=AES-128,URI="key.bin"'], ["#EXT-X-ENDLIST"]],
    ["live", ["#EXT-X-MEDIA-SEQUENCE:0"], []],
  ]) {
    const path = folder(name);
    for (const segment of segments) writeFileSync(join(path, segment), readFileSync(join(ts, "video", segment)));
    writeFileSync(join(path, "index.m3u8"), playlist(head, tail));
  }
  writeFileSync(join(root, "locked", "key.bin"), randomBytes(16));

  // A clip the page plays.
  ffmpeg([...picture, ...tone, ...video, ...audio, "-movflags", "+faststart", "clip.mp4"], root);
  return true;
}

/** Every file under `root`, by its address path below /streams/. */
function streamFilesIn(root, prefix = "") {
  const found = new Map();
  for (const entry of readdirSync(join(root, prefix), { withFileTypes: true })) {
    const path = prefix ? `${prefix}/${entry.name}` : entry.name;
    if (entry.isDirectory()) {
      for (const [key, value] of streamFilesIn(root, path)) found.set(key, value);
    } else {
      const body = readFileSync(join(root, path));
      const sha256 = createHash("sha256").update(body).digest("hex");
      const type = streamTypes[extname(entry.name)] ?? "application/octet-stream";
      found.set(path, { body, size: body.length, etag: `"${sha256.slice(0, 32)}"`, type });
    }
  }
  return found;
}

const streamRoot = join(dirname(manifestPath), "streams");
const hasStreams = makeStreams(streamRoot);
const streamFiles = hasStreams ? streamFilesIn(streamRoot) : new Map();
const page = `<!doctype html>
<html lang="en">
<meta charset="utf-8">
<title>Sluice live check</title>
<h1>Sluice live check</h1>
<video id="clip" controls muted autoplay playsinline src="/streams/clip.mp4"></video>
<script>
  for (const path of ${JSON.stringify(streamTable.map((stream) => `/streams/${stream.path}`))}) fetch(path).catch(() => {});
</script>
</html>
`;

// `openings` counts, per saved name, the requests that start a file from byte 0 without
// If-Range: a download that resumes after a quit opens its file once in all. `streams` counts
// the requests for each stream file.
const stats = { requests: 0, ranged: 0, with_if_range: 0, stale_if_range: 0, cut_short: 0, openings: {}, streams: {} };

// One token bucket for every connection: each 64 KiB chunk waits for its slot. Slots may fall
// up to 50 ms behind the clock, so a timer that fires late (Windows timers are coarse) is made
// up by the next chunks instead of lowering the rate.
const CHUNK = 64 * 1024;
const CATCH_UP_MS = 50;
let nextSlot = 0;
function pace(bytes) {
  const now = performance.now();
  const start = Math.max(nextSlot, now - CATCH_UP_MS);
  nextSlot = start + (bytes * 1000) / rate;
  return start > now ? new Promise((resolve) => setTimeout(resolve, start - now)) : Promise.resolve();
}

// The one range of a `size`-byte file that a Range header asks for. `null` means the whole
// file: RFC 9110 lets a server ignore a Range it does not support (several ranges) or one that
// is invalid.
function parseRange(header, size) {
  const match = /^bytes=(\d*)-(\d*)$/.exec(header.trim());
  if (!match || (match[1] === "" && match[2] === "")) return null;
  if (match[1] === "") {
    const length = Math.min(Number(match[2]), size);
    return length === 0 ? "unsatisfiable" : { start: size - length, end: size - 1 };
  }
  const start = Number(match[1]);
  if (match[2] !== "" && Number(match[2]) < start) return null;
  if (start >= size) return "unsatisfiable";
  return { start, end: match[2] === "" ? size - 1 : Math.min(Number(match[2]), size - 1) };
}

function writable(response) {
  return new Promise((resolve) => {
    const done = () => {
      response.off("drain", done);
      response.off("close", done);
      resolve();
    };
    response.on("drain", done);
    response.on("close", done);
  });
}

async function stream(response, body) {
  let closed = false;
  response.on("close", () => {
    closed = true;
  });
  for (let offset = 0; offset < body.length && !closed; offset += CHUNK) {
    const chunk = body.subarray(offset, offset + CHUNK);
    await pace(chunk.length);
    if (!closed && !response.write(chunk)) await writable(response);
  }
  if (closed) stats.cut_short += 1;
  else response.end();
}

function plain(response, status, text) {
  response.writeHead(status, { "Content-Type": "text/plain; charset=utf-8" });
  response.end(text);
}

function serve(request, response) {
  stats.requests += 1;
  response.on("error", () => {});
  const address = new URL(request.url, "http://127.0.0.1");
  if (address.pathname === "/stats") {
    response.writeHead(200, { "Content-Type": "application/json" });
    response.end(JSON.stringify(stats));
    return;
  }
  if (address.pathname === "/page" && hasStreams) {
    response.writeHead(200, { "Content-Type": "text/html; charset=utf-8" });
    response.end(page);
    return;
  }
  let name = null;
  let file;
  try {
    if (address.pathname.startsWith("/files/")) {
      name = decodeURIComponent(address.pathname.slice("/files/".length));
      file = files.get(name);
    } else if (address.pathname.startsWith("/streams/")) {
      name = decodeURIComponent(address.pathname.slice("/streams/".length));
      file = streamFiles.get(name);
      if (file) stats.streams[name] = (stats.streams[name] ?? 0) + 1;
    }
  } catch {
    // A malformed escape: no such file.
  }
  if (!file) return plain(response, 404, "no such file");
  if (request.method !== "GET" && request.method !== "HEAD") return plain(response, 405, "GET or HEAD only");

  const headers = {
    "Accept-Ranges": "bytes",
    "Content-Type": file.type ?? "application/octet-stream",
    ETag: file.etag,
    "Last-Modified": lastModified,
  };
  let start = 0;
  let end = file.size - 1;
  let status = 200;
  const ifRange = request.headers["if-range"];
  if (request.headers.range !== undefined) {
    if (ifRange !== undefined && ifRange !== file.etag && ifRange !== lastModified) {
      stats.stale_if_range += 1; // the copy changed: the whole file again
    } else {
      const range = parseRange(request.headers.range, file.size);
      if (range === "unsatisfiable") {
        response.writeHead(416, { ...headers, "Content-Range": `bytes */${file.size}` });
        response.end();
        return;
      }
      if (range) {
        ({ start, end } = range);
        status = 206;
        headers["Content-Range"] = `bytes ${start}-${end}/${file.size}`;
        stats.ranged += 1;
        if (ifRange !== undefined) stats.with_if_range += 1;
      }
    }
  }
  if (file.savedAs !== undefined && start === 0 && ifRange === undefined) {
    stats.openings[file.savedAs] = (stats.openings[file.savedAs] ?? 0) + 1;
  }
  headers["Content-Length"] = String(end - start + 1);
  response.writeHead(status, headers);
  if (request.method === "HEAD") return response.end();
  void stream(response, file.body.subarray(start, end + 1));
}

const server = createServer(serve);
server.on("clientError", (_error, socket) => socket.destroy());
server.listen(0, "127.0.0.1", () => {
  const base = `http://127.0.0.1:${server.address().port}`;
  const manifest = {
    base,
    rate_bps: rate,
    files: [...files.values()].map((file) => ({
      url: `${base}/files/${encodeURIComponent(file.served)}`,
      saved_as: file.savedAs,
      size: file.size,
      sha256: file.sha256,
      via: file.via,
      referrer: file.referrer ? `${base}${file.referrer}` : null,
    })),
    // Empty without FFmpeg; run.ps1 then says the stream checks did not run.
    page: hasStreams ? `${base}/page` : null,
    streams: hasStreams
      ? streamTable.map((stream) => ({
          ...stream,
          url: `${base}/streams/${stream.path}`,
          referrer: `${base}/page`,
          duration_ms: STREAM_SECONDS * 1000,
        }))
      : [],
  };
  // Written whole, then renamed, so a reader never sees half of it.
  writeFileSync(`${manifestPath}.tmp`, JSON.stringify(manifest, null, 2));
  renameSync(`${manifestPath}.tmp`, manifestPath);
  console.log(
    `serving ${files.size} files and ${streamFiles.size} stream files on ${base}, ${rate} bytes/s in total`,
  );
});
