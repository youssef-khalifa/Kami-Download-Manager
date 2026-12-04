// The toolbar popup's view model (media capture C4 and D3; API design H). Pure: popup-page.ts
// reads the browser, asks `popupView` what to show, and draws it. No browser API in this file.

import { fold, needsProbe } from "./media.ts";
import type { MediaEntry } from "./media.ts";
import type { ErrorBody, OfferResult } from "./protocol.ts";

/** `i18n.getMessage`: a message by name, with its placeholders filled from `substitutions`. */
export type Translate = (name: string, substitutions?: readonly string[]) => string;

/** Problems a download would meet as well, so the popup offers no Download (C7). */
const REFUSALS: ReadonlySet<string> = new Set(["protected", "live_stream", "unsupported_stream", "ffmpeg_missing"]);
/** Problems whose text gives the whole reason, which Sluice's own words would only repeat. */
const SELF_EXPLAINED: ReadonlySet<string> = new Set(["protected", "live_stream", "ffmpeg_missing"]);

const SEPARATOR = " · ";

export type ProbeState = { state: "idle" } | { state: "running" } | { state: "failed"; problem: ErrorBody };

export type DownloadState = { state: "sending" } | { state: "done"; result: OfferResult };

/** Everything the popup shows comes from this. */
export interface PopupState {
  /** Host access for http and https (C2). */
  access: boolean;
  /** The tab's `media:<tabId>` list. */
  list: readonly MediaEntry[];
  probe: ProbeState;
  /** Downloads pressed while this popup is open, by entry address. */
  downloads: ReadonlyMap<string, DownloadState>;
}

export type Tone = "info" | "ok" | "error";

export interface PopupView {
  /** While host access is missing: why it is needed, and the button that asks for it. */
  access?: { text: string; button: string };
  /** One line above the list about the details: on their way, Sluice down, or a failure. */
  notice?: { text: string; tone: Tone };
  /** Shown when access is granted and nothing is listed. */
  empty?: string;
  /** Newest last, with variants folded under their master. */
  rows: RowView[];
}

export interface RowView {
  /** The entry's address, which names it in `media_download`. */
  url: string;
  label: string;
  kind: string;
  /** Quality, length and size, as far as known; "" when none is. */
  details: string;
  /** Why a download would fail, or why the details are missing. */
  problem?: string;
  /** Sluice's own words for a problem whose text gives no reason, untranslated. */
  problemDetail?: string;
  /** Absent when a download would be refused. */
  download?: { text: string; label: string; disabled: boolean };
  result?: { text: string; tone: Tone };
  /** The playlists of this stream that the page loaded too. */
  variants: VariantView[];
  variantsText?: string;
}

export interface VariantView {
  url: string;
  label: string;
  details: string;
  problem?: string;
}

export function popupView(state: PopupState, t: Translate): PopupView {
  const labels = labelsOf(state.list.map((listed) => listed.url));
  const view: PopupView = {
    rows: fold(state.list).map(({ entry, variants }) =>
      rowView(entry, variants, state.downloads.get(entry.url), labels, t),
    ),
  };
  if (!state.access) {
    view.access = { text: t("popup_access_text"), button: t("popup_access_button") };
  } else if (view.rows.length === 0) {
    view.empty = t("popup_empty");
  }
  const notice = noticeOf(state.probe, t);
  if (notice !== undefined) view.notice = notice;
  return view;
}

function noticeOf(probe: ProbeState, t: Translate): PopupView["notice"] {
  switch (probe.state) {
    case "idle":
      return undefined;
    case "running":
      return { text: t("popup_probing"), tone: "info" };
    case "failed":
      // D3: without the app the list stays flat and bare, and Download starts the app.
      return probe.problem.code === "app_unavailable"
        ? { text: t("popup_app_down"), tone: "info" }
        : { text: errorText(probe.problem, t), tone: "error" };
  }
}

function rowView(
  entry: MediaEntry,
  variants: readonly MediaEntry[],
  download: DownloadState | undefined,
  labels: ReadonlyMap<string, string>,
  t: Translate,
): RowView {
  const label = labels.get(entry.url) ?? labelOf(entry.url);
  const row: RowView = {
    url: entry.url,
    label,
    kind: kindOf(entry, t),
    details: detailsOf(entry),
    variants: variants.map((variant) => variantView(variant, labels, t)),
  };
  const problem = entry.info?.problem;
  if (problem !== undefined) {
    row.problem = errorText(problem, t);
    if (problem.message !== "" && !SELF_EXPLAINED.has(problem.code)) row.problemDetail = problem.message;
  }
  if (problem === undefined || !REFUSALS.has(problem.code)) {
    const busy = download?.state === "sending";
    // Pressing again after Sluice took it would add it twice.
    const taken = download?.state === "done" && download.result.decision === "accepted";
    row.download = { text: t("popup_download"), label: t("popup_download_named", [label]), disabled: busy || taken };
  }
  if (download !== undefined) row.result = resultOf(download, t);
  if (variants.length > 0) row.variantsText = t("popup_variants", [String(variants.length)]);
  return row;
}

