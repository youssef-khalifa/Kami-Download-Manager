// Wiring: the host link, the hello, the context menu, media detection, the toolbar badge and the
// popup's requests. Everything with logic lives in host.ts, capture.ts and media.ts, which have tests.

import { api } from "./api.ts";
import { offerFromClick } from "./capture.ts";
import { HostError, HostLink } from "./host.ts";
import {
  MEDIA_ORIGINS,
  PROBLEM_COLOUR,
  PROBLEM_KEY,
  afterResponse,
  badgeFor,
  classify,
  mediaKey,
  popupMessage,
  popupOffer,
  probeRequest,
  probeTargets,
  tabIdFromKey,
  withProbeAnswers,
} from "./media.ts";
import type { Badge, MediaEntry, ProbeReply, ResponseFacts } from "./media.ts";
import { MENU_DOWNLOAD, createMenus } from "./menus.ts";
import { HOST_NAME, Kind, browserFromUserAgent } from "./protocol.ts";
import type { AppState, Envelope, ErrorBody, Hello, MediaInfo, Offer, OfferResult, Welcome } from "./protocol.ts";

const PROBLEM_BADGE = "!";
const BADGE_TEXT_COLOUR = "#ffffff";

/** What media detection watches (API design H). It only observes. */
const WATCHED: chrome.webRequest.RequestFilter = {
  urls: [...MEDIA_ORIGINS],
  types: ["main_frame", "sub_frame", "media", "xmlhttprequest", "object", "other"],
};

/** Media in a private window is recorded only when the last welcome allowed it; unknown is no (E12). */
let privateWindows = false;

const link = new HostLink({
  connect: () => api.runtime.connectNative(HOST_NAME),
  lastError: () => api.runtime.lastError?.message,
  onConnect: () => void greet(),
  onEvent: onHostEvent,
});

async function greet(): Promise<void> {
  const hello: Hello = {
    extension_version: api.runtime.getManifest().version,
    browser: browserFromUserAgent(navigator.userAgent),
    user_agent: navigator.userAgent,
  };
  try {
    const welcome = await link.request<Welcome>(Kind.hello, hello);
    privateWindows = welcome.capture?.private_windows === true;
    console.info(`Sluice ${welcome.app_version ?? ""} ${welcome.app_running ? "is running" : "is not running"}`);
  } catch (error) {
    console.info("Sluice helper unavailable:", describe(error));
  }
}

function onHostEvent(event: Envelope): void {
  if (event.type === Kind.appState) {
    const state = event.body as AppState | undefined;
    console.info(`Sluice ${state?.app_running ? "started" : "stopped"}`);
  }
}

/** Sends an offer, and shows or clears the problem on the badge by its result. */
async function offer(target: Offer): Promise<OfferResult> {
  let result: OfferResult;
  try {
    result = await link.request<OfferResult>(Kind.offer, target);
  } catch (error) {
    result = { decision: "declined", reason: failure(error) };
  }
  if (result.decision === "accepted") {
    await clearProblem();
  } else {
    await showProblem(result.reason);
  }
  return result;
}

/** A failed request's error body: the app's, or `internal` for anything else. */
function failure(error: unknown): ErrorBody {
  return error instanceof HostError ? error.body : { code: "internal", message: describe(error) };
}

/** The red "!" on every tab, with the reason in the title, until an offer is accepted. */
async function showProblem(reason: ErrorBody | undefined): Promise<void> {
  const problem: ErrorBody = reason ?? { code: "internal", message: "no reason given" };
  const text = api.i18n.getMessage(`error_${problem.code}`) || api.i18n.getMessage("error_internal");
  await serially(async () => {
    await api.storage.session.set({ [PROBLEM_KEY]: problem });
    await api.action.setBadgeBackgroundColor({ color: PROBLEM_COLOUR });
    await api.action.setBadgeText({ text: PROBLEM_BADGE });
    await api.action.setTitle({ title: text });
    // A tab's own badge would hide the one every tab shares.
    await repaintTabs();
  });
}

async function clearProblem(): Promise<void> {
  await serially(async () => {
    await api.storage.session.remove(PROBLEM_KEY);
    await api.action.setBadgeText({ text: "" });
    await api.action.setTitle({ title: api.i18n.getMessage("action_title") });
    await repaintTabs();
  });
}

