// Browser end to end for media capture (plan T17): a real Edge with the unpacked extension, the
// built native host and app, and the test streams of file-server.mjs. Nothing leaves the
// machine: the page and its streams are served on 127.0.0.1.
//
// What it does, as a user would:
//   1. grants the extension access to sites from its popup (the popup's button by a DevTools
//      click, the browser's own dialog through press-button.ps1);
//   2. opens a page that plays a clip and loads five stream manifests, and reads the badge;
//   3. opens the popup with Sluice closed (D3: a flat list, and Download starts Sluice), and
//      presses Download on the HLS master;
//   4. opens the popup again, now with details from Sluice: quality, length, and the refusals
//      of the protected and the live stream with no Download; presses Download on the DASH one;
//   5. reads both files back with ffprobe (picture, sound, length) and their Mark of the Web.
//
// Throwaway everything: an Edge profile, Sluice's data, download folder and pipe (environment
// variables the browser passes on to the host and the host to the app), and the native-host
// registration of Edge, whose earlier value is put back at the end. The work folder is deleted
// when every check passed and kept otherwise.
//
// Usage: node scripts/live/browser-e2e.mjs [release|debug] [evidence folder]
// Needs: the executables built for that profile, `npm run build` in extension/, Edge, and
// FFmpeg with ffprobe on PATH. Sluice itself must not be running.

import { spawn, spawnSync } from "node:child_process";
import { createHash, randomBytes } from "node:crypto";
import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const repo = resolve(here, "..", "..");
const [build = "release", evidence] = process.argv.slice(2);
const appExe = join(repo, "target", build, "sluice.exe");
const hostExe = join(repo, "target", build, "sluice-host.exe");
const dist = join(repo, "extension", "dist");
const HOST_NAME = "local.sluice.host";
const HOST_KEY = `HKCU\\Software\\Microsoft\\Edge\\NativeMessagingHosts\\${HOST_NAME}`;
const PORT = 9335;
const PAGE_TITLE = "Sluice live check";

const sleep = (ms) => new Promise((done) => setTimeout(done, ms));
const checks = [];
function check(name, ok, detail = "") {
  checks.push({ name, ok: Boolean(ok) });
  console.log(`${ok ? "PASS" : "FAIL"} ${name}${detail ? ` (${detail})` : ""}`);
}
async function waitUntil(probe, ms, step = 250) {
  const end = Date.now() + ms;
  let value = await probe();
  while (!value && Date.now() < end) {
    await sleep(step);
    value = await probe();
  }
  return value;
}
// Which process has the focus, sampled every 50 ms for `ms`: each change as
// "<ms since `mark()`> <process>". An extension popup closes when another window takes the
// focus, so a popup that closed is told apart: a change that comes from Sluice's start, or
// someone using another window. `ready` settles once the first sample is in.
function watchFocus(ms) {
  const script = [
    "Add-Type -Namespace E2e -Name Focus -MemberDefinition '",
    '[DllImport("user32.dll")] public static extern System.IntPtr GetForegroundWindow();',
    '[DllImport("user32.dll")] public static extern int GetWindowThreadProcessId(System.IntPtr window, out int id);',
    "';",
    `$end = [DateTimeOffset]::Now.ToUnixTimeMilliseconds() + ${ms}; $last = '';`,
    "while ([DateTimeOffset]::Now.ToUnixTimeMilliseconds() -lt $end) {",
    "$id = 0; [void][E2e.Focus]::GetWindowThreadProcessId([E2e.Focus]::GetForegroundWindow(), [ref]$id);",
    "$name = if ($id) { (Get-Process -Id $id -ErrorAction SilentlyContinue).ProcessName } else { 'nothing' };",
    "if ($name -ne $last) { '{0} {1}' -f [DateTimeOffset]::Now.ToUnixTimeMilliseconds(), $name; $last = $name }",
    "Start-Sleep -Milliseconds 50 }",
  ].join(" ");
  const child = spawn("powershell", ["-NoProfile", "-Command", script], { stdio: ["ignore", "pipe", "ignore"] });
  const changes = [];
  let first;
  const ready = new Promise((done) => (first = done));
  let rest = "";
  child.stdout.on("data", (chunk) => {
    rest += chunk;
    const lines = rest.split(/\r?\n/);
    rest = lines.pop();
    for (const line of lines.filter(Boolean)) {
      const [at, name] = line.split(" ");
      changes.push({ at: Number(at), name });
      first();
    }
  });
  let markedAt = 0;
  const done = new Promise((finish) => child.on("exit", finish)).then(() =>
    changes.map(({ at, name }) => `${at - markedAt} ms ${name}`).join(", "),
  );
  setTimeout(first, 10_000);
  return { ready, done, mark: () => (markedAt = Date.now()) };
}
function fail(message) {
  console.log(`CANNOT RUN ${message}`);
  process.exit(2);
}