function variantView(variant: MediaEntry, labels: ReadonlyMap<string, string>, t: Translate): VariantView {
  const view: VariantView = {
    url: variant.url,
    label: labels.get(variant.url) ?? labelOf(variant.url),
    details: detailsOf(variant),
  };
  const problem = variant.info?.problem;
  if (problem !== undefined) view.problem = errorText(problem, t);
  return view;
}

function resultOf(download: DownloadState, t: Translate): RowView["result"] {
  if (download.state === "sending") return { text: t("popup_sending"), tone: "info" };
  if (download.result.decision === "accepted") return { text: t("popup_added"), tone: "ok" };
  return { text: errorText(download.result.reason, t), tone: "error" };
}

function kindOf(entry: MediaEntry, t: Translate): string {
  if (entry.kind === "file") return t(entry.media === "audio" ? "kind_audio" : "kind_video");
  const media = entry.info?.media;
  return t(media === "video" ? "kind_video_stream" : media === "audio" ? "kind_audio_stream" : "kind_stream");
}

function detailsOf(entry: MediaEntry): string {
  const details: string[] = [];
  if (entry.info?.quality !== undefined) details.push(entry.info.quality);
  if (entry.info?.duration_ms !== undefined) details.push(formatDuration(entry.info.duration_ms));
  if (entry.size !== undefined) details.push(formatBytes(entry.size));
  return details.join(SEPARATOR);
}

/** The text for an error code, or the one for `internal` when the code has none. */
function errorText(problem: ErrorBody | undefined, t: Translate): string {
  return (problem === undefined ? "" : t(`error_${problem.code}`)) || t("error_internal");
}

/** The last segment of an address's path, decoded; its host when the path has none. */
export function labelOf(url: string): string {
  return segmentsOf(url).at(-1) ?? url;
}

/**
 * A label for each address: its last segment, with the folders before it added while two labels
 * are the same. Many sites name every playlist `index.m3u8`, and only the folder tells them
 * apart. The host comes last, for the same path on two hosts.
 */
export function labelsOf(urls: readonly string[]): Map<string, string> {
  const segments = new Map(urls.map((url) => [url, segmentsOf(url)]));
  const depth = new Map(urls.map((url) => [url, 1]));
  const label = (url: string) => (segments.get(url) ?? [url]).slice(-(depth.get(url) ?? 1)).join("/");
  for (let longer = true; longer; ) {
    longer = false;
    const same = new Map<string, string[]>();
    for (const url of urls) same.set(label(url), [...(same.get(label(url)) ?? []), url]);
    for (const group of same.values()) {
      if (group.length < 2) continue;
      for (const url of group) {
        const shown = depth.get(url) ?? 1;
        if (shown < (segments.get(url)?.length ?? 1)) {
          depth.set(url, shown + 1);
          longer = true;
        }
      }
    }
  }
  return new Map(urls.map((url) => [url, label(url)]));
}

/** The host, then each segment of the path, decoded where it can be. */
function segmentsOf(url: string): string[] {
  let parsed: URL;
  try {
    parsed = new URL(url);
  } catch {
    return [url];
  }
  const path = parsed.pathname.split("/").filter((segment) => segment !== "");
  return [parsed.host, ...path.map(decoded)];
}

function decoded(segment: string): string {
  try {
    return decodeURIComponent(segment);
  } catch {
    return segment;
  }
}

/** 1024-based units with Windows names, one decimal above bytes, as the app writes sizes. */
export function formatBytes(bytes: number): string {
  const units = ["KB", "MB", "GB", "TB", "PB"];
  if (bytes < 1024) return `${bytes} B`;
  let size = bytes / 1024;
  let unit = 0;
  while (size >= 1024 && unit < units.length - 1) {
    size /= 1024;
    unit += 1;
  }
  return `${size.toFixed(1)} ${units[unit]}`;
}

/** `m:ss`, or `h:mm:ss` from an hour, to the nearest second. */
export function formatDuration(ms: number): string {
  const total = Math.round(ms / 1000);
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const seconds = String(total % 60).padStart(2, "0");
  return hours > 0 ? `${hours}:${String(minutes).padStart(2, "0")}:${seconds}` : `${minutes}:${seconds}`;
}

/** Whether the open popup should probe: a stream needs it and was not asked about yet. */
export function shouldProbe(list: readonly MediaEntry[], asked: ReadonlySet<string>): boolean {
  return list.some((listed) => needsProbe(listed) && !asked.has(listed.url));
}
