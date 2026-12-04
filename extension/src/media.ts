// Media a tab fetched (media capture C2 and C3; API design H). Pure: what a response is, the
// tab's list, how it folds, and what the badge shows. background.ts feeds it from webRequest
// and keeps each tab's list in storage.session. No browser API in this file.

import { fileExtension, isHttpUrl } from "./capture.ts";
import { MAX_PROBE_ITEMS, MAX_TITLE_BYTES, isRecord, toErrorBody } from "./protocol.ts";
import type { ErrorBody, MediaItemInfo, Offer, ProbeItem, ProbeMedia, StreamKind, StreamMedia } from "./protocol.ts";

/** The host access media detection needs, which the popup asks for (C2). */
export const MEDIA_ORIGINS: readonly string[] = ["http://*/*", "https://*/*"];

/** Entries kept per tab; the oldest goes first. */
export const MAX_ENTRIES = 50;
/** Smaller files of a known size are interface sounds and beacons, not media. */
export const MIN_VIDEO_BYTES = 1024 * 1024;
export const MIN_AUDIO_BYTES = 256 * 1024;

export const COUNT_COLOUR = "#1d4ed8";
export const PROBLEM_COLOUR = "#b42318";
/** `storage.session` key of the last failed offer's `ErrorBody`, until an offer is accepted. */
export const PROBLEM_KEY = "media:problem";

const HLS_TYPES: ReadonlySet<string> = new Set([
  "application/vnd.apple.mpegurl",
  "application/x-mpegurl",
  "audio/mpegurl",
  "audio/x-mpegurl",
]);
const DASH_TYPE = "application/dash+xml";
const SEGMENT_TYPES: ReadonlySet<string> = new Set(["video/mp2t", "video/iso.segment"]);
const SEGMENT_EXTENSIONS: ReadonlySet<string> = new Set(["ts", "m4s", "cmfv", "cmfa"]);
/** A player that streams fetches its pieces with scripts, so files come only from these. */
const FILE_REQUESTS: ReadonlySet<string> = new Set(["media", "object"]);

/** One listed address, as `media:<tabId>` stores it. */
export interface MediaEntry {
  /** Without its `#fragment`. */
  url: string;
  kind: "file" | StreamKind;
  /** Files: from the type. */
  media?: StreamMedia;
  /** Content-Type without parameters. */
  mime?: string;
  /** Files: Content-Length, or the total of a 206 from byte 0. */
  size?: number;
  referrer?: string;
  /** Unix milliseconds. */
  seen_at: number;
  /** Streams: the last probe answer. */
  info?: MediaItemInfo;
  /** A variant: the address of the listed master that lists it, from the last probe. */
  master?: string;
}

export interface Header {
  name: string;
  value?: string | undefined;
}

/** What `webRequest.onResponseStarted` says about a response, and the tab's address. */
export interface ResponseFacts {
  url: string;
  /** The request type: `main_frame`, `media`, `xmlhttprequest` and so on. */
  type: string;
  statusCode: number;
  responseHeaders?: Header[] | undefined;
  /** Firefox: the document that made the request. */
  documentUrl?: string | undefined;
  /** Chrome and Edge: that document's origin, or "null". */
  initiator?: string | undefined;
  /** The tab's address, when the caller knows it. */
  tabUrl?: string | undefined;
  /** Unix milliseconds, with a fraction. */
  timeStamp: number;
}

/** The entry a response makes, or `undefined` when it is not media (C3). */
export function classify(facts: ResponseFacts): MediaEntry | undefined {
  const url = withoutFragment(facts.url);
  if (!isHttpUrl(url)) return undefined;
  const mime = mediaType(header(facts.responseHeaders, "content-type"));
  const extension = fileExtension(url);
  const stream = streamKind(mime, extension);
  const found = stream === undefined ? fileEntry(facts, url, mime, extension) : streamEntry(facts, url, mime, stream);
  if (found === undefined) return undefined;
  const referrer = referrerOf(facts);
  if (referrer !== undefined) found.referrer = referrer;
  return found;
}

/** The type wins over the path: a manifest's address need not end in `.m3u8` or `.mpd`. */
function streamKind(mime: string | undefined, extension: string | undefined): StreamKind | undefined {
  if (mime !== undefined && HLS_TYPES.has(mime)) return "hls";
  if (mime === DASH_TYPE) return "dash";
  if (extension === "m3u8") return "hls";
  if (extension === "mpd") return "dash";
  return undefined;
}

