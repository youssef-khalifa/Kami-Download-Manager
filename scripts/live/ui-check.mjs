// Live check of the Sluice window through WebView2's DevTools endpoint (the app is started
// with WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=<port>, test only).
// Reads what Leptos rendered, adds a download through the form, and reads the list back.
// Usage: node ui-check.mjs <port> <names already in the list, comma-separated>
// Normally run by run.ps1, after browser-sim.mjs has offered those downloads.

const [port = "9333", expectedList = "live-check.zip"] = process.argv.slice(2);
const expectedNames = expectedList.split(",");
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
      const page = (await response.json()).find((target) => target.type === "page");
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
check("the window title is Sluice", page.title === "Sluice", page.title);

const text = await waitForText(expectedNames[0]);
check("Leptos rendered the interface", text.includes("Address to download") && text.includes("Downloads"));
for (const name of expectedNames) {
  check(`the list shows ${name}, offered earlier by the browser`, text.includes(name));
}
check("no right-to-left override reaches the page", !text.includes("‮"));
check("the status line reports the app version", /Sluice \d+\.\d+\.\d+/.test(text));

await evaluate(`(() => {
  const input = document.getElementById("add-url");
  input.value = "https://example.org/files/ui-check.zip";
  input.dispatchEvent(new Event("input", { bubbles: true }));
  document.querySelector("form.add-form").requestSubmit();
  return true;
})()`);
const added = await waitForText("ui-check.zip");
check("adding through the form lists the new download", added.includes("ui-check.zip"));

await evaluate(`(() => {
  const input = document.getElementById("add-url");
  input.value = "ftp://example.org/x.zip";
  input.dispatchEvent(new Event("input", { bubbles: true }));
  document.querySelector("form.add-form").requestSubmit();
  return true;
})()`);
const refused = await waitForText("Only http and https addresses can be downloaded.");
check("a bad address shows the engine's error next to the field", refused.includes("Only http and https addresses can be downloaded."));
const invalid = await evaluate(`document.getElementById("add-url").getAttribute("aria-invalid")`);
check("the field is marked aria-invalid", invalid === "true", `aria-invalid=${invalid}`);

check("no script errors or CSP violations in the page", problems.length === 0, problems.join(" | "));
socket.close();

const failed = checks.filter((item) => !item.ok).length;
console.log(`${checks.length - failed}/${checks.length} checks passed`);
process.exit(failed === 0 ? 0 : 1);
