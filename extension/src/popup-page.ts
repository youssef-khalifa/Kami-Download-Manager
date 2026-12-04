// The toolbar popup (media capture C4; API design H). It draws the active tab's list from
// storage.session, asks for host access from its button, and asks the background to probe and
// to download. What it shows comes from popup.ts, which has tests; this file only wires it.

import { api } from "./api.ts";
import { MEDIA_ORIGINS, mediaKey, probeTargets } from "./media.ts";
import type { MediaEntry, PopupMessage, ProbeReply } from "./media.ts";
import { popupView, shouldProbe } from "./popup.ts";
import type { DownloadState, PopupState, ProbeState, RowView, Translate, VariantView } from "./popup.ts";
import type { ErrorBody, OfferResult } from "./protocol.ts";

const t: Translate = (name, substitutions) =>
  api.i18n.getMessage(name, substitutions === undefined ? undefined : [...substitutions]);

const downloads = new Map<string, DownloadState>();
const state: PopupState = { access: false, list: [], probe: { state: "idle" }, downloads };
/** Streams this popup asked about, so that an answer that failed is not asked for again and again. */
const asked = new Set<string>();
let tabId: number | undefined;
/** Set once a change to the tab's list arrived, which is newer than the first read. */
let heard = false;

function byId<T extends HTMLElement>(id: string): T {
  const found = document.getElementById(id);
  if (found === null) throw new Error(`popup.html has no #${id}`);
  return found as T;
}

const accessPanel = byId<HTMLElement>("access");
const accessText = byId<HTMLParagraphElement>("access-text");
const accessButton = byId<HTMLButtonElement>("access-button");
const notice = byId<HTMLParagraphElement>("notice");
const empty = byId<HTMLParagraphElement>("empty");
const list = byId<HTMLUListElement>("list");
const announcer = byId<HTMLParagraphElement>("announcer");

async function start(): Promise<void> {
  document.documentElement.lang = api.i18n.getUILanguage();
  document.documentElement.dir = api.i18n.getMessage("@@bidi_dir") || "ltr";
  document.title = t("popup_heading");
  byId("heading").textContent = t("popup_heading");
  accessButton.addEventListener("click", askForAccess);
  list.addEventListener("click", onListClick);
  const [tab] = await api.tabs.query({ active: true, currentWindow: true });
  tabId = tab?.id;
  state.access = await api.permissions.contains({ origins: [...MEDIA_ORIGINS] });
  if (tabId !== undefined) {
    api.storage.onChanged.addListener(onStorageChanged);
    const stored = await readList(tabId);
    if (!heard) state.list = stored;
  }
  draw();
  probeIfNeeded();
}

async function readList(tab: number): Promise<MediaEntry[]> {
  const key = mediaKey(tab);
  const stored = (await api.storage.session.get(key))[key];
  return Array.isArray(stored) ? (stored as MediaEntry[]) : [];
}

function onStorageChanged(changes: Record<string, chrome.storage.StorageChange>, area: string): void {
  if (area !== "session" || tabId === undefined) return;
  const change = changes[mediaKey(tabId)];
  if (change === undefined) return;
  heard = true;
  state.list = Array.isArray(change.newValue) ? (change.newValue as MediaEntry[]) : [];
  draw();
  probeIfNeeded();
}

function askForAccess(): void {
  // Only a click may ask, and Firefox wants the request before anything is awaited.
  api.permissions.request({ origins: [...MEDIA_ORIGINS] }).then(
    (granted) => {
      state.access = granted;
      draw();
    },
    (error: unknown) => console.warn("Sluice could not ask for access to sites:", describe(error)),
  );
}

/** Opening the popup, and each new stream while it is open, asks Sluice for details (C4). */
function probeIfNeeded(): void {
  if (tabId === undefined || state.probe.state === "running" || !shouldProbe(state.list, asked)) return;
  for (const listed of probeTargets(state.list)) asked.add(listed.url);
  state.probe = { state: "running" };
  draw();
  const message: PopupMessage = { type: "media_probe", tab_id: tabId };
  api.runtime
    .sendMessage(message)
    .then(
      (reply: unknown) => {
        state.probe = probeState(reply);
      },
      (error: unknown) => {
        state.probe = { state: "failed", problem: failure(error) };
      },
    )
    .finally(() => {
      draw();
      probeIfNeeded();
    });
}

function probeState(reply: unknown): ProbeState {
  const answer = reply as ProbeReply | undefined;
  if (answer?.ok === true) return { state: "idle" };
  if (answer?.ok === false) return { state: "failed", problem: answer.problem };
  return { state: "failed", problem: failure("no answer") };
}

function onListClick(event: MouseEvent): void {
  const button = event.target instanceof Element ? event.target.closest("button[data-url]") : null;
  if (!(button instanceof HTMLButtonElement) || button.getAttribute("aria-disabled") === "true") return;
  const url = button.dataset.url;
  if (url !== undefined) void download(url);
}