/** Any request type may fetch a manifest; it counts once it was served. */
function streamEntry(
  facts: ResponseFacts,
  url: string,
  mime: string | undefined,
  kind: StreamKind,
): MediaEntry | undefined {
  const served = (facts.statusCode >= 200 && facts.statusCode < 300) || facts.statusCode === 304;
  if (!served) return undefined;
  const found: MediaEntry = { url, kind, seen_at: Math.floor(facts.timeStamp) };
  if (mime !== undefined) found.mime = mime;
  return found;
}

function fileEntry(
  facts: ResponseFacts,
  url: string,
  mime: string | undefined,
  extension: string | undefined,
): MediaEntry | undefined {
  if (!FILE_REQUESTS.has(facts.type) || mime === undefined) return undefined;
  const media: StreamMedia | undefined = mime.startsWith("video/")
    ? "video"
    : mime.startsWith("audio/")
      ? "audio"
      : undefined;
  if (media === undefined) return undefined;
  if (SEGMENT_TYPES.has(mime) || (extension !== undefined && SEGMENT_EXTENSIONS.has(extension))) return undefined;
  const size = totalSize(facts);
  if (size === null) return undefined;
  if (size !== undefined && size < (media === "video" ? MIN_VIDEO_BYTES : MIN_AUDIO_BYTES)) return undefined;
  const found: MediaEntry = { url, kind: "file", media, mime, seen_at: Math.floor(facts.timeStamp) };
  if (size !== undefined) found.size = size;
  return found;
}

/**
 * A file's whole size: from a 200, or from a 206 that starts at byte 0. `undefined` when the
 * server did not say, and `null` when the response is not the file from its start.
 */
function totalSize(facts: ResponseFacts): number | undefined | null {
  if (facts.statusCode === 200) return byteCount(header(facts.responseHeaders, "content-length"));
  if (facts.statusCode !== 206) return null;
  const range = /^bytes\s+0-\d+\/(\d+|\*)$/i.exec(header(facts.responseHeaders, "content-range")?.trim() ?? "");
  return range === null ? null : byteCount(range[1]);
}

function byteCount(value: string | undefined): number | undefined {
  const text = value?.trim() ?? "";
  if (!/^\d+$/.test(text)) return undefined;
  const count = Number(text);
  return Number.isSafeInteger(count) ? count : undefined;
}

/** E11: what the browser itself would send as the referrer, as far as it can be known. */
function referrerOf(facts: ResponseFacts): string | undefined {
  if (isHttpUrl(facts.documentUrl)) return withoutFragment(facts.documentUrl);
  if (isHttpUrl(facts.initiator)) return `${facts.initiator}/`;
  // A page load's tab still shows the page before it.
  if (facts.type !== "main_frame" && isHttpUrl(facts.tabUrl)) return withoutFragment(facts.tabUrl);
  return undefined;
}

function header(headers: readonly Header[] | undefined, name: string): string | undefined {
  return headers?.find((candidate) => candidate.name.toLowerCase() === name)?.value;
}

/** `Content-Type` without its parameters, in lower case. */
function mediaType(value: string | undefined): string | undefined {
  const type = value?.split(";")[0]?.trim().toLowerCase();
  return type === undefined || type === "" ? undefined : type;
}

function withoutFragment(url: string): string {
  const fragment = url.indexOf("#");
  return fragment === -1 ? url : url.slice(0, fragment);
}

/**
 * The list with `entry` added last. An address already listed keeps its place, its facts and
 * its probe answer, and the same list comes back so that nothing needs writing. Past
 * `MAX_ENTRIES`, the oldest goes.
 */
export function addEntry(list: readonly MediaEntry[], entry: MediaEntry): readonly MediaEntry[] {
  if (list.some((listed) => listed.url === entry.url)) return list;
  const next = [...list, entry];
  return next.length > MAX_ENTRIES ? next.slice(next.length - MAX_ENTRIES) : next;
}

/**
 * A tab's list after one of its responses. A page load clears the list before the page itself
 * is classified. The same list comes back when nothing changed.
 */
