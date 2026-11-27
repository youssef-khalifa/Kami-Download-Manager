// The "Download with Sluice" context-menu entry on links, images, video and audio.

import { api } from "./api.ts";

export const MENU_DOWNLOAD = "sluice-download";

/** Recreates the entry; safe to call on every start (menus survive restarts in some browsers). */
export async function createMenus(): Promise<void> {
  await api.contextMenus.removeAll();
  api.contextMenus.create({
    id: MENU_DOWNLOAD,
    title: api.i18n.getMessage("menu_download"),
    contexts: ["link", "image", "video", "audio"],
    targetUrlPatterns: ["http://*/*", "https://*/*"],
  });
}
