// Live check of the Sluice window through WebView2's DevTools endpoint (the app is started
// with WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=<port>, test only).
// Reads what Leptos rendered, adds a download through the form, reads the list back, and
// waits until every download of the live check is complete, and every test stream offered by
// browser-sim.mjs is complete or refused as the file server's manifest expects.
// Usage: node ui-check.mjs <port> <manifest.json> [window.png]
// (the file server's manifest; with a third argument, a capture of the window once every
// download is complete is saved there)
// Normally run by run.ps1, after browser-sim.mjs has offered the "browser" files.

import { readFileSync, writeFileSync } from "node:fs";

const [port = "9333", manifestPath, screenshotPath] = process.argv.slice(2);
const manifest = JSON.parse(readFileSync(manifestPath, "utf8"));
const expectedNames = manifest.files.filter((file) => file.via === "browser").map((file) => file.saved_as);
const formFile = manifest.files.find((file) => file.via === "window");
/** Long enough for every file at the server's capped rate, with room for a slow machine. */
const completionMs = 60_000 + (manifest.files.reduce((sum, file) => sum + file.size, 0) / manifest.rate_bps) * 4_000;
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const checks = [];
function check(name, ok, detail = "") {
  checks.push({ name, ok });
  console.log(`${ok ? "PASS" : "FAIL"} ${name}${detail ? ` (${detail})` : ""}`);
}

async function findPage() {
  for (let attempt = 0; attempt < 60; attempt += 1) {
    try {
      const response = await fetch(`http://127.0.0.1:${port}/json/list`);
      // The window opens on about:blank, then loads the interface in the same target.
      const page = (await response.json()).find((target) => target.type === "page" && target.url !== "about:blank");
      if (page) return page;
    } catch {
      // The window is still starting.
    }
    await sleep(500);
  }
  throw new Error("no WebView2 page appeared");
}

const page = await findPage();
console.log(`page: ${page.title} ${page.url}`);
const socket = new WebSocket(page.webSocketDebuggerUrl);
await new Promise((resolve, reject) => {
  socket.onopen = resolve;
  socket.onerror = reject;
});
let lastId = 0;
const pending = new Map();
const problems = [];
socket.onmessage = (event) => {
  const message = JSON.parse(event.data);
  if (message.id !== undefined && pending.has(message.id)) {
    pending.get(message.id)(message);
    pending.delete(message.id);
  } else if (message.method === "Runtime.exceptionThrown") {
    problems.push(message.params.exceptionDetails?.exception?.description ?? message.params.exceptionDetails?.text);
  } else if (message.method === "Log.entryAdded" && message.params.entry.level === "error") {
    problems.push(message.params.entry.text);
  }
};
function cdp(method, params = {}) {
  lastId += 1;
  const id = lastId;
  socket.send(JSON.stringify({ id, method, params }));
  return new Promise((resolve) => pending.set(id, resolve));
}
async function evaluate(expression) {
  const reply = await cdp("Runtime.evaluate", { expression, returnByValue: true, awaitPromise: true });
  return reply.result?.result?.value;
}
async function waitForText(fragment, timeoutMs = 15_000) {
  const until = Date.now() + timeoutMs;
  let text = "";
  while (Date.now() < until) {
    text = (await evaluate("document.body.innerText")) ?? "";
    if (text.includes(fragment)) return text;
    await sleep(250);
  }
  return text;
}

await cdp("Runtime.enable");
await cdp("Log.enable");
const text = await waitForText(expectedNames[0]);
check("Leptos rendered the interface", text.includes("Address to download") && text.includes("Downloads"));
const title = await evaluate("document.title");
check("the window title is Sluice", title === "Sluice", title);
for (const name of expectedNames) {
  check(`the list shows ${name}, offered earlier by the browser`, text.includes(name));
}
check("no right-to-left override reaches the page", !text.includes("‮"));
check("the status line reports the app version", /Sluice \d+\.\d+\.\d+/.test(text));

await evaluate(`(() => {
  const input = document.getElementById("add-url");
  input.value = ${JSON.stringify(formFile.url)};
  input.dispatchEvent(new Event("input", { bubbles: true }));
  document.querySelector("form.add-form").requestSubmit();
  return true;
})()`);
const added = await waitForText(formFile.saved_as);
check("adding through the form lists the new download", added.includes(formFile.saved_as));