export function afterResponse(list: readonly MediaEntry[], facts: ResponseFacts): readonly MediaEntry[] {
  const start = facts.type === "main_frame" && list.length > 0 ? [] : list;
  const found = classify(facts);
  return found === undefined ? start : addEntry(start, found);
}

/** The `storage.session` key of a tab's list. */
export function mediaKey(tabId: number): string {
  return `media:${tabId}`;
}

/** The tab a `storage.session` key belongs to, or `undefined` for any other key. */
export function tabIdFromKey(key: string): number | undefined {
  const match = /^media:(\d+)$/.exec(key);
  return match === null ? undefined : Number(match[1]);
}

/** An entry, and the variants a probe found under it. */
export interface Group {
  entry: MediaEntry;
  variants: MediaEntry[];
}

/**
 * The list as the popup shows it, newest last. A variant goes under its master when the master
 * is listed and is no variant itself; otherwise it stands alone. Without probe answers nothing
 * is a variant, so the list stays flat (D3).
 */
export function fold(list: readonly MediaEntry[]): Group[] {
  const masters = new Map<string, Group>();
  for (const listed of list) {
    if (listed.master === undefined) masters.set(listed.url, { entry: listed, variants: [] });
  }
  const groups: Group[] = [];
  for (const listed of list) {
    const master = listed.master === undefined ? undefined : masters.get(listed.master);
    if (master !== undefined) {
      master.variants.push(listed);
    } else {
      groups.push(masters.get(listed.url) ?? { entry: listed, variants: [] });
    }
  }
  return groups;
}

export interface Badge {
  text: string;
  colour?: string;
}

/** A tab's badge: its count, or the red "!" while the last offer's problem stands. */
export function badgeFor(count: number, problem: boolean): Badge {
  if (problem) return { text: "!", colour: PROBLEM_COLOUR };
  return count > 0 ? { text: String(count), colour: COUNT_COLOUR } : { text: "" };
}

// The popup and the background (API design H "Popup and background").

/** The popup's requests to the background. */
export type PopupMessage = { type: "media_probe"; tab_id: number } | { type: "media_download"; tab_id: number; url: string };

/** The reply to `media_probe`; `media_download` is answered with an `OfferResult`. */
export type ProbeReply = { ok: true } | { ok: false; problem: ErrorBody };

/** A popup message, or `undefined` for anything else. */
export function popupMessage(value: unknown): PopupMessage | undefined {
  if (!isRecord(value)) return undefined;
  const tabId = value.tab_id;
  if (typeof tabId !== "number" || !Number.isSafeInteger(tabId) || tabId < 0) return undefined;
  if (value.type === "media_probe") return { type: "media_probe", tab_id: tabId };
  if (value.type === "media_download" && typeof value.url === "string") {
    return { type: "media_download", tab_id: tabId, url: value.url };
  }
  return undefined;
}

/** Problems a later probe may not meet: the network, the server, or an FFmpeg not found yet. */
const PASSING_PROBLEMS: ReadonlySet<string> = new Set(["network", "http_status", "ffmpeg_missing"]);

/** Whether a stream still needs a probe: it has no answer, or one that may change. */
export function needsProbe(entry: MediaEntry): boolean {
  if (entry.kind === "file") return false;
  const problem = entry.info?.problem;
  return entry.info === undefined || (problem !== undefined && PASSING_PROBLEMS.has(problem.code));
}

/**
 * What a probe asks about: up to 20 streams that need it, newest first. The answered HLS entries
 * that are no variant go along after them, so that a variant fetched later still finds its
 * master in the same request (E3). Nothing when no stream needs a probe.
 */
export function probeTargets(list: readonly MediaEntry[]): MediaEntry[] {
  const newest = [...list].reverse();
  const unanswered = newest.filter(needsProbe);
  if (unanswered.length === 0) return [];
  const masters = newest.filter((listed) => listed.kind === "hls" && listed.master === undefined && !needsProbe(listed));
  return [...unanswered, ...masters].slice(0, MAX_PROBE_ITEMS);
}

/** The `probe_media` body for the streams among `entries`. */
export function probeRequest(entries: readonly MediaEntry[]): ProbeMedia {
  return {
    items: entries.flatMap((listed): ProbeItem[] => {
      if (listed.kind === "file") return [];
      const item: ProbeItem = { url: listed.url, stream: listed.kind };
      if (listed.referrer !== undefined) item.referrer = listed.referrer;
      return [item];
    }),
  };
}