async function download(url: string): Promise<void> {
  if (tabId === undefined) return;
  downloads.set(url, { state: "sending" });
  draw();
  announce(url);
  const message: PopupMessage = { type: "media_download", tab_id: tabId, url };
  let result: OfferResult;
  try {
    const reply = (await api.runtime.sendMessage(message)) as OfferResult | undefined;
    result =
      reply?.decision === "accepted" || reply?.decision === "declined"
        ? reply
        : { decision: "declined", reason: failure("no answer") };
  } catch (error) {
    result = { decision: "declined", reason: failure(error) };
  }
  downloads.set(url, { state: "done", result });
  draw();
  announce(url);
}

/** Screen readers hear a download's progress, though its row is drawn anew. */
function announce(url: string): void {
  announcer.textContent = popupView(state, t).rows.find((row) => row.url === url)?.result?.text ?? "";
}

function failure(error: unknown): ErrorBody {
  return { code: "internal", message: describe(error) };
}

function describe(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function draw(): void {
  const view = popupView(state, t);
  const focused = focusedControl();
  const open = new Set([...list.querySelectorAll<HTMLDetailsElement>("details[open]")].map((shown) => shown.dataset.url));

  accessPanel.hidden = view.access === undefined;
  accessText.textContent = view.access?.text ?? "";
  accessButton.textContent = view.access?.button ?? "";
  notice.hidden = view.notice === undefined;
  notice.textContent = view.notice?.text ?? "";
  notice.dataset.tone = view.notice?.tone ?? "";
  empty.hidden = view.empty === undefined;
  empty.textContent = view.empty ?? "";
  list.hidden = view.rows.length === 0;
  list.replaceChildren(...view.rows.map((row) => rowElement(row, open.has(row.url))));

  // A row drawn anew keeps the keyboard where it was.
  if (focused !== undefined) {
    for (const control of list.querySelectorAll<HTMLElement>(CONTROLS)) {
      const now = controlOf(control);
      if (now?.tag === focused.tag && now.url === focused.url) control.focus();
    }
  }
}

/** The row controls a redraw gives the keyboard back to: Download, and a playlist summary. */
const CONTROLS = "button[data-url], details[data-url] > summary";

interface Control {
  tag: string;
  url: string;
}

function focusedControl(): Control | undefined {
  const focused = document.activeElement;
  return focused instanceof HTMLElement && list.contains(focused) ? controlOf(focused) : undefined;
}

/** A row control by what names it: its tag and its row's address. */
function controlOf(element: HTMLElement): Control | undefined {
  const named = element.tagName === "SUMMARY" ? element.parentElement : element;
  const url = named?.dataset.url;
  return url === undefined ? undefined : { tag: element.tagName, url };
}

function rowElement(row: RowView, open: boolean): HTMLLIElement {
  const item = make("li", "row");
  const head = make("div", "head");
  const label = make("span", "label", row.label);
  label.title = row.url;
  head.append(label, make("span", "kind", row.kind));
  item.append(head);
  if (row.details !== "") item.append(make("p", "details", row.details));
  if (row.problem !== undefined) item.append(make("p", "problem", row.problem));
  if (row.problemDetail !== undefined) item.append(make("p", "problem-detail", row.problemDetail));
  if (row.download !== undefined) {
    const button = make("button", "download", row.download.text);
    button.type = "button";
    button.dataset.url = row.url;
    button.setAttribute("aria-label", row.download.label);
    // Only marked: a `disabled` button would drop the keyboard of whoever just pressed it.
    if (row.download.disabled) button.setAttribute("aria-disabled", "true");
    item.append(button);
  }
  if (row.result !== undefined) {
    const result = make("p", "result", row.result.text);
    result.dataset.tone = row.result.tone;
    item.append(result);
  }
  if (row.variantsText !== undefined) {
    const variants = make("details", "variants");
    variants.dataset.url = row.url;
    variants.open = open;
    const inner = make("ul");
    inner.append(...row.variants.map(variantElement));
    variants.append(make("summary", undefined, row.variantsText), inner);
    item.append(variants);
  }
  return item;
}

function variantElement(variant: VariantView): HTMLLIElement {
  const item = make("li", "variant");
  const label = make("span", "label", variant.label);
  label.title = variant.url;
  item.append(label);
  if (variant.details !== "") item.append(make("span", "details", variant.details));
  if (variant.problem !== undefined) item.append(make("p", "problem", variant.problem));
  return item;
}

function make<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  className?: string,
  text?: string,
): HTMLElementTagNameMap[K] {
  const made = document.createElement(tag);
  if (className !== undefined) made.className = className;
  if (text !== undefined) made.textContent = text;
  return made;
}

void start().catch((error: unknown) => {
  console.warn("Sluice could not open its media list:", describe(error));
});