// ---- What must be there first.
const edgeExe = [
  join(process.env["ProgramFiles(x86)"] ?? "", "Microsoft", "Edge", "Application", "msedge.exe"),
  join(process.env.ProgramFiles ?? "", "Microsoft", "Edge", "Application", "msedge.exe"),
].find((path) => existsSync(path));
if (!edgeExe) fail("Microsoft Edge is not installed");
for (const path of [appExe, hostExe, join(dist, "manifest.json"), join(dist, "popup.js")]) {
  if (!existsSync(path)) fail(`${path} is missing: build first`);
}
for (const tool of ["ffmpeg", "ffprobe"]) {
  if (spawnSync(tool, ["-version"]).status !== 0) fail(`${tool} is not on PATH`);
}
const running = spawnSync("tasklist", ["/FI", "IMAGENAME eq sluice.exe", "/NH"], { encoding: "utf8" }).stdout;
if (/sluice\.exe/i.test(running)) fail("Sluice is running: quit it first, the check starts its own instance");

// The development extension's id comes from the public key in its manifest (as
// register-dev-host.ps1 works it out).
const publicKey = JSON.parse(readFileSync(join(repo, "extension", "manifest.json"), "utf8")).key;
const extensionId = [...createHash("sha256").update(Buffer.from(publicKey, "base64")).digest().subarray(0, 16)]
  .map((byte) => String.fromCharCode(97 + (byte >> 4), 97 + (byte & 15)))
  .join("");
const popupUrl = `chrome-extension://${extensionId}/popup.html`;

// ---- Throwaway folders and names.
const suffix = randomBytes(4).toString("hex");
const work = join(tmpdir(), `sluice-e2e-${suffix}`);
const data = join(work, "data");
const downloads = join(data, "downloads");
const profile = join(work, "edge-profile");
mkdirSync(data, { recursive: true });
const env = {
  ...process.env,
  SLUICE_DATA_DIR: data,
  SLUICE_DOWNLOAD_DIR: downloads,
  SLUICE_PIPE: `\\\\.\\pipe\\sluice-e2e-${suffix}`,
};
const userDownloads =
  spawnSync("powershell", ["-NoProfile", "-Command", "(New-Object -ComObject Shell.Application).NameSpace('shell:Downloads').Self.Path"], {
    encoding: "utf8",
  }).stdout.trim() || join(process.env.USERPROFILE ?? "", "Downloads");
const ours = (name) => name.startsWith(PAGE_TITLE) || name.endsWith(".sluice-media");
const listOurs = (folder) => (existsSync(folder) ? readdirSync(folder).filter(ours) : []);
const alreadyThere = listOurs(userDownloads);
console.log(`Work folder: ${work}`);
console.log(`Edge: ${edgeExe}`);
console.log(`Extension: chrome-extension://${extensionId}/ from ${dist}`);

