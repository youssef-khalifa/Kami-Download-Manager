// Plays the browser for a live check: starts sluice-host.exe the way Chrome does (origin as
// the first argument), then speaks native messaging (4-byte little-endian length + JSON).
// Every offer points at the local file server (file-server.mjs), so accepted offers really
// download, and --quit comes while the first download is still running. When the server made
// test streams, it also asks probe_media about them, as the popup does, and offers each one.
// Usage: node browser-sim.mjs <host.exe> <app.exe> <manifest.json>
// (SLUICE_PIPE, SLUICE_DATA_DIR and SLUICE_DOWNLOAD_DIR are inherited.) Normally run by
// run.ps1, which sets a throwaway data folder, download folder and pipe name first.

import { spawn, spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";

const [hostExe, appExe, manifestPath] = process.argv.slice(2);
const manifest = JSON.parse(readFileSync(manifestPath, "utf8"));
const served = (name) => manifest.files.find((file) => file.saved_as === name);
const liveCheck = served("live-check.zip");
const spoofed = served("invoice_fdp.exe");
const origin = "chrome-extension://bncghnghjmcmgojnpjkobbakmgkebakb/";
const host = spawn(hostExe, [origin, "--parent-window=0"], { stdio: ["pipe", "pipe", "inherit"] });

let buffer = Buffer.alloc(0);
const inbox = [];
const waiters = [];
host.stdout.on("data", (chunk) => {
  buffer = Buffer.concat([buffer, chunk]);
  while (buffer.length >= 4) {
    const length = buffer.readUInt32LE(0);
    if (buffer.length < 4 + length) break;
    const message = JSON.parse(buffer.subarray(4, 4 + length).toString("utf8"));
    buffer = buffer.subarray(4 + length);
    console.log("<-", JSON.stringify(message));
    const waiter = waiters.shift();
    if (waiter) waiter(message);
    else inbox.push(message);
  }
});
const exited = new Promise((resolve) => host.on("exit", (code) => resolve(code)));

function send(message) {
  const body = Buffer.from(JSON.stringify(message), "utf8");
  const head = Buffer.alloc(4);
  head.writeUInt32LE(body.length);
  host.stdin.write(Buffer.concat([head, body]));
  console.log("->", JSON.stringify(message));
}

function next(timeoutMs = 20_000) {
  if (inbox.length > 0) return Promise.resolve(inbox.shift());
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`no message within ${timeoutMs} ms`)), timeoutMs);
    waiters.push((message) => {
      clearTimeout(timer);
      resolve(message);
    });
  });
}

const checks = [];
function check(name, ok, detail = "") {
  checks.push({ name, ok });
  console.log(`${ok ? "PASS" : "FAIL"} ${name}${detail ? ` (${detail})` : ""}`);
}

