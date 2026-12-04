// Browser protocol version 1 (API design, surface B), mirroring `sluice_protocol::browser`
// field for field. JSON names are snake_case on every side (plan DP13).

export const PROTOCOL_VERSION = 1;

/** Name of the native-messaging host in the browser's registry. */
export const HOST_NAME = "local.sluice.host";

export const Kind = {
  error: "error",
  hello: "hello",
  welcome: "welcome",
  offer: "offer",
  offerResult: "offer_result",
  ping: "ping",
  pong: "pong",
  appState: "app_state",
  captureSettings: "capture_settings",
  probeMedia: "probe_media",
  mediaInfo: "media_info",
} as const;

export type ErrorCode =
  | "invalid_request"
  | "unsupported_scheme"
  | "too_large"
  | "version_mismatch"
  | "unknown_type"
  | "not_found"
  | "conflict"
  | "capture_disabled"
  | "private_window"
  | "busy"
  | "app_unavailable"
  | "io"
  | "database"
  | "internal"
  | "network"
  | "http_status"
  | "disk_full"
  | "checksum_mismatch"
  | "blocked"
  | "protected"
  | "live_stream"
  | "unsupported_stream"
  | "ffmpeg_missing";

export interface ErrorBody {
  code: ErrorCode;
  message: string;
  field?: string;
}

/** Request: `id`. Reply: `re`. Event: neither. */
export interface Envelope {
  v: number;
  id?: number;
  re?: number;
  type: string;
  body?: unknown;
}

export type BrowserKind = "chrome" | "edge" | "firefox" | "other";

export interface Hello {
  extension_version: string;
  browser: BrowserKind;
  user_agent?: string;
}

export interface CaptureSettings {
  enabled: boolean;
  extensions: string[];
  min_bytes: number;
  private_windows: boolean;
  start_app: boolean;
}

export interface Welcome {
  app_version?: string;
  app_running: boolean;
  capture?: CaptureSettings;
}

/** How a stream is described; a file has no stream kind. */
export type StreamKind = "hls" | "dash";

/** What a stream holds once its tracks are chosen. */
export type StreamMedia = "video" | "audio";

/** `popup`: Download pressed in the toolbar popup; the app treats it like `context_menu`. */
export type OfferSource = "context_menu" | "download" | "popup";

export interface Offer {
  url: string;
  final_url?: string;
  referrer?: string;
  file_name?: string;
  mime?: string;
  total_bytes?: number;
  tab_url?: string;
  private_window?: boolean;
  source: OfferSource;
  browser_download_id?: number;
  /** The host starts the app for this offer only when true (default true). */
  start_app?: boolean;
  /** `Cookie` header (capture flow); the app keeps it in memory only. */
  cookies?: string;
  /** Absent: a file. */
  stream?: StreamKind;
  /** The tab's title, which names a stream (at most 1,024 bytes; the app drops a longer one). */
  title?: string;
}

/** Most manifests one `probe_media` may ask about. */
export const MAX_PROBE_ITEMS = 20;

/** Longest `Offer.title` in UTF-8 bytes; the app drops a longer one. */
export const MAX_TITLE_BYTES = 1024;

/** Request `probe_media`: what would a download of each manifest get? Nothing is downloaded. */
export interface ProbeMedia {
  items: ProbeItem[];
}

export interface ProbeItem {
  url: string;
  stream: StreamKind;
  referrer?: string;
}

/** Reply `media_info`: one item per request item, in the same order. */
export interface MediaInfo {
  items: MediaItemInfo[];
}

export interface MediaItemInfo {
  media?: StreamMedia;
  /** Quality label, such as `1080p` or `128 kb/s`. */
  quality?: string;
  duration_ms?: number;
  /** Index, in the request, of a listed master that lists this playlist. */
  part_of?: number;
  /** The refusal a download would meet, or why the item could not be read. */
  problem?: ErrorBody;
}

export interface OfferResult {
  decision: "accepted" | "declined";
  download_id?: number;
  reason?: ErrorBody;
}

export interface AppState {
  app_running: boolean;
}

const ERROR_CODES: ReadonlySet<string> = new Set<ErrorCode>([
  "invalid_request",
  "unsupported_scheme",
  "too_large",
  "version_mismatch",
  "unknown_type",
  "not_found",
  "conflict",
  "capture_disabled",
  "private_window",
  "busy",
  "app_unavailable",
  "io",
  "database",
  "internal",
  "network",
  "http_status",
  "disk_full",
  "checksum_mismatch",
  "blocked",
  "protected",
  "live_stream",
  "unsupported_stream",
  "ffmpeg_missing",
]);

export function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/** Shape check for anything that arrives from the host. */
export function isEnvelope(value: unknown): value is Envelope {
  if (!isRecord(value)) return false;
  const { v, id, re, type } = value;
  return (
    typeof v === "number" &&
    typeof type === "string" &&
    (id === undefined || Number.isInteger(id)) &&
    (re === undefined || Number.isInteger(re))
  );
}

/** An error body from the app, or `internal` when the shape is wrong. */
export function toErrorBody(value: unknown): ErrorBody {
  if (isRecord(value) && typeof value.code === "string" && ERROR_CODES.has(value.code)) {
    const body: ErrorBody = {
      code: value.code as ErrorCode,
      message: typeof value.message === "string" ? value.message : "",
    };
    if (typeof value.field === "string") body.field = value.field;
    return body;
  }
  return { code: "internal", message: "malformed error from the Sluice app" };
}

/** Which browser this is, from its user-agent string (Edge also says "Chrome"). */
export function browserFromUserAgent(userAgent: string): BrowserKind {
  if (/\bEdg\//.test(userAgent)) return "edge";
  if (/\bFirefox\//.test(userAgent)) return "firefox";
  if (/\bChrome\//.test(userAgent)) return "chrome";
  return "other";
}