function describe(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

let pending: Promise<void> = Promise.resolve();

/** Storage changes run one at a time, so that two responses never overwrite each other's entry. */
function serially(task: () => Promise<void>): Promise<void> {
  pending = pending.then(task).catch((error: unknown) => {
    console.warn("Sluice could not update its media list or badge:", describe(error));
  });
  return pending;
}

function onResponseStarted(details: chrome.webRequest.OnResponseStartedDetails): void {
  // Requests that belong to no tab (the extension's own, workers').
  if (details.tabId < 0) return;
  const facts: ResponseFacts = {
    url: details.url,
    type: details.type,
    statusCode: details.statusCode,
    responseHeaders: details.responseHeaders,
    // Firefox only.
    documentUrl: (details as { documentUrl?: string }).documentUrl,
    initiator: details.initiator,
    timeStamp: details.timeStamp,
  };
  // Most responses are neither media nor a page load, and leave storage alone.
  if (facts.type !== "main_frame" && classify(facts) === undefined) return;
  void serially(() => record(details.tabId, facts));
}

async function record(tabId: number, facts: ResponseFacts): Promise<void> {
  // Gone meanwhile, or not a tab (a page being prerendered).
  const tab = await api.tabs.get(tabId).catch(() => undefined);
  if (tab === undefined) return;
  if (tab.incognito && !privateWindows) return;
  const key = mediaKey(tabId);
  const list = await readList(key);
  const next = afterResponse(list, { ...facts, tabUrl: tab.url });
  if (next === list) return;
  // An emptied list stays until its tab closes, so that a problem reaches its badge too.
  await api.storage.session.set({ [key]: next });
  await paint(tabId, badgeFor(next.length, await hasProblem()));
}

async function readList(key: string): Promise<readonly MediaEntry[]> {
  const stored = (await api.storage.session.get(key))[key];
  return Array.isArray(stored) ? (stored as MediaEntry[]) : [];
}

async function hasProblem(): Promise<boolean> {
  return (await api.storage.session.get(PROBLEM_KEY))[PROBLEM_KEY] !== undefined;
}

async function paint(tabId: number, badge: Badge): Promise<void> {
  try {
    if (badge.colour !== undefined) {
      await api.action.setBadgeBackgroundColor({ tabId, color: badge.colour });
      await api.action.setBadgeTextColor({ tabId, color: BADGE_TEXT_COLOUR });
    }
    await api.action.setBadgeText({ tabId, text: badge.text });
  } catch {
    // The tab closed meanwhile.
  }
}

/** Every tab with a list shows its count again, or the "!" while a problem stands. */
async function repaintTabs(): Promise<void> {
  const stored = await api.storage.session.get(null);
  const problem = stored[PROBLEM_KEY] !== undefined;
  for (const [key, value] of Object.entries(stored)) {
    const tabId = tabIdFromKey(key);
    if (tabId !== undefined && Array.isArray(value)) await paint(tabId, badgeFor(value.length, problem));
  }
}

/** One probe at a time for the whole browser (API design H). */
let probing: Promise<unknown> = Promise.resolve();

function probe(tabId: number): Promise<ProbeReply> {
  const run = probing.then(() => probeTab(tabId));
  probing = run.catch(() => undefined);
  return run;
}

/** Asks Sluice about the tab's streams that need it, and stores the answers in their entries. */
async function probeTab(tabId: number): Promise<ProbeReply> {
  const key = mediaKey(tabId);
  const asked = probeTargets(await readList(key));
  if (asked.length === 0) return { ok: true };
  try {
    const info = await link.request<MediaInfo>(Kind.probeMedia, probeRequest(asked));
    const answers: readonly unknown[] = Array.isArray(info.items) ? info.items : [];
    await serially(async () => {
      // Read again: the list may have changed while Sluice looked.
      const list = await readList(key);
      const next = withProbeAnswers(
        list,
        asked.map((listed) => listed.url),
        answers,
      );
      if (next !== list) await api.storage.session.set({ [key]: next });
    });
    return { ok: true };
  } catch (error) {
    return { ok: false, problem: failure(error) };
  }
}

/** Download pressed in the popup: the offer is built here, from the stored entry and the tab. */
async function downloadFromPopup(tabId: number, url: string): Promise<OfferResult> {
  const entry = (await readList(mediaKey(tabId))).find((listed) => listed.url === url);
  const tab = await api.tabs.get(tabId).catch(() => undefined);
  if (entry === undefined || tab === undefined) {
    return { decision: "declined", reason: { code: "not_found", message: "The page no longer lists this address" } };
  }
  return offer(popupOffer(entry, tab));
}

function forgetTab(tabId: number): void {
  void serially(() => api.storage.session.remove(mediaKey(tabId)));
}

/** Registered again once host access is granted, in case the first one heard nothing (K3). */
function watchResponses(): void {
  api.webRequest.onResponseStarted.removeListener(onResponseStarted);
  api.webRequest.onResponseStarted.addListener(onResponseStarted, WATCHED, ["responseHeaders"]);
}

api.runtime.onInstalled.addListener(() => void createMenus());
api.runtime.onStartup.addListener(() => void createMenus());

api.contextMenus.onClicked.addListener((click, tab) => {
  if (click.menuItemId !== MENU_DOWNLOAD) return;
  const target = offerFromClick(click, tab === undefined ? undefined : { url: tab.url, incognito: tab.incognito });
  if (target === undefined) {
    void showProblem({ code: "unsupported_scheme", message: "not an http or https address" });
    return;
  }
  void offer(target);
});

api.runtime.onMessage.addListener((message: unknown, sender, sendResponse: (reply: unknown) => void) => {
  if (sender.id !== api.runtime.id) return false;
  const request = popupMessage(message);
  if (request === undefined) return false;
  const reply = request.type === "media_probe" ? probe(request.tab_id) : downloadFromPopup(request.tab_id, request.url);
  void reply.then(sendResponse);
  // The reply comes later.
  return true;
});

watchResponses();
api.permissions.onAdded.addListener(() => watchResponses());
api.tabs.onRemoved.addListener((tabId) => forgetTab(tabId));
api.tabs.onReplaced.addListener((_added, removed) => forgetTab(removed));

link.connect();
