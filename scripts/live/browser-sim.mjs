// Plays the browser for a live check: starts sluice-host.exe the way Chrome does (origin as
// the first argument), then speaks native messaging (4-byte little-endian length + JSON).
// Usage: node browser-sim.mjs <host.exe> <app.exe>   (SLUICE_PIPE / SLUICE_DATA_DIR inherited)
// Normally run by run.ps1, which sets a throwaway data folder and pipe name first.

import { spawn, spawnSync } from "node:child_process";

const [hostExe, appExe] = process.argv.slice(2);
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
    body: { url: "https://example.org/files/live-check.zip", referrer: "https://example.org/downloads", source: "context_menu" },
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

  send({ v: 1, id: 5, type: "offer", body: { url: "ftp://example.org/x.zip", source: "context_menu" } });
  const refused = await next();
  check("a bad address is refused with unsupported_scheme", refused.re === 5 && refused.type === "error" && refused.body?.code === "unsupported_scheme");

  // A page link that hides U+202E (right-to-left override) in the file name (audit V1).
  send({ v: 1, id: 6, type: "offer", body: { url: "https://example.org/files/invoice%E2%80%AEfdp.exe", source: "context_menu" } });
  const spoof = await next();
  check(
    "a link hiding a right-to-left override is accepted (its name is checked in the window)",
    spoof.re === 6 && spoof.type === "offer_result" && spoof.body?.decision === "accepted",
    `download_id ${spoof.body?.download_id}`,
  );

  const quit = spawnSync(appExe, ["--quit"], { timeout: 20_000 });
  check("a second launch with --quit exits cleanly", quit.status === 0, `exit ${quit.status}`);
  const closed = await next(30_000);
  check("the host reports the app closed", closed.type === "app_state" && closed.body?.app_running === false);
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
