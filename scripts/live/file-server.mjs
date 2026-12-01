// Local file server for the live check: real downloads without the internet. It serves
// generated files under /files/ on 127.0.0.1 only, honours one byte range and If-Range, and
// caps the total rate, so the browser check quits the app while a transfer is still running
// and the next start has to resume it. GET /stats reports what it served.
// Usage: node file-server.mjs <manifest.json> [bytes per second in total, default 16 MiB]
// It writes the manifest (address, files, sizes, SHA-256) once it listens, then serves until
// stopped. Normally run by run.ps1.

import { createHash, randomBytes } from "node:crypto";
import { renameSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";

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
// `openings` counts, per saved name, the requests that start a file from byte 0 without
// If-Range: a download that resumes after a quit opens its file once in all.
const stats = { requests: 0, ranged: 0, with_if_range: 0, stale_if_range: 0, cut_short: 0, openings: {} };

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
  let name = null;
  try {
    if (address.pathname.startsWith("/files/")) name = decodeURIComponent(address.pathname.slice("/files/".length));
  } catch {
    // A malformed escape: no such file.
  }
  const file = name === null ? undefined : files.get(name);
  if (!file) return plain(response, 404, "no such file");
  if (request.method !== "GET" && request.method !== "HEAD") return plain(response, 405, "GET or HEAD only");

  const headers = {
    "Accept-Ranges": "bytes",
    "Content-Type": "application/octet-stream",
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
  if (start === 0 && ifRange === undefined) {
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
  };
  // Written whole, then renamed, so a reader never sees half of it.
  writeFileSync(`${manifestPath}.tmp`, JSON.stringify(manifest, null, 2));
  renameSync(`${manifestPath}.tmp`, manifestPath);
  console.log(`serving ${files.size} files on ${base}, ${rate} bytes/s in total`);
});