try {
  send({ v: 1, id: 1, type: "hello", body: { extension_version: "0.1.0", browser: "chrome" } });
  const welcome = await next();
  check("hello answered by the host while the app is closed", welcome.re === 1 && welcome.type === "welcome" && welcome.body?.app_running === false);

  send({ v: 1, id: 2, type: "ping" });
  const pong = await next();
  check("ping answered", pong.re === 2 && pong.type === "pong");

  send({
    v: 1,
    id: 3,
    type: "offer",
    body: { url: liveCheck.url, referrer: liveCheck.referrer, source: "context_menu" },
  });
  const first = await next(30_000);
  const second = first.type === "app_state" ? await next(30_000) : first;
  check("the host started the app and announced it", first.type === "app_state" && first.body?.app_running === true);
  check(
    "the app accepted the offer",
    second.re === 3 && second.type === "offer_result" && second.body?.decision === "accepted" && Number.isInteger(second.body?.download_id),
    `download_id ${second.body?.download_id}`,
  );

  send({ v: 1, id: 4, type: "hello", body: { extension_version: "0.1.0", browser: "chrome", user_agent: "LiveCheck/1.0" } });
  const live = await next();
  check(
    "hello now answered by the running app",
    live.re === 4 && live.body?.app_running === true && Array.isArray(live.body?.capture?.extensions),
    `app ${live.body?.app_version}`,
  );

  send({ v: 1, id: 5, type: "offer", body: { url: "ftp://127.0.0.1/x.zip", source: "context_menu" } });
  const refused = await next();
  check("a bad address is refused with unsupported_scheme", refused.re === 5 && refused.type === "error" && refused.body?.code === "unsupported_scheme");

  // A page link that hides U+202E (right-to-left override) in the file name (audit V1).
  send({ v: 1, id: 6, type: "offer", body: { url: spoofed.url, source: "context_menu" } });
  const spoof = await next();
  check(
    "a link hiding a right-to-left override is accepted (its name is checked in the window)",
    spoof.re === 6 && spoof.type === "offer_result" && spoof.body?.decision === "accepted",
    `download_id ${spoof.body?.download_id}`,
  );

  // Media capture (plan T16): what the popup asks about the page's streams, then its downloads.
  // The streams come from file-server.mjs, made with FFmpeg; without it there are none.
  const streams = manifest.streams ?? [];
  if (streams.length === 0) {
    console.log("SKIP the stream offers and the probe: the file server made no streams (FFmpeg is not on PATH)");
  } else {
    const byPath = (path) => streams.find((stream) => stream.path === path);
    const master = byPath("hls-ts/master.m3u8");
    const variant = master.url.replace("master.m3u8", "video/index.m3u8");
    const asked = [
      { url: master.url, stream: "hls", referrer: master.referrer },
      { url: variant, stream: "hls", referrer: master.referrer },
      ...["hls-fmp4/index.m3u8", "dash/manifest.mpd", "locked/index.m3u8", "live/index.m3u8"].map((path) => ({
        url: byPath(path).url,
        stream: path.endsWith(".mpd") ? "dash" : "hls",
        referrer: byPath(path).referrer,
      })),
    ];
    send({ v: 1, id: 7, type: "probe_media", body: { items: asked } });
    const info = await next(20_000);
    const items = info.body?.items ?? [];
    check("probe_media is answered with media_info, one entry per address", info.re === 7 && info.type === "media_info" && items.length === asked.length, JSON.stringify(info.body));
    const about8s = (item) => Math.abs((item?.duration_ms ?? 0) - 8000) <= 100;
    const clear = (item) => item?.problem === undefined;
    check("the HLS master is a 180p video of 8 s that Sluice can download", items[0]?.media === "video" && items[0]?.quality === "180p" && about8s(items[0]) && clear(items[0]), JSON.stringify(items[0]));
    check("the master's video playlist points to it (part_of 0)", items[1]?.part_of === 0, JSON.stringify(items[1]));
    check("the fragmented MP4 playlist is 8 s and downloadable", about8s(items[2]) && clear(items[2]), JSON.stringify(items[2]));
    check("the DASH manifest is a 180p video of 8 s and downloadable", items[3]?.media === "video" && items[3]?.quality === "180p" && about8s(items[3]) && clear(items[3]), JSON.stringify(items[3]));
    check("the AES-128 playlist is refused as protected", items[4]?.problem?.code === "protected", JSON.stringify(items[4]));
    check("the playlist without an end is refused as live", items[5]?.problem?.code === "live_stream", JSON.stringify(items[5]));

    let id = 8;
    for (const stream of streams) {
      send({ v: 1, id, type: "offer", body: { url: stream.url, referrer: stream.referrer, ...stream.offer } });
      const result = await next();
      check(
        `the app accepted the ${stream.offer.source} offer of ${stream.path}`,
        result.re === id && result.type === "offer_result" && result.body?.decision === "accepted",
        `download_id ${result.body?.download_id}`,
      );
      id += 1;
    }
  }

  // SD-03: the quit saves the running download and closes within 5 s (shutdown waits 3 s at most).
  const quitSent = Date.now();
  const quit = spawnSync(appExe, ["--quit"], { timeout: 20_000 });
  check("a second launch with --quit exits cleanly", quit.status === 0, `exit ${quit.status}`);
  const closed = await next(30_000);
  const quitMs = Date.now() - quitSent;
  check("the host reports the app closed", closed.type === "app_state" && closed.body?.app_running === false);
  check("the app closed within 5 s of --quit, with a download running", quitMs < 5_000, `${quitMs} ms`);
} catch (error) {
  check("exchange completed", false, String(error));
} finally {
  host.stdin.end();
  const code = await Promise.race([exited, new Promise((resolve) => setTimeout(() => resolve("timeout"), 10_000))]);
  check("the host exits when the browser closes stdin", code === 0, `exit ${code}`);
  if (code === "timeout") host.kill();
}

const failed = checks.filter((item) => !item.ok).length;
console.log(`${checks.length - failed}/${checks.length} checks passed`);
process.exit(failed === 0 ? 0 : 1);
