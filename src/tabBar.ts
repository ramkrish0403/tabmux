import { sign, stateOf } from "./agentState";
import type { BrowserManager } from "./browserManager";
import { setProfileColor } from "./browserManager";
import { h, icon } from "./dom";
import { renameField } from "./renameField";
import { getActiveTab } from "./state";
import type { TabDto, WorkspaceDto } from "./types";

export interface TabBarHooks {
  tabIcon: (tab: TabDto, place: string) => Element | null;
  profile: BrowserManager["profile"];
  select: (tab: TabDto) => void;
  close: (tab: TabDto) => void;
  startRename: (tab: TabDto) => void;
  renamed: (tab: TabDto, name: string | null) => void;
  menu: (tab: TabDto, at: MouseEvent) => void;
}

/** The tabs of the workspace on screen. `isAway` if nothing can be done there now. */
export function tabBar(ws: WorkspaceDto, isAway: boolean, renaming: string | null, hooks: TabBarHooks): HTMLElement[] {
  const active = getActiveTab(ws);
  return ws.tabs.map((tab) => {
    const item = h("div", { class: `tab-item${tab === active ? " active" : ""}${isAway ? " away" : ""}` });
    if (renaming === tab.id) {
      item.append(renameField(tab.name, (name) => hooks.renamed(tab, name)));
      return item;
    }
    const label = h("span", { class: "tab-label", title: tab.browser?.url ?? tab.file_path ?? tab.cwd }, tab.name);
    if (tab.browser) {
      const profile = hooks.profile(tab.browser.profile_id);
      setProfileColor(item, profile);
      if (profile?.color) label.title += `\nProfile: ${profile.name}`;
    }
    const state = stateOf(tab);
    // The tab on screen speaks for itself.
    const shown = tab !== active || state === "work" ? sign(state) : null;
    const close = h("button", { class: "item-close", title: "Close tab", "aria-label": `Close ${tab.name}` }, icon("close", 2));
    close.addEventListener("click", (ev) => {
      ev.stopPropagation();
      hooks.close(tab);
    });
    close.addEventListener("dblclick", (ev) => ev.stopPropagation());
    // The two share one place, and the close button comes with the mouse.
    item.append(...[hooks.tabIcon(tab, "tab"), label, h("span", { class: "tab-end" }, shown, !isAway && close)].filter((n) => n !== null));

    item.addEventListener("click", () => hooks.select(tab));
    item.addEventListener("contextmenu", (ev) => {
      ev.preventDefault();
      if (!isAway) hooks.menu(tab, ev);
    });
    item.addEventListener("dblclick", () => {
      if (!isAway) hooks.startRename(tab);
    });
    return item;
  });
}
