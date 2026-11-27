// Wiring: the host link, the hello, the context menu and the toolbar badge. Everything with
// logic lives in host.ts and capture.ts, which have tests.

import { api } from "./api.ts";
import { offerFromClick } from "./capture.ts";
import { HostError, HostLink } from "./host.ts";
import { MENU_DOWNLOAD, createMenus } from "./menus.ts";
import { HOST_NAME, Kind, browserFromUserAgent } from "./protocol.ts";
import type { AppState, Envelope, ErrorBody, Hello, Offer, OfferResult, Welcome } from "./protocol.ts";

const PROBLEM_BADGE = "!";
const PROBLEM_COLOUR = "#b42318";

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

async function offer(target: Offer): Promise<void> {
  try {
    const result = await link.request<OfferResult>(Kind.offer, target);
    if (result.decision === "accepted") {
      await clearProblem();
    } else {
      await showProblem(result.reason);
    }
  } catch (error) {
    await showProblem(error instanceof HostError ? error.body : undefined);
  }
}

async function showProblem(reason: ErrorBody | undefined): Promise<void> {
  const text = (reason && api.i18n.getMessage(`error_${reason.code}`)) || api.i18n.getMessage("error_internal");
  await api.action.setBadgeBackgroundColor({ color: PROBLEM_COLOUR });
  await api.action.setBadgeText({ text: PROBLEM_BADGE });
  await api.action.setTitle({ title: text });
}

async function clearProblem(): Promise<void> {
  await api.action.setBadgeText({ text: "" });
  await api.action.setTitle({ title: api.i18n.getMessage("action_title") });
}

function describe(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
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

link.connect();
