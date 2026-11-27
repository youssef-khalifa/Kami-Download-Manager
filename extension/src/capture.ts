// Pure decisions: what a "Download with Sluice" click offers, and (for the capture flow)
// whether a browser download should be taken over. No browser API in this file.

import type { CaptureSettings, Offer } from "./protocol.ts";

/** Lower-case extension of a file name or of an address's last path segment, without the dot. */
export function fileExtension(nameOrUrl: string): string | undefined {
  let name = nameOrUrl;
  if (/^[a-z][a-z0-9+.-]*:\/\//i.test(nameOrUrl)) {
    try {
      name = decodeURIComponent(new URL(nameOrUrl).pathname.split("/").pop() ?? "");
    } catch {
      return undefined;
    }
  }
  const base = name.split(/[\\/]/).pop() ?? "";
  const dot = base.lastIndexOf(".");
  if (dot <= 0 || dot === base.length - 1) return undefined;
  const extension = base.slice(dot + 1).toLowerCase();
  return /^[a-z0-9]{1,16}$/.test(extension) ? extension : undefined;
}

export function isHttpUrl(value: string | undefined): value is string {
  if (value === undefined) return false;
  try {
    const { protocol } = new URL(value);
    return protocol === "http:" || protocol === "https:";
  } catch {
    return false;
  }
}

/** What the browser says about one of its downloads. */
export interface DownloadFacts {
  url: string;
  fileName?: string;
  totalBytes?: number;
  incognito: boolean;
}

export type CaptureDecision =
  | { take: true }
  | { take: false; reason: "disabled" | "scheme" | "private_window" | "extension" | "too_small" };

/** Whether a browser download should be offered to Sluice (wired up by the capture flow). */
export function captureDecision(item: DownloadFacts, settings: CaptureSettings): CaptureDecision {
  if (!settings.enabled) return { take: false, reason: "disabled" };
  if (!isHttpUrl(item.url)) return { take: false, reason: "scheme" };
  if (item.incognito && !settings.private_windows) return { take: false, reason: "private_window" };
  const extension = fileExtension(item.fileName ?? "") ?? fileExtension(item.url);
  if (extension === undefined || !settings.extensions.includes(extension)) {
    return { take: false, reason: "extension" };
  }
  // An unknown size never blocks: the server simply did not say.
  if (item.totalBytes !== undefined && item.totalBytes >= 0 && item.totalBytes < settings.min_bytes) {
    return { take: false, reason: "too_small" };
  }
  return { take: true };
}

/** The parts of `contextMenus.OnClickData` an offer needs. */
export interface MenuClick {
  linkUrl?: string;
  srcUrl?: string;
  pageUrl?: string;
  frameUrl?: string;
}

export interface TabFacts {
  url?: string;
  incognito: boolean;
}

/** The offer for a "Download with Sluice" click, or `undefined` when the target is not http(s). */
export function offerFromClick(click: MenuClick, tab: TabFacts | undefined): Offer | undefined {
  const url = click.linkUrl ?? click.srcUrl;
  if (!isHttpUrl(url)) return undefined;
  const offer: Offer = {
    url,
    source: "context_menu",
    private_window: tab?.incognito ?? false,
    start_app: true,
  };
  const referrer = [click.frameUrl, click.pageUrl].find(isHttpUrl);
  if (referrer !== undefined) offer.referrer = referrer;
  if (isHttpUrl(tab?.url)) offer.tab_url = tab.url;
  return offer;
}