// ---- Edge's native-host registration: what it was, so it can be put back.
function readHostKey() {
  const run = spawnSync("reg", ["query", HOST_KEY, "/ve"], { encoding: "utf8" });
  if (run.status !== 0) return { exists: false, value: null };
  const value = /\(Default\)\s+REG_SZ\s*(.*)$/im.exec(run.stdout)?.[1]?.trim();
  return { exists: true, value: value === undefined || value === "(value not set)" ? null : value };
}
function writeHostKey(state) {
  if (!state.exists) return spawnSync("reg", ["delete", HOST_KEY, "/f"]).status === 0;
  if (state.value === null) return spawnSync("reg", ["delete", HOST_KEY, "/ve", "/f"]).status === 0;
  return spawnSync("reg", ["add", HOST_KEY, "/ve", "/t", "REG_SZ", "/d", state.value, "/f"]).status === 0;
}
const registeredBefore = readHostKey();
console.log(`Edge's host registration before: ${registeredBefore.exists ? registeredBefore.value ?? "(no value)" : "none"}`);

let server;
let edge;
let edgeExited;
let restored = false;
try {
  // ---- The file server and its streams.
  const manifestPath = join(work, "files.json");
  server = spawn(process.execPath, [join(here, "file-server.mjs"), manifestPath], { stdio: "ignore" });
  if (!(await waitUntil(() => existsSync(manifestPath), 60_000, 200))) throw new Error("the file server did not start");
  const served = JSON.parse(readFileSync(manifestPath, "utf8"));
  if (!served.page || served.streams.length === 0) throw new Error("the file server made no streams");
  const stream = (path) => served.streams.find((item) => item.path === path);
  const master = stream("hls-ts/master.m3u8");
  const fmp4 = stream("hls-fmp4/index.m3u8");
  const dash = stream("dash/manifest.mpd");
  const locked = stream("locked/index.m3u8");
  const live = stream("live/index.m3u8");
  console.log(`Serving the page at ${served.page}`);

  // ---- A temporary registration that only the development extension may use.
  const hostManifest = join(work, `${HOST_NAME}.json`);
  writeFileSync(
    hostManifest,
    JSON.stringify(
      {
        name: HOST_NAME,
        description: "Sluice browser helper (end-to-end check)",
        path: hostExe,
        type: "stdio",
        allowed_origins: [`chrome-extension://${extensionId}/`],
      },
      null,
      2,
    ),
  );
  if (!writeHostKey({ exists: true, value: hostManifest })) throw new Error("could not register the host for Edge");

  // ---- Edge, with a throwaway profile and no background traffic of its own.
  edge = spawn(
    edgeExe,
    [
      `--user-data-dir=${profile}`,
      `--remote-debugging-port=${PORT}`,
      "--no-first-run",
      "--no-default-browser-check",
      "--disable-background-networking",
      "--disable-component-update",
      "--disable-sync",
      "--disable-default-apps",
      // A window that other windows cover, or a locked screen, would make the page hidden,
      // and a hidden page neither loads nor plays its clip. Automation turns that off.
      "--disable-features=CalculateNativeWinOcclusion",
      "--disable-backgrounding-occluded-windows",
      `--load-extension=${dist}`,
      "about:blank",
    ],
    { env, stdio: "ignore" },
  );
  edgeExited = new Promise((done) => edge.on("exit", done));

  const targets = async () => {
    try {
      return await (await fetch(`http://127.0.0.1:${PORT}/json/list`)).json();
    } catch {
      return [];
    }
  };
  const target = (match, ms = 15_000) => waitUntil(async () => (await targets()).find(match), ms);
  function connect(found) {
    const socket = new WebSocket(found.webSocketDebuggerUrl);
    const pending = new Map();
    let last = 0;
    let closed = false;
    socket.onmessage = (event) => {
      const message = JSON.parse(event.data);
      if (pending.has(message.id)) {
        pending.get(message.id)(message);
        pending.delete(message.id);
      }
    };
    // A target that closes (a popup loses focus when anything else takes it) or stops
    // answering ends its calls with an error, so a wait runs out instead of hanging, and the
    // clean-up in `finally` still runs.
    socket.onclose = () => {
      closed = true;
      for (const done of pending.values()) done({ error: { message: "the target closed" } });
      pending.clear();
    };
    const ready = new Promise((done, broken) => {
      socket.onopen = done;
      socket.onerror = broken;
    });
    const call = async (method, params = {}) => {
      await ready;
      if (closed) return { error: { message: "the target closed" } };
      last += 1;
      const id = last;
      socket.send(JSON.stringify({ id, method, params }));
      return new Promise((done) => {
        const timer = setTimeout(() => {
          pending.delete(id);
          done({ error: { message: `${method} got no answer within 15 s` } });
        }, 15_000);
        pending.set(id, (message) => {
          clearTimeout(timer);
          done(message);
        });
      });
    };
    const evaluate = async (expression) =>
      (await call("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true })).result?.result?.value;
    return { call, evaluate, close: () => socket.close(), closed: () => closed };
  }

  const workerTarget = await target(
    (item) => item.type === "service_worker" && item.url === `chrome-extension://${extensionId}/background.js`,
  );
  check("Edge loaded the unpacked extension", workerTarget !== undefined, workerTarget?.url);
  if (!workerTarget) throw new Error("no extension service worker");
  const worker = connect(workerTarget);
  await waitUntil(async () => (await worker.evaluate("typeof chrome")) === "object", 10_000);
  const hasAccess = () => worker.evaluate(`chrome.permissions.contains({ origins: ["http://*/*", "https://*/*"] })`);

  // The popup, opened as the toolbar button opens it, and read as the user sees it.
  async function openPopup() {
    // The popup opens in the focused window, as the toolbar button would open it.
    const opened = await worker.evaluate(`(async () => {
      const [shown] = await chrome.windows.getAll({ windowTypes: ["normal"] });
      if (shown) await chrome.windows.update(shown.id, { focused: true });
      return chrome.action.openPopup(shown ? { windowId: shown.id } : undefined).then(() => "opened", (error) => String(error));
    })()`);
    const found = await target((item) => item.url === popupUrl, 10_000);
    if (!found) console.log(`the popup did not open: ${opened}`);
    return found ? connect(found) : undefined;
  }
  async function closePopup(popup) {
    popup.call("Runtime.evaluate", { expression: "setTimeout(() => window.close(), 0)" });
    await waitUntil(async () => !(await targets()).some((item) => item.url === popupUrl), 5_000);
    popup.close();
  }
  const readPopup = (popup) =>
    popup.evaluate(`(() => {
      const shown = (id) => { const element = document.getElementById(id); return element && !element.hidden ? element.textContent : null; };
      const text = (row, selector) => row.querySelector(selector)?.textContent ?? null;
      return {
        access: shown("access-text"),
        notice: shown("notice"),
        noticeTone: document.getElementById("notice")?.dataset.tone ?? "",
        rows: [...document.querySelectorAll("#list > li.row")].map((row) => ({
          url: row.querySelector(".label")?.title ?? "",
          label: text(row, ".label"),
          details: text(row, ".details"),
          problem: text(row, ".problem"),
          download: row.querySelector("button.download")?.textContent ?? null,
          result: text(row, ".result"),
          resultTone: row.querySelector(".result")?.dataset.tone ?? null,
        })),
      };
    })()`);
  // A real click: DevTools sends it as the user's own mouse, so it counts as a user gesture.
  async function click(popup, selector) {
    const at = await popup.evaluate(`(() => {
      const element = document.querySelector(${JSON.stringify(selector)});
      if (!element) return null;
      element.scrollIntoView({ block: "center" });
      const box = element.getBoundingClientRect();
      return { x: box.x + box.width / 2, y: box.y + box.height / 2 };
    })()`);
    if (!at) return false;
    for (const type of ["mousePressed", "mouseReleased"]) {
      await popup.call("Input.dispatchMouseEvent", { type, x: at.x, y: at.y, button: "left", clickCount: 1 });
    }
    return true;
  }
  const downloadButton = (url) => `#list button.download[data-url=${JSON.stringify(url)}]`;
  // The result the popup shows for `url`, or why it shows none.
  async function resultOf(popup, url, ms) {
    const shown = await waitUntil(async () => {
      if (popup.closed()) return { closed: true };
      const row = (await readPopup(popup))?.rows.find((item) => item.url === url);
      return row?.resultTone === "ok" || row?.resultTone === "error" ? row : null;
    }, ms);
    const why = shown?.closed
      ? "the popup closed before it showed the result"
      : (shown?.result ?? "no result");
    return { ok: shown?.resultTone === "ok", why };
  }
  async function screenshot(popup, name) {
    if (!evidence) return;
    const shot = await popup.call("Page.captureScreenshot", { format: "png" });
    if (typeof shot.result?.data !== "string") return;
    mkdirSync(evidence, { recursive: true });
    writeFileSync(join(evidence, name), Buffer.from(shot.result.data, "base64"));
    console.log(`saved ${join(evidence, name)}`);
  }

  // ---- 1. Access to sites, granted from the popup.
  check("the extension starts without access to sites", (await hasAccess()) === false);
  let popup = await openPopup();
  check("the toolbar popup opens", popup !== undefined);
  if (!popup) throw new Error("no popup");
  const asking = await waitUntil(async () => (await readPopup(popup))?.access, 5_000);
  check("the popup asks for access to all sites", typeof asking === "string" && asking.includes("needs access to all sites"), asking);
  await click(popup, "#access-button");
  // Edge's own dialog: pressed through UI Automation, and once more if the first press came
  // while the dialog still ignored input.
  const pressAllow = () =>
    spawnSync(
      "powershell",
      ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", join(here, "press-button.ps1"), "-ProcessId", String(edge.pid), "-Name", "Allow"],
      { encoding: "utf8" },
    );
  let pressed = pressAllow();
  let granted = await waitUntil(hasAccess, 5_000);
  if (!granted && pressed.status === 0) {
    const again = pressAllow();
    if (again.status === 0) pressed = again;
    granted = await waitUntil(hasAccess, 5_000);
  }
  check("Edge asked, and its Allow was pressed", pressed.status === 0, pressed.stdout.trim());
  check("the extension now has access to sites", granted);
  if (!granted) throw new Error("no access to sites, so nothing can be listed");
  if ((await targets()).some((item) => item.url === popupUrl)) await closePopup(popup);

  // ---- 2. The page plays its clip and loads its streams.
  const pageTarget = await target((item) => item.type === "page" && !item.url.startsWith("chrome-extension://"));
  const page = connect(pageTarget);
  await page.call("Page.navigate", { url: served.page });
  const playing = await waitUntil(
    () => page.evaluate(`(() => { const clip = document.getElementById("clip"); return Boolean(clip && !clip.paused && clip.currentTime > 0.5); })()`),
    15_000,
  );
  // What the clip was doing, so that a failure says why.
  const clipState = await page.evaluate(
    `(() => { const clip = document.getElementById("clip"); return clip ? JSON.stringify({ paused: clip.paused, ended: clip.ended, time: clip.currentTime, ready: clip.readyState, network: clip.networkState, error: clip.error && clip.error.code, page: document.visibilityState, focus: document.hasFocus() }) : "no clip element"; })()`,
  );
  check("the page plays its clip", playing, clipState);
  const tabId = await worker.evaluate(
    `chrome.tabs.query({ url: ${JSON.stringify(`${served.page}*`)} }).then((tabs) => tabs[0]?.id)`,
  );
  const listed = await waitUntil(async () => {
    const entries = await worker.evaluate(`chrome.storage.session.get("media:${tabId}").then((stored) => stored["media:${tabId}"] ?? [])`);
    return Array.isArray(entries) && entries.length >= 5 ? entries : null;
  }, 15_000);
  const listedUrls = (listed ?? []).map((entry) => entry.url).sort();
  const wanted = [master, fmp4, dash, locked, live].map((item) => item.url).sort();
  check(
    "the extension listed the page's five streams and nothing else (the clip is under 1 MiB)",
    JSON.stringify(listedUrls) === JSON.stringify(wanted),
    listedUrls.join(", "),
  );
  const badge = await worker.evaluate(`chrome.action.getBadgeText({ tabId: ${tabId} })`);
  check("the toolbar badge counts them", badge === "5", `badge "${badge}"`);

  // ---- 3. The popup with Sluice closed (D3), and Download starting Sluice.
  popup = await openPopup();
  if (!popup) throw new Error("no popup");
  const down = await waitUntil(async () => {
    const view = await readPopup(popup);
    // The notice says the probe is on its way first, then what came of it.
    const settled = view?.notice && (view.noticeTone === "error" || view.notice.includes("not running"));
    return settled && view.rows.length === 5 ? view : null;
  }, 15_000);
  check("with Sluice closed the popup says so", down?.notice === "Sluice is not running, so details are missing. Download starts it.", down?.notice);
  check(
    "with Sluice closed the list stays flat, and every stream can be downloaded",
    down?.rows.every((row) => row.download !== null && row.details === null && row.problem === null),
    JSON.stringify(down?.rows.map((row) => row.label)),
  );
  await screenshot(popup, "t17-popup-sluice-closed.png");
  const focus = watchFocus(8_000);
  await focus.ready;
  focus.mark();
  await click(popup, downloadButton(master.url));
  const added = await resultOf(popup, master.url, 45_000);
  const focusTrail = await focus.done;
  console.log(`INFO which process had the focus after Download, which started Sluice: ${focusTrail}`);
  check(
    "Download on the HLS master started Sluice, which took it",
    added.ok,
    added.ok ? added.why : `${added.why}; the focus after Download: ${focusTrail}`,
  );
  await closePopup(popup);

  // ---- 4. The popup again, now with Sluice's details.
  popup = await openPopup();
  if (!popup) throw new Error("no popup");
  const detailed = await waitUntil(async () => {
    const view = await readPopup(popup);
    const rows = view?.rows ?? [];
    return rows.length === 5 && rows.every((row) => row.details !== null || row.problem !== null) ? view : null;
  }, 20_000);
  const row = (item) => detailed?.rows.find((shown) => shown.url === item.url);
  for (const [item, name] of [
    [master, "the HLS master"],
    [dash, "the DASH manifest"],
  ]) {
    const shown = row(item);
    check(`${name} shows its quality and length, with Download`, shown?.details?.includes("180p") && shown.details.includes("0:08") && shown.download !== null, shown?.details);
  }
  check("the fragmented MP4 playlist shows its length, with Download", row(fmp4)?.details?.includes("0:08") && row(fmp4)?.download !== null, row(fmp4)?.details);
  for (const [item, name] of [
    [locked, "the protected stream"],
    [live, "the live stream"],
  ]) {
    const shown = row(item);
    check(`${name} says why it is refused and has no Download`, shown?.problem && shown.download === null, shown?.problem);
  }
  await screenshot(popup, "t17-popup-details.png");
  await click(popup, downloadButton(dash.url));
  const second = await resultOf(popup, dash.url, 30_000);
  check("Download on the DASH manifest was taken", second.ok, second.why);

  // Accessibility (Step 12): the pressed button keeps the keyboard, and pressing it again sends
  // nothing, which would add the stream twice.
  const kept = await popup.evaluate(`(() => {
    const focused = document.activeElement;
    return { tag: focused?.tagName ?? null, url: focused?.dataset?.url ?? null, inert: focused?.getAttribute?.("aria-disabled") ?? null };
  })()`);
  check(
    "after Download the keyboard stays on the pressed button, which says it is unavailable",
    kept?.url === dash.url && kept.inert === "true",
    JSON.stringify(kept),
  );
  await click(popup, downloadButton(dash.url));
  const again = (await readPopup(popup))?.rows.find((item) => item.url === dash.url);
  check("pressing it again sends nothing", again?.resultTone === "ok" && again.result === "Added to Sluice.", again?.result);

  // A redraw keeps the keyboard on a stream's playlist summary too. The background rewrites the
  // tab's list whenever the page loads more; the check writes a variant the same way.
  const addVariant = (name) => {
    const entry = {
      url: new URL(name, master.url).href,
      kind: "hls",
      seen_at: Date.now(),
      master: master.url,
      info: { media: "video", quality: "360p", duration_ms: 8_000 },
    };
    return worker.evaluate(`(async () => {
      const key = "media:${tabId}";
      const list = (await chrome.storage.session.get(key))[key] ?? [];
      await chrome.storage.session.set({ [key]: [...list, ${JSON.stringify(entry)}] });
      return true;
    })()`);
  };
  const summary = JSON.stringify(`#list details[data-url=${JSON.stringify(master.url)}] summary`);
  await addVariant("a11y-variant-1.m3u8");
  const focusedSummary = await waitUntil(
    () => popup.evaluate(`(() => {
      const shown = document.querySelector(${summary});
      shown?.focus();
      return shown !== null && document.activeElement === shown;
    })()`),
    5_000,
  );
  await addVariant("a11y-variant-2.m3u8");
  const stayed = await waitUntil(
    () => popup.evaluate(`(() => {
      const shown = document.querySelector(${summary});
      return shown?.textContent.endsWith("2") ? { here: document.activeElement === shown, focused: document.activeElement?.tagName ?? null } : null;
    })()`),
    5_000,
  );
  check(
    "a redraw keeps the keyboard on a stream's playlist summary",
    focusedSummary === true && stayed?.here === true,
    JSON.stringify({ focusedSummary, stayed }),
  );
  await closePopup(popup);

  // ---- 5. The two files: picture and sound of the stream's length, and their mark.
  const outputs = await waitUntil(() => {
    if (!existsSync(downloads)) return null;
    const names = readdirSync(downloads);
    const done = names.filter((name) => name.endsWith(".mp4") && existsSync(join(downloads, name)) && statSync(join(downloads, name)).isFile());
    return done.length === 2 && !names.some((name) => name.endsWith(".sluice-media")) ? done : null;
  }, 120_000);
  const present = () => (existsSync(downloads) ? readdirSync(downloads) : []);
  check("two files arrived in the download folder, named by the page's title", outputs?.every((name) => name.startsWith(PAGE_TITLE)), (outputs ?? present()).join(", "));
  const hosts = new Set();
  for (const name of outputs ?? []) {
    const path = join(downloads, name);
    const probe = JSON.parse(
      spawnSync("ffprobe", ["-v", "error", "-show_entries", "stream=codec_type:format=duration", "-of", "json", path], { encoding: "utf8" }).stdout || "{}",
    );
    const kinds = (probe.streams ?? []).map((item) => item.codec_type);
    const seconds = Number(probe.format?.duration);
    check(`${name} holds picture and sound of 8 s`, kinds.includes("video") && kinds.includes("audio") && Math.abs(seconds - 8) <= 0.5, `${kinds.join(", ")}; ${seconds} s`);
    let mark = "";
    try {
      mark = readFileSync(`${path}:Zone.Identifier`, "utf8");
    } catch {
      // No mark: the check below fails.
    }
    const host = /^HostUrl=(.*)$/m.exec(mark)?.[1]?.trim();
    hosts.add(host);
    check(
      `${name} carries the Mark of the Web with its manifest's address and the page's origin`,
      /^ZoneId=3$/m.test(mark) && [master.url, dash.url].includes(host) && /^ReferrerUrl=http:\/\/127\.0\.0\.1:\d+\/$/m.test(mark),
      mark.replace(/\r?\n/g, " | "),
    );
  }
  check("one file comes from each manifest", hosts.size === 2 && hosts.has(master.url) && hosts.has(dash.url));

  // ---- Leftovers and the user's own folder.
  const extra = present().filter((name) => !(outputs ?? []).includes(name));
  check("the download folder holds those files and nothing else", extra.length === 0, extra.join(", "));
  const arrived = listOurs(userDownloads).filter((name) => !alreadyThere.includes(name));
  check(`your Downloads folder got none of the check's files (${userDownloads})`, arrived.length === 0, arrived.join(", "));
  const stats = await (await fetch(`${served.base}/stats`)).json();
  for (const item of [locked, live]) {
    const folder = item.path.slice(0, item.path.lastIndexOf("/") + 1);
    const asked = Object.keys(stats.streams).filter((path) => path.startsWith(folder) && path !== item.path);
    check(`nothing past ${item.path} was asked for`, asked.length === 0, asked.join(", "));
  }

  // ---- Quit Sluice, then close Edge.
  const quit = spawnSync(appExe, ["--quit"], { env, timeout: 20_000 });
  check("sluice.exe --quit closes the app Edge's host started", quit.status === 0, `exit ${quit.status}`);
  const gone = await waitUntil(
    () => !/sluice\.exe/i.test(spawnSync("tasklist", ["/FI", "IMAGENAME eq sluice.exe", "/NH"], { encoding: "utf8" }).stdout),
    15_000,
  );
  check("the app has exited", gone);
} catch (error) {
  check("the end-to-end run completed", false, String(error?.stack ?? error));
} finally {
  if (edge && edge.exitCode === null) {
    try {
      const version = await (await fetch(`http://127.0.0.1:${PORT}/json/version`)).json();
      const browser = new WebSocket(version.webSocketDebuggerUrl);
      await new Promise((done, broken) => {
        browser.onopen = done;
        browser.onerror = broken;
      });
      browser.send(JSON.stringify({ id: 1, method: "Browser.close" }));
    } catch {
      edge.kill();
    }
    const closed = await Promise.race([edgeExited, sleep(15_000).then(() => "timeout")]);
    if (closed === "timeout") edge.kill();
  }
  if (server && server.exitCode === null) server.kill();
  restored = writeHostKey(registeredBefore);
  const after = readHostKey();
  check(
    "Edge's native-host registration is back as it was",
    restored && after.exists === registeredBefore.exists && after.value === registeredBefore.value,
    after.exists ? after.value ?? "(no value)" : "none",
  );
}

// ---- The logs hold no address or name.
const logs = join(data, "logs");
const leaks = existsSync(logs)
  ? readdirSync(logs).flatMap((name) =>
      readFileSync(join(logs, name), "utf8")
        .split(/\r?\n/)
        .filter((line) => /127\.0\.0\.1:|\/streams\/|Sluice live check|manifest\.mpd|\.m3u8/.test(line)),
    )
  : [];
check("the logs hold no address or file name", existsSync(logs) && leaks.length === 0, leaks.slice(0, 3).join(" | "));

const failed = checks.filter((item) => !item.ok).length;
console.log(`${checks.length - failed}/${checks.length} checks passed`);
if (failed === 0) {
  await sleep(1_000);
  rmSync(work, { recursive: true, force: true, maxRetries: 10, retryDelay: 500 });
} else {
  console.log(`work folder kept: ${work}`);
}
process.exit(failed === 0 ? 0 : 1);
