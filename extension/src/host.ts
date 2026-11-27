// The link to the native-messaging host: one port, numbered requests matched to replies,
// events passed on, and a reconnect with back-off after the host goes away. Browser APIs
// come in through `HostLinkOptions`, so this file runs under `node --test` unchanged.

import { Kind, PROTOCOL_VERSION, isEnvelope, toErrorBody } from "./protocol.ts";
import type { Envelope, ErrorBody } from "./protocol.ts";

/** The part of `runtime.Port` the link uses. */
export interface PortLike {
  postMessage(message: unknown): void;
  disconnect(): void;
  onMessage: { addListener(listener: (message: unknown) => void): void };
  onDisconnect: { addListener(listener: () => void): void };
}

export interface Timers {
  set(callback: () => void, delayMs: number): unknown;
  clear(handle: unknown): void;
}

export interface HostLinkOptions {
  /** Opens a native-messaging port (`runtime.connectNative`). */
  connect(): PortLike;
  /** Why the browser closed the port (`runtime.lastError`), read inside onDisconnect. */
  lastError(): string | undefined;
  /** Runs after every new connection, before anything else is sent; used to say hello. */
  onConnect?(): void;
  /** Messages that are not replies, such as `app_state`. */
  onEvent?(event: Envelope): void;
  /** Longer than the host's 10-second wait for a freshly started app. */
  timeoutMs?: number;
  /** Delays before successive reconnect attempts; the last one repeats. */
  retryDelaysMs?: readonly number[];
  timers?: Timers;
}

/** A request that failed: an `error` reply, a lost connection or no answer in time. */
export class HostError extends Error {
  readonly body: ErrorBody;

  constructor(body: ErrorBody) {
    super(body.message);
    this.name = "HostError";
    this.body = body;
  }
}

interface Pending {
  resolve(body: unknown): void;
  reject(error: HostError): void;
  timer: unknown;
}

const DEFAULT_TIMEOUT_MS = 15_000;
const DEFAULT_RETRY_DELAYS_MS = [1_000, 5_000, 30_000, 60_000, 300_000] as const;
const MAX_ID = 0x7fff_ffff;

const realTimers: Timers = {
  set: (callback, delayMs) => setTimeout(callback, delayMs),
  clear: (handle) => clearTimeout(handle as ReturnType<typeof setTimeout>),
};

export class HostLink {
  #options: HostLinkOptions;
  #timers: Timers;
  #port: PortLike | undefined;
  #pending = new Map<number, Pending>();
  #lastId = 0;
  #failures = 0;
  #retryTimer: unknown;

  constructor(options: HostLinkOptions) {
    this.#options = options;
    this.#timers = options.timers ?? realTimers;
  }

  get connected(): boolean {
    return this.#port !== undefined;
  }

  /** Opens the port if needed; failures surface through the next request. */
  connect(): void {
    try {
      this.#ensure();
    } catch {
      this.#scheduleReconnect();
    }
  }

  /** Sends a request and resolves with the reply's body (`{}` when it has none). */
  request<T>(type: string, body?: unknown): Promise<T> {
    let port: PortLike;
    try {
      port = this.#ensure();
    } catch (error) {
      return Promise.reject(error);
    }
    const id = this.#nextId();
    const envelope: Envelope = body === undefined ? { v: PROTOCOL_VERSION, id, type } : { v: PROTOCOL_VERSION, id, type, body };
    return new Promise<T>((resolve, reject) => {
      const timer = this.#timers.set(() => {
        this.#pending.delete(id);
        reject(unavailable("Sluice did not answer in time"));
      }, this.#options.timeoutMs ?? DEFAULT_TIMEOUT_MS);
      this.#pending.set(id, { resolve: (reply) => resolve(reply as T), reject, timer });
      try {
        port.postMessage(envelope);
      } catch (error) {
        this.#settle(id)?.reject(unavailable(describe(error)));
      }
    });
  }

  /** Closes the port and fails every open request. */
  close(): void {
    if (this.#retryTimer !== undefined) {
      this.#timers.clear(this.#retryTimer);
      this.#retryTimer = undefined;
    }
    const port = this.#port;
    this.#port = undefined;
    port?.disconnect();
    this.#failAll("the connection to Sluice was closed");
  }

  #ensure(): PortLike {
    if (this.#port !== undefined) return this.#port;
    let port: PortLike;
    try {
      port = this.#options.connect();
    } catch (error) {
      throw unavailable(describe(error));
    }
    this.#port = port;
    port.onMessage.addListener((message) => this.#receive(message));
    port.onDisconnect.addListener(() => this.#lost(port));
    this.#options.onConnect?.();
    return port;
  }

  #receive(message: unknown): void {
    if (!isEnvelope(message)) return;
    // Any well-formed message proves the host runs: start the back-off over.
    this.#failures = 0;
    if (message.re === undefined) {
      this.#options.onEvent?.(message);
      return;
    }
    const pending = this.#settle(message.re);
    if (pending === undefined) return;
    if (message.type === Kind.error) {
      pending.reject(new HostError(toErrorBody(message.body)));
    } else {
      pending.resolve(message.body ?? {});
    }
  }

  #lost(port: PortLike): void {
    if (this.#port !== port) return;
    this.#port = undefined;
    this.#failAll(this.#options.lastError() ?? "the Sluice helper closed the connection");
    this.#scheduleReconnect();
  }

  #scheduleReconnect(): void {
    if (this.#retryTimer !== undefined) return;
    const delays = this.#options.retryDelaysMs ?? DEFAULT_RETRY_DELAYS_MS;
    const delay = delays[Math.min(this.#failures, delays.length - 1)] ?? DEFAULT_RETRY_DELAYS_MS[0];
    this.#failures += 1;
    this.#retryTimer = this.#timers.set(() => {
      this.#retryTimer = undefined;
      this.connect();
    }, delay);
  }

  #settle(id: number): Pending | undefined {
    const pending = this.#pending.get(id);
    if (pending === undefined) return undefined;
    this.#pending.delete(id);
    this.#timers.clear(pending.timer);
    return pending;
  }

  #failAll(reason: string): void {
    for (const id of [...this.#pending.keys()]) {
      this.#settle(id)?.reject(unavailable(reason));
    }
  }

  /** 1, 2, 3, ... and never 0, which the host uses for its own requests. */
  #nextId(): number {
    this.#lastId = this.#lastId >= MAX_ID ? 1 : this.#lastId + 1;
    return this.#lastId;
  }
}

function unavailable(message: string): HostError {
  return new HostError({ code: "app_unavailable", message });
}

function describe(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}