await evaluate(`(() => {
  const input = document.getElementById("add-url");
  input.value = "ftp://127.0.0.1/x.zip";
  input.dispatchEvent(new Event("input", { bubbles: true }));
  document.querySelector("form.add-form").requestSubmit();
  return true;
})()`);
const refused = await waitForText("Only http and https addresses can be downloaded.");
check("a bad address shows the engine's error next to the field", refused.includes("Only http and https addresses can be downloaded."));
const invalid = await evaluate(`document.getElementById("add-url").getAttribute("aria-invalid")`);
check("the field is marked aria-invalid", invalid === "true", `aria-invalid=${invalid}`);

// The rows as shown: name, status (`data-status`), and the reason a failed row shows under its status.
async function rows() {
  const shown = await evaluate(`Array.from(document.querySelectorAll(".download-table tbody tr")).map((row) => ({
    name: (row.querySelector(".cell-name")?.innerText ?? "").trim(),
    status: row.dataset.status ?? "",
    detail: row.querySelector(".cell-status .row-detail")?.textContent ?? "",
  }))`);
  return Array.isArray(shown) ? shown : [];
}
async function waitForRow(name, wanted, timeoutMs = 15_000) {
  const until = Date.now() + timeoutMs;
  let row = (await rows()).find((item) => item.name === name);
  while (!wanted(row) && Date.now() < until) {
    await sleep(100);
    row = (await rows()).find((item) => item.name === name);
  }
  return row;
}

// AC-04, AC-06: the window's commands through its own IPC, called the way the interface calls
// them (`window.__TAURI__.core.invoke(command, { req })`), each read back from the window.
async function invoke(command, req) {
  const args = req === undefined ? "{}" : `{ req: ${JSON.stringify(req)} }`;
  return evaluate(`window.__TAURI__.core.invoke(${JSON.stringify(command)}, ${args})
    .then((value) => ({ ok: true, value }), (error) => ({ ok: false, error }))`);
}
const said = (reply, field) => (reply?.ok ? String(reply.value?.[field]) : JSON.stringify(reply?.error));
const listed = await invoke("list_downloads", { statuses: [], limit: 100 });
const formRow = listed?.ok ? listed.value.items.find((item) => item.file_name === formFile.saved_as) : undefined;
check(
  "list_downloads answers through the IPC and holds the form's download",
  formRow !== undefined,
  listed?.ok ? `${listed.value.items.length} rows` : JSON.stringify(listed?.error),
);
if (formRow) {
  const paused = await invoke("pause_download", { id: formRow.id });
  check("pause_download pauses it", paused?.ok && paused.value.status === "paused", said(paused, "status"));
  const shownPaused = await waitForRow(formFile.saved_as, (row) => row?.status === "paused");
  check("the window shows it paused", shownPaused?.status === "paused", shownPaused?.status);
  const started = await invoke("start_download", { id: formRow.id });
  check("start_download starts it again", started?.ok && started.value.status === "active", said(started, "status"));
  const shownActive = await waitForRow(formFile.saved_as, (row) => row?.status !== "paused");
  check("the window shows it running again", shownActive?.status === "active" || shownActive?.status === "completed", shownActive?.status);
}
const unknown = await invoke("start_download", { id: 2147483647 });
check("start_download of an unknown id is refused with not_found", unknown?.ok === false && unknown.error?.code === "not_found", JSON.stringify(unknown?.error ?? unknown?.value));

const settingsBefore = await invoke("get_settings");
const connections = settingsBefore?.value?.max_connections === 4 ? 6 : 4;
const updated = await invoke("update_settings", { max_connections: connections });
const reread = await invoke("get_settings");
check(
  "update_settings saves a change that get_settings reads back",
  updated?.ok && updated.value.max_connections === connections && reread?.value?.max_connections === connections,
  `asked ${connections}, read ${said(reread, "max_connections")}`,
);
if (settingsBefore?.ok) await invoke("update_settings", { max_connections: settingsBefore.value.max_connections });

const extra = await invoke("add_download", { url: `${manifest.base}/files/remove-check.zip`, start: "paused" });
check("add_download stores a paused download", extra?.ok && extra.value.status === "paused", said(extra, "status"));
if (extra?.ok) {
  const shownExtra = await waitForRow(extra.value.file_name, (row) => row !== undefined);
  check(`the window lists ${extra.value.file_name}`, shownExtra !== undefined);
  const removed = await invoke("remove_download", { id: extra.value.id, delete_file: true });
  check("remove_download removes it", removed?.ok === true, removed?.ok ? "" : JSON.stringify(removed?.error));
  const gone = await waitForRow(extra.value.file_name, (row) => row === undefined);
  check(`the window no longer lists ${extra.value.file_name}`, gone === undefined);
}