/**
 * The list with a probe's answers stored in its entries. `asked` holds the addresses the probe
 * asked about, in order, and `answers` the reply's items. An answer's `part_of` becomes the
 * entry's `master` address. A variant whose master was asked again without listing it stands
 * alone; one whose master was not asked keeps it. Entries gone meanwhile are skipped, and the
 * same list comes back when no answer applies.
 */
export function withProbeAnswers(
  list: readonly MediaEntry[],
  asked: readonly string[],
  answers: readonly unknown[],
): readonly MediaEntry[] {
  const found = new Map<string, { info: MediaItemInfo; master: string | undefined }>();
  asked.forEach((url, index) => {
    const answer = answers[index];
    if (!isRecord(answer)) return;
    const partOf = answer.part_of;
    const master = Number.isInteger(partOf) && partOf !== index ? asked[partOf as number] : undefined;
    found.set(url, { info: itemInfo(answer), master });
  });
  let changed = false;
  const next = list.map((listed) => {
    const answer = found.get(listed.url);
    if (answer === undefined) return listed;
    changed = true;
    const updated: MediaEntry = { ...listed, info: answer.info };
    if (answer.master !== undefined) {
      updated.master = answer.master;
    } else if (listed.master !== undefined && asked.includes(listed.master)) {
      delete updated.master;
    }
    return updated;
  });
  return changed ? next : list;
}

/** The fields of a probe answer that have their documented shape; `part_of` is not kept. */
function itemInfo(answer: Record<string, unknown>): MediaItemInfo {
  const info: MediaItemInfo = {};
  if (answer.media === "video" || answer.media === "audio") info.media = answer.media;
  if (typeof answer.quality === "string" && answer.quality !== "") info.quality = answer.quality;
  const duration = answer.duration_ms;
  if (typeof duration === "number" && Number.isSafeInteger(duration) && duration >= 0) info.duration_ms = duration;
  if (answer.problem !== undefined) info.problem = toErrorBody(answer.problem);
  return info;
}

/** What the background reads from the popup's tab (`tabs.Tab`). */
export interface TabInfo {
  url?: string | undefined;
  title?: string | undefined;
  incognito: boolean;
}

/** The offer for Download pressed in the popup (API design H). */
export function popupOffer(entry: MediaEntry, tab: TabInfo): Offer {
  const offer: Offer = { url: entry.url, source: "popup", private_window: tab.incognito, start_app: true };
  if (entry.referrer !== undefined) offer.referrer = entry.referrer;
  if (isHttpUrl(tab.url)) offer.tab_url = tab.url;
  if (entry.kind === "file") {
    if (entry.mime !== undefined) offer.mime = entry.mime;
    if (entry.size !== undefined) offer.total_bytes = entry.size;
  } else {
    offer.stream = entry.kind;
    const title = offerTitle(tab.title);
    if (title !== undefined) offer.title = title;
  }
  return offer;
}

/**
 * A tab title as Sluice takes it (`Offer::checked`, C11): control characters become spaces, a
 * lone surrogate becomes U+FFFD, and the title is cut to 1,024 bytes of UTF-8 at the end of a
 * character. `undefined` when nothing is left.
 */
export function offerTitle(title: string | undefined): string | undefined {
  if (title === undefined) return undefined;
  const clean = title
    .replace(/[\u0000-\u001f\u007f-\u009f]/g, " ")
    .replace(/[\ud800-\udbff](?![\udc00-\udfff])|(?<![\ud800-\udbff])[\udc00-\udfff]/g, "\ufffd")
    .trim();
  let bytes = 0;
  let end = 0;
  for (const char of clean) {
    const size = utf8Length(char.codePointAt(0) ?? 0);
    if (bytes + size > MAX_TITLE_BYTES) break;
    bytes += size;
    end += char.length;
  }
  const cut = clean.slice(0, end).trimEnd();
  return cut === "" ? undefined : cut;
}

function utf8Length(codePoint: number): number {
  if (codePoint < 0x80) return 1;
  if (codePoint < 0x800) return 2;
  return codePoint < 0x10000 ? 3 : 4;
}
