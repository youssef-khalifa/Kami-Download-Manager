// Installer check (deployment flow, windows-installer): the NSIS installer, installed silently
// into a throwaway folder, works the way a user's install does, and its uninstaller leaves
// nothing of Sluice behind. Nothing leaves the machine: the file comes from 127.0.0.1.
//
// What it does:
//   1. installs with `/S /D=<throwaway folder>` and reads back the files, the host manifests and
//      the three browsers' registry keys;
//   2. starts a real Edge with a throwaway profile and the installed extension. From the
//      extension's service worker it talks to the host through `connectNative`, which goes
//      registry key -> installed manifest (relative path) -> installed host. It then offers a
//      file, which makes the host start the installed app, and the app downloads it;
//   3. quits the app, closes Edge and uninstalls with `/S`, then checks what is left.
//
// Sluice's own registry keys and shortcuts are put back as they were. Sluice's data, download
// folder and pipe point at the throwaway folder (environment variables that Edge passes on to
// the host and the host to the app). The work folder is deleted when every check passed and
// kept otherwise.
//
// Usage: node scripts/live/installer-check.mjs [installer.exe]
// Default installer: the newest target/release/bundle/nsis/*-setup.exe.
// Needs: Edge. Sluice must not be running, and must not be installed for this user.

import { spawn, spawnSync } from "node:child_process";
import { createHash, randomBytes } from "node:crypto";
import { existsSync, mkdirSync, readdirSync, readFileSync, realpathSync, rmSync, statSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const repo = resolve(here, "..", "..");
const PORT = 9336;
const HOST_NAME = "local.sluice.host";
const FILE_NAME = "installer-check.bin";
const checks = [];
const sleep = (ms) => new Promise((done) => setTimeout(done, ms));

function check(name, ok, detail = "") {
  checks.push({ name, ok: Boolean(ok) });
  console.log(`${ok ? "PASS" : "FAIL"} ${name}${detail ? ` (${detail})` : ""}`);
}
function fail(message) {
  console.log(`CANNOT RUN ${message}`);
  process.exit(2);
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

// ---- What must be there first.
const nsis = join(repo, "target", "release", "bundle", "nsis");
const installer =
  process.argv[2] ??
  (existsSync(nsis)
    ? readdirSync(nsis)
        .filter((name) => name.endsWith("-setup.exe"))
        .map((name) => join(nsis, name))
        .sort((a, b) => statSync(b).mtimeMs - statSync(a).mtimeMs)[0]
    : undefined);
if (!installer || !existsSync(installer)) fail("no installer: run scripts\\build-installer.ps1 first");
const edgeExe = [
  join(process.env["ProgramFiles(x86)"] ?? "", "Microsoft", "Edge", "Application", "msedge.exe"),
  join(process.env.ProgramFiles ?? "", "Microsoft", "Edge", "Application", "msedge.exe"),
].find((path) => existsSync(path));
if (!edgeExe) fail("Microsoft Edge is not installed");
const running = spawnSync("tasklist", ["/FI", "IMAGENAME eq sluice.exe", "/NH"], { encoding: "utf8" }).stdout;
if (/sluice\.exe/i.test(running)) fail("Sluice is running: quit it first");

// Sluice's own registry keys and shortcuts, which an install and an uninstall touch.
const HKCU = "HKCU\\Software";
const hostKeys = {
  chrome: `${HKCU}\\Google\\Chrome\\NativeMessagingHosts\\${HOST_NAME}`,
  edge: `${HKCU}\\Microsoft\\Edge\\NativeMessagingHosts\\${HOST_NAME}`,
  firefox: `${HKCU}\\Mozilla\\NativeMessagingHosts\\${HOST_NAME}`,
};
const uninstallKey = `${HKCU}\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Sluice`;
const publisherKey = `${HKCU}\\Sluice`;
const desktop =
  spawnSync("powershell", ["-NoProfile", "-Command", "[Environment]::GetFolderPath('Desktop')"], { encoding: "utf8" }).stdout.trim() ||
  join(process.env.USERPROFILE ?? "", "Desktop");
const shortcuts = [
  join(desktop, "Sluice.lnk"),
  join(process.env.APPDATA ?? "", "Microsoft", "Windows", "Start Menu", "Programs", "Sluice.lnk"),
];
const dataHome = join(process.env.LOCALAPPDATA ?? "", "Sluice");

function readKey(key) {
  const run = spawnSync("reg", ["query", key, "/ve"], { encoding: "utf8" });
  if (run.status !== 0) return { exists: false, value: null };
  const value = /\(Default\)\s+REG_SZ\s*(.*)$/im.exec(run.stdout)?.[1]?.trim();
  return { exists: true, value: value === undefined || value === "(value not set)" ? null : value };
}
const keyExists = (key) => spawnSync("reg", ["query", key]).status === 0;
const deleteKey = (key) => !keyExists(key) || spawnSync("reg", ["delete", key, "/f"]).status === 0;

if (keyExists(uninstallKey) || shortcuts.some((path) => existsSync(path))) {
  fail("Sluice is installed for this user: uninstall it first, the check would disturb it");
}

// The development extension's id comes from the public key in its manifest.
const extensionManifest = JSON.parse(readFileSync(join(repo, "extension", "manifest.json"), "utf8"));
const extensionId = [...createHash("sha256").update(Buffer.from(extensionManifest.key, "base64")).digest().subarray(0, 16)]
  .map((byte) => String.fromCharCode(97 + (byte >> 4), 97 + (byte & 15)))
  .join("");
const geckoId = extensionManifest.browser_specific_settings.gecko.id;

// ---- Throwaway folders and names. NSIS takes `/D=` last and unquoted, spaces and all. The
// folder is written in its long form: the uninstaller removes a shortcut only when its target
// matches the install folder as written, and a shortcut holds the long form.
const suffix = randomBytes(4).toString("hex");
const work = join(realpathSync.native(tmpdir()), `sluice-installer-${suffix}`);
const installDir = join(work, "install");
const data = join(work, "data");
const downloads = join(work, "downloads");
const profile = join(work, "edge-profile");
mkdirSync(data, { recursive: true });
const env = {
  ...process.env,
  SLUICE_DATA_DIR: data,
  SLUICE_DOWNLOAD_DIR: downloads,
  SLUICE_PIPE: `\\\\.\\pipe\\sluice-installer-${suffix}`,
};
console.log(`Installer: ${installer}`);
console.log(`Work folder: ${work}`);

// Each host key is exported, so that it can be put back exactly; one that did not exist is
// deleted at the end.
const hostKeysBefore = {};
for (const [browser, key] of Object.entries(hostKeys)) {
  const state = readKey(key);
  const saved = join(work, `${browser}.reg`);
  if (state.exists && spawnSync("reg", ["export", key, saved, "/y"]).status !== 0) fail(`could not save ${key}`);
  hostKeysBefore[browser] = { ...state, saved };
  console.log(`${browser} host registration before: ${state.exists ? state.value ?? "(no value)" : "none"}`);
}
const publisherBefore = keyExists(publisherKey);
const dataHomeBefore = existsSync(dataHome);

// ---- The file to download: 256 KiB that differ per run.
const body = randomBytes(256 * 1024);
const sha256 = createHash("sha256").update(body).digest("hex");
const server = createServer((request, response) => {
  if (request.url !== `/${FILE_NAME}`) {
    response.writeHead(404).end();
    return;
  }
  response.writeHead(200, {
    "Content-Type": "application/octet-stream",
    "Content-Length": String(body.length),
    "Content-Disposition": `attachment; filename="${FILE_NAME}"`,
  });
  response.end(body);
});
await new Promise((done) => server.listen(0, "127.0.0.1", done));
const fileUrl = `http://127.0.0.1:${server.address().port}/${FILE_NAME}`;

const installed = (name) => join(installDir, name);
const processesIn = (folder) => {
  const script = `Get-CimInstance Win32_Process -Filter "Name='sluice.exe' or Name='sluice-host.exe'" | Where-Object { $_.ExecutablePath -and $_.ExecutablePath.StartsWith('${folder.replace(/'/g, "''")}', [StringComparison]::OrdinalIgnoreCase) } | ForEach-Object { $_.Name }`;
  return spawnSync("powershell", ["-NoProfile", "-Command", script], { encoding: "utf8" })
    .stdout.split(/\r?\n/)
    .map((line) => line.trim())
    .filter(Boolean);
};

let edge;
let edgeExited;
let uninstalled = false;
try {
  // ---- 1. Install.
  const install = spawnSync(installer, ["/S", `/D=${installDir}`], { windowsVerbatimArguments: true, timeout: 180_000 });
  check("the installer ran silently and succeeded", install.status === 0, `exit ${install.status}`);
  const files = [
    "sluice.exe",
    "sluice-host.exe",
    "uninstall.exe",
    "sluice-host.chromium.json",
    "sluice-host.firefox.json",
    join("extension", "manifest.json"),
    join("extension", "background.js"),
    join("extension", "popup.html"),
  ];
  const missing = files.filter((name) => !existsSync(installed(name)));
  check("the app, the host, the host manifests and the extension are installed", missing.length === 0, missing.join(", "));

  const readJson = (name) => {
    try {
      return JSON.parse(readFileSync(installed(name), "utf8"));
    } catch {
      return undefined;
    }
  };
  const chromium = readJson("sluice-host.chromium.json");
  check(
    "the Chromium host manifest names the host next to it and only Sluice's extension",
    chromium?.name === HOST_NAME &&
      chromium.type === "stdio" &&
      chromium.path === "sluice-host.exe" &&
      JSON.stringify(chromium.allowed_origins) === JSON.stringify([`chrome-extension://${extensionId}/`]),
    JSON.stringify(chromium),
  );
  const firefox = readJson("sluice-host.firefox.json");
  check(
    "the Firefox host manifest names the host next to it and only Sluice's add-on",
    firefox?.name === HOST_NAME &&
      firefox.type === "stdio" &&
      firefox.path === "sluice-host.exe" &&
      JSON.stringify(firefox.allowed_extensions) === JSON.stringify([geckoId]),
    JSON.stringify(firefox),
  );
  const shipped = readJson(join("extension", "manifest.json"));
  check("the installed extension has the repository's key, so its id matches", shipped?.key === extensionManifest.key);

  const wanted = {
    chrome: installed("sluice-host.chromium.json"),
    edge: installed("sluice-host.chromium.json"),
    firefox: installed("sluice-host.firefox.json"),
  };
  for (const [browser, key] of Object.entries(hostKeys)) {
    const now = readKey(key);
    check(`${browser} is pointed at the installed manifest`, now.value?.toLowerCase() === wanted[browser].toLowerCase(), now.value ?? "none");
  }
  check("Windows lists Sluice under installed apps", keyExists(uninstallKey));

  // ---- 2. Edge, the installed extension, the installed host and the installed app.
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
      `--load-extension=${installed("extension")}`,
      "about:blank",
    ],
    { env, stdio: "ignore" },
  );
  edgeExited = new Promise((done) => edge.on("exit", done));
  const worker = await waitUntil(async () => {
    try {
      const list = await (await fetch(`http://127.0.0.1:${PORT}/json/list`)).json();
      return list.find((item) => item.type === "service_worker" && item.url.startsWith(`chrome-extension://${extensionId}/`));
    } catch {
      return undefined;
    }
  }, 20_000);
  if (!worker) throw new Error("the installed extension's service worker did not start");
  const socket = new WebSocket(worker.webSocketDebuggerUrl);
  await new Promise((done, broken) => {
    socket.onopen = done;
    socket.onerror = broken;
  });
  // Each call has its own id and time limit: the first calls to a worker that is still
  // starting can go unanswered, as in browser-e2e.mjs, so readiness is polled first.
  const pending = new Map();
  let last = 0;
  socket.onmessage = (event) => {
    const message = JSON.parse(event.data);
    pending.get(message.id)?.(message);
    pending.delete(message.id);
  };
  const evaluate = (expression, ms = 60_000) =>
    new Promise((done) => {
      last += 1;
      const id = last;
      const timer = setTimeout(() => {
        pending.delete(id);
        done({ error: `no answer within ${ms / 1000} s` });
      }, ms);
      pending.set(id, (message) => {
        clearTimeout(timer);
        done(message.result?.result?.value ?? { error: JSON.stringify(message.result?.exceptionDetails ?? message.error) });
      });
      socket.send(JSON.stringify({ id, method: "Runtime.evaluate", params: { expression, awaitPromise: true, returnByValue: true } }));
    });
  const ready = await waitUntil(async () => (await evaluate("typeof chrome.runtime.connectNative", 5_000)) === "function", 30_000);
  check("the installed extension's service worker answers, with native messaging", ready);
  // A port of its own, as the extension opens one: hello, then an offer of the file.
  const talk = await evaluate(`(async () => {
    const port = chrome.runtime.connectNative(${JSON.stringify(HOST_NAME)});
    const replies = [];
    let closed = null;
    // A reply, or null once the port closed: Edge closes it when it cannot start the host.
    const answer = (id) => new Promise((done) => {
      const look = () => {
        const found = replies.find((reply) => reply.re === id);
        if (found || closed !== null) return done(found ?? null);
        setTimeout(look, 50);
      };
      look();
    });
    port.onMessage.addListener((message) => replies.push(message));
    port.onDisconnect.addListener(() => { closed = chrome.runtime.lastError?.message ?? "closed"; });
    const within = (promise, ms) => Promise.race([promise, new Promise((done) => setTimeout(() => done(null), ms))]);
    port.postMessage({ v: 1, id: 1, type: "hello", body: { extension_version: ${JSON.stringify(extensionManifest.version)}, browser: "edge" } });
    const welcome = await within(answer(1), 15000);
    let result = null;
    if (welcome !== null) {
      port.postMessage({ v: 1, id: 2, type: "offer", body: { url: ${JSON.stringify(fileUrl)}, source: "context_menu" } });
      result = await within(answer(2), 30000);
    }
    if (closed === null) port.disconnect();
    return { welcome, result, closed };
  })()`);
  check("Edge reached the installed host through the registry and the installed manifest", talk?.welcome?.type === "welcome", JSON.stringify(talk));
  check("the host started the app, which took the offer", talk?.result?.type === "offer_result" && talk.result.body?.decision === "accepted", JSON.stringify(talk?.result));
  check("the app that runs is the installed one", processesIn(installDir).includes("sluice.exe"), processesIn(installDir).join(", ") || "none");

  const saved = join(downloads, FILE_NAME);
  const arrived = await waitUntil(() => existsSync(saved) && statSync(saved).size === body.length, 60_000);
  let digest = "";
  try {
    digest = createHash("sha256").update(readFileSync(saved)).digest("hex");
  } catch {
    // Not there: the check below fails.
  }
  check("the file arrived whole", arrived && digest === sha256, digest || "missing");
  let mark = "";
  try {
    mark = readFileSync(`${saved}:Zone.Identifier`, "utf8");
  } catch {
    // No mark: the check below fails.
  }
  check("Windows marked it as from the Internet", /ZoneId=3/.test(mark), mark.replace(/\r?\n/g, " | ").trim());
  socket.close();

  // ---- 3. Quit, close Edge, uninstall.
  spawnSync(installed("sluice.exe"), ["--quit"], { env, timeout: 30_000 });
  const appGone = await waitUntil(() => !processesIn(installDir).includes("sluice.exe"), 20_000);
  check("the installed app quit", appGone);
  await closeEdge();
  const hostGone = await waitUntil(() => processesIn(installDir).length === 0, 20_000);
  check("nothing runs from the install folder", hostGone, processesIn(installDir).join(", "));

  // The uninstaller copies itself to %TEMP% and returns at once, so wait for it to finish.
  spawnSync(installed("uninstall.exe"), ["/S"], { timeout: 60_000 });
  uninstalled = await waitUntil(() => !existsSync(installed("uninstall.exe")) && !keyExists(uninstallKey), 60_000, 500);
  check("the uninstaller ran", uninstalled);
  const left = existsSync(installDir) ? readdirSync(installDir, { recursive: true }) : [];
  check("the uninstaller removed every installed file", left.length === 0, left.join(", "));
  for (const [browser, key] of Object.entries(hostKeys)) {
    check(`the uninstaller removed ${browser}'s registration`, !readKey(key).exists);
  }
  check("the uninstaller removed the shortcuts", shortcuts.every((path) => !existsSync(path)), shortcuts.filter(existsSync).join(", "));
  // The template keeps the install location unless "delete app data" was ticked (known).
  console.log(`INFO the install location key is ${keyExists(publisherKey) ? "left, as the template does" : "gone"}`);
  check("the app wrote nothing to %LOCALAPPDATA%\\Sluice", existsSync(dataHome) === dataHomeBefore);
} catch (error) {
  check("the installer check completed", false, String(error?.stack ?? error));
} finally {
  await closeEdge();
  server.close();
  // A failed run may still have the install: remove it the way a user would.
  if (!uninstalled && existsSync(installed("uninstall.exe"))) {
    spawnSync(installed("uninstall.exe"), ["/S"], { timeout: 60_000 });
    await waitUntil(() => !existsSync(installed("uninstall.exe")) && !keyExists(uninstallKey), 60_000, 500);
  }
  // Put Sluice's own keys back as they were.
  for (const [browser, key] of Object.entries(hostKeys)) {
    const before = hostKeysBefore[browser];
    if (before.exists) spawnSync("reg", ["import", before.saved]);
    else deleteKey(key);
    const after = readKey(key);
    check(
      `${browser}'s host registration is back as it was`,
      after.exists === before.exists && after.value === before.value,
      after.exists ? after.value ?? "(no value)" : "none",
    );
  }
  // A failed run's shortcuts point into the work folder: remove those, and only those.
  const target = (path) =>
    spawnSync("powershell", ["-NoProfile", "-Command", `(New-Object -ComObject WScript.Shell).CreateShortcut('${path.replace(/'/g, "''")}').TargetPath`], {
      encoding: "utf8",
    }).stdout.trim();
  for (const path of shortcuts) {
    if (existsSync(path) && target(path).toLowerCase().startsWith(work.toLowerCase())) rmSync(path, { force: true });
  }
  check("the shortcuts are back as they were (none)", shortcuts.every((path) => !existsSync(path)), shortcuts.filter(existsSync).join(", "));
  if (!publisherBefore) deleteKey(publisherKey);
  check("the install location key is back as it was", keyExists(publisherKey) === publisherBefore);
  check("Windows no longer lists Sluice", !keyExists(uninstallKey));
}

async function closeEdge() {
  if (!edge || edge.exitCode !== null) return;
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

const failed = checks.filter((item) => !item.ok).length;
console.log(`${checks.length - failed}/${checks.length} checks passed`);
if (failed === 0) {
  await sleep(1_000);
  rmSync(work, { recursive: true, force: true, maxRetries: 10, retryDelay: 500 });
} else {
  console.log(`work folder kept: ${work}`);
}
process.exit(failed === 0 ? 0 : 1);
