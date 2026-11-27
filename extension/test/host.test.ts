import assert from "node:assert/strict";
import { test } from "node:test";

import { HostError, HostLink } from "../src/host.ts";
import type { PortLike, Timers } from "../src/host.ts";
import type { Envelope } from "../src/protocol.ts";

/** A port the test drives by hand. */
class FakePort implements PortLike {
  sent: Envelope[] = [];
  disconnected = false;
  #onMessage: ((message: unknown) => void)[] = [];
  #onDisconnect: (() => void)[] = [];

  onMessage = { addListener: (listener: (message: unknown) => void) => void this.#onMessage.push(listener) };
  onDisconnect = { addListener: (listener: () => void) => void this.#onDisconnect.push(listener) };

  postMessage(message: unknown): void {
    this.sent.push(message as Envelope);
  }

  disconnect(): void {
    this.disconnected = true;
  }

  deliver(message: unknown): void {
    for (const listener of this.#onMessage) listener(message);
  }

  drop(): void {
    for (const listener of this.#onDisconnect) listener();
  }
}

/** Timers that fire only when the test says so. */
class FakeTimers implements Timers {
  #next = 1;
  pending = new Map<number, { callback: () => void; delayMs: number }>();

  set(callback: () => void, delayMs: number): unknown {
    const handle = this.#next++;
    this.pending.set(handle, { callback, delayMs });
    return handle;
  }

  clear(handle: unknown): void {
    this.pending.delete(handle as number);
  }

  fire(delayMs: number): void {
    for (const [handle, timer] of [...this.pending]) {
      if (timer.delayMs === delayMs) {
        this.pending.delete(handle);
        timer.callback();
      }
    }
  }
}

function setup(options: { lastError?: string } = {}) {
  const ports: FakePort[] = [];
  const events: Envelope[] = [];
  const timers = new FakeTimers();
  let connects = 0;
  const link = new HostLink({
    connect: () => {
      const port = new FakePort();
      ports.push(port);
      return port;
    },
    lastError: () => options.lastError,
    onConnect: () => {
      connects += 1;
    },
    onEvent: (event) => events.push(event),
    timeoutMs: 15_000,
    retryDelaysMs: [1_000, 5_000],
    timers,
  });
  return { link, ports, events, timers, connects: () => connects };
}

test("replies resolve their request by id, and ids start at 1", async () => {
  const { link, ports } = setup();
  const pong = link.request("ping");
  const port = ports[0]!;
  assert.deepEqual(port.sent, [{ v: 1, id: 1, type: "ping" }]);
  port.deliver({ v: 1, re: 1, type: "pong" });
  assert.deepEqual(await pong, {});

  const welcome = link.request("hello", { extension_version: "0.1.0", browser: "chrome" });
  port.deliver({ v: 1, re: 2, type: "welcome", body: { app_running: true } });
  assert.deepEqual(await welcome, { app_running: true });
});

test("an error reply rejects with the app's error body", async () => {
  const { link, ports } = setup();
  const offer = link.request("offer", { url: "ftp://example.org/a", source: "context_menu" });
  ports[0]!.deliver({ v: 1, re: 1, type: "error", body: { code: "unsupported_scheme", message: "http only", field: "url" } });
  await assert.rejects(offer, (error: unknown) => {
    assert.ok(error instanceof HostError);
    assert.deepEqual(error.body, { code: "unsupported_scheme", message: "http only", field: "url" });
    return true;
  });
});

test("events go to onEvent and stray replies are ignored", () => {
  const { link, ports, events } = setup();
  link.connect();
  ports[0]!.deliver({ v: 1, type: "app_state", body: { app_running: false } });
  ports[0]!.deliver({ v: 1, re: 99, type: "pong" });
  ports[0]!.deliver("not an envelope");
  assert.deepEqual(events, [{ v: 1, type: "app_state", body: { app_running: false } }]);
});

test("a lost host fails open requests, then reconnects with back-off", async () => {
  const { link, ports, timers, connects } = setup({ lastError: "Specified native messaging host not found." });
  const pending = link.request("ping");
  assert.equal(connects(), 1);
  ports[0]!.drop();
  await assert.rejects(pending, (error: unknown) => {
    assert.ok(error instanceof HostError);
    assert.equal(error.body.code, "app_unavailable");
    assert.match(error.body.message, /not found/);
    return true;
  });
  assert.equal(link.connected, false);

  timers.fire(1_000);
  assert.equal(ports.length, 2, "first retry after 1 s");
  assert.equal(connects(), 2, "hello again on every new connection");
  ports[1]!.drop();
  timers.fire(1_000);
  assert.equal(ports.length, 2, "the second retry waits longer");
  timers.fire(5_000);
  assert.equal(ports.length, 3);
});

test("a request with no answer times out", async () => {
  const { link, timers } = setup();
  const pending = link.request("ping");
  timers.fire(15_000);
  await assert.rejects(pending, (error: unknown) => error instanceof HostError && error.body.code === "app_unavailable");
});

test("close disconnects and fails what is open", async () => {
  const { link, ports } = setup();
  const pending = link.request("ping");
  link.close();
  assert.ok(ports[0]!.disconnected);
  await assert.rejects(pending, HostError);
});