// The command-line file comes later, from run.ps1.
const everyName = manifest.files.filter((file) => file.via !== "command line").map((file) => file.saved_as);
const statusesSeen = new Map(everyName.map((name) => [name, []]));
const settled = (row) => row.status === "completed" || row.status === "failed";
const until = Date.now() + completionMs;
let shown = [];
while (Date.now() < until) {
  shown = await rows();
  for (const row of shown) {
    const seen = statusesSeen.get(row.name);
    if (seen && seen.at(-1) !== row.status) seen.push(row.status);
  }
  if (everyName.every((name) => shown.some((row) => row.name === name && settled(row)))) break;
  await sleep(250);
}
for (const name of everyName) {
  const row = shown.find((item) => item.name === name);
  const detail = row ? `${statusesSeen.get(name).join(" → ")}${row.detail ? `: ${row.detail}` : ""}` : "not listed";
  check(`the window shows ${name} as complete`, row?.status === "completed", detail);
}
check(
  `the window showed ${formFile.saved_as} downloading before it was complete`,
  statusesSeen.get(formFile.saved_as).includes("active"),
  statusesSeen.get(formFile.saved_as).join(" → "),
);

// Media capture (plan T16): the streams browser-sim.mjs offered, read through the IPC by address.
// A row's name cell also holds its kind, so the IPC tells the rows apart, not the cell's text.
const streams = manifest.streams ?? [];
if (streams.length > 0) {
  let streamRows = [];
  while (Date.now() < until) {
    const listing = await invoke("list_downloads", { statuses: [], limit: 100 });
    const items = listing?.ok ? listing.value.items : [];
    streamRows = streams.map((stream) => items.find((item) => item.url === stream.url));
    if (streamRows.every((row) => row && (row.status === "completed" || row.status === "failed"))) break;
    await sleep(250);
  }
  streams.forEach((stream, index) => {
    const row = streamRows[index];
    const said = row ? `${row.status}, ${row.file_name}${row.error ? `, ${row.error.code}: ${row.error.message}` : ""}` : "not listed";
    if (stream.expect === "completed") {
      check(
        `${stream.path} is complete as ${stream.saved_as}, a ${stream.offer.stream ?? "dash"} stream${stream.quality ? ` at ${stream.quality}` : ""}`,
        row?.status === "completed" &&
          row.file_name === stream.saved_as &&
          row.stream?.kind === (stream.offer.stream ?? "dash") &&
          (row.stream?.quality ?? null) === stream.quality,
        said,
      );
    } else {
      check(`${stream.path} failed with ${stream.expect}`, row?.status === "failed" && row.error?.code === stream.expect && row.file_name === stream.saved_as, said);
    }
  });
  const shownStreams = await rows();
  const completed = streams.find((stream) => stream.expect === "completed");
  const shownRow = shownStreams.find((row) => row.name.startsWith(completed.saved_as));
  check(`the window shows ${completed.saved_as} as a video stream`, shownRow?.name === `${completed.saved_as} Video stream` && shownRow?.status === "completed", shownRow?.name);
  const locked = streams.find((stream) => stream.expect === "protected");
  const lockedRow = shownStreams.find((row) => row.name.startsWith(locked.saved_as));
  check(
    `the window says why ${locked.saved_as} failed`,
    lockedRow?.status === "failed" && lockedRow.detail === "This stream is protected, so Sluice will not download it.",
    lockedRow?.detail,
  );
} else {
  console.log("SKIP the stream rows: the file server made no streams (FFmpeg is not on PATH)");
}

check("no script errors or CSP violations in the page", problems.length === 0, problems.join(" | "));
if (screenshotPath) {
  const shot = await cdp("Page.captureScreenshot", { format: "png" });
  const saved = typeof shot.result?.data === "string";
  if (saved) writeFileSync(screenshotPath, Buffer.from(shot.result.data, "base64"));
  check("the window was captured", saved, saved ? screenshotPath : JSON.stringify(shot.error ?? {}));
}
socket.close();

const failed = checks.filter((item) => !item.ok).length;
console.log(`${checks.length - failed}/${checks.length} checks passed`);
process.exit(failed === 0 ? 0 : 1);
