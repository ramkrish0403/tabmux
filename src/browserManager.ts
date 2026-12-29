import { listen } from "@tauri-apps/api/event";
import { toAddress } from "./address";
import { backend } from "./backend";
import { showMenu } from "./menu";
import { collectAllTabIds, isMacPlatform } from "./state";
import type { BrowserProfile, StateSnapshot, TabDto, WorkspaceDto } from "./types";

const BLANK = "about:blank";
const NOTICE_MS = 6000;
/** An open keyring answers much faster than this. */
const KEYRING_MS = 1000;
const KEYRING = isMacPlatform()
  ? { name: "Keychain", missing: "no access to Keychain" }
  : { name: "your keyring", missing: "no keyring" };
const ZOOM_STEPS = [0.5, 0.67, 0.8, 0.9, 1, 1.1, 1.25, 1.5, 1.75, 2, 2.5, 3];

const icon = (size: number, width: number, paths: string) =>
  `<svg width="${size}" height="${size}" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="${width}" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${paths}</svg>`;

const RELOAD = icon(13, 1.5, '<path d="M13.5 8a5.5 5.5 0 1 1-1.4-3.67M13.5 2.5v3h-3"/>');
const STOP = icon(13, 1.5, '<path d="M4 4l8 8M12 4l-8 8"/>');

export interface BrowserHooks {
  getState(): StateSnapshot;
  /** Profile colours or site icons changed, so tabs and workspaces need redrawing. */
  onMarksChanged(): void;
  /** False while the user types a new name in the interface. */
  mayTakeFocus(): boolean;
}

interface PageStatus {
  tab_id: string;
  loading: boolean;
  can_go_back: boolean;
  can_go_forward: boolean;
}

/** The toolbar and page area of browser tabs. The pages themselves are native
 * views that cover the page area, so nothing drawn there is visible under one. */
export class BrowserManager {
  private profiles: BrowserProfile[] = [];
  /** Whether logins are encrypted on disk. They are not where there is no keyring. */
  private encrypted = true;
  private current: { ws: WorkspaceDto; tab: TabDto } | null = null;
  /** Tabs with a page in this window. Others load when first shown. */
  private readonly live = new Set<string>();
  private readonly status = new Map<string, PageStatus>();
  private readonly notices = new Map<string, string>();
  private readonly zooms = new Map<string, number>();
  private readonly icons = new Map<string, string>();
  /** The address when typing started; null when nobody is typing. */
  private typingOver: string | null = null;
  /** An address on its way, shown until the page reports its own. */
  private going: { from: string; to: string } | null = null;
  private naming: { profile: BrowserProfile | null } | null = null;
  private noticeTimer: number | null = null;
  private focusTimer: number | null = null;
  private lastArea = "";
  /** How far the page is moved to the right for a card. */
  private aside = 0;

  private readonly surface: HTMLDivElement;
  private readonly tools: HTMLDivElement;
  private readonly backBtn: HTMLButtonElement;
  private readonly forwardBtn: HTMLButtonElement;
  private readonly reloadBtn: HTMLButtonElement;
  private readonly address: HTMLInputElement;
  private readonly profileBtn: HTMLButtonElement;
  private readonly externalBtn: HTMLButtonElement;
  private readonly namingForm: HTMLFormElement;
  private readonly nameInput: HTMLInputElement;
  private readonly noticeEl: HTMLSpanElement;
  private readonly area: HTMLDivElement;

  constructor(
    host: HTMLElement,
    private readonly hooks: BrowserHooks,
  ) {
    this.surface = document.createElement("div");
    this.surface.className = "browser-surface";
    this.surface.innerHTML = `
      <div class="browser-toolbar">
        <div class="browser-tools">
          <button class="browser-btn" data-id="back" title="Back" aria-label="Back">${icon(14, 1.5, '<path d="M13 8H3M7 4L3 8l4 4"/>')}</button>
          <button class="browser-btn" data-id="forward" title="Forward" aria-label="Forward">${icon(14, 1.5, '<path d="M3 8h10M9 4l4 4-4 4"/>')}</button>
          <button class="browser-btn" data-id="reload"></button>
          <input class="browser-address" aria-label="Address" placeholder="Search or enter address" spellcheck="false" autocomplete="off" autocapitalize="off" />
        </div>
        <form class="browser-naming" hidden>
          <label><span data-id="naming-label"></span><input class="browser-name" maxlength="40" spellcheck="false" autocomplete="off" /></label>
          <button class="browser-save" type="submit"></button>
          <button class="browser-cancel" type="button">Cancel</button>
        </form>
        <span class="browser-notice" role="status"></span>
        <button class="browser-profile" title="Profile"><span></span>${icon(9, 2.4, '<path d="M3 5.5L8 10.5L13 5.5"/>')}</button>
        <button class="browser-btn" data-id="external" title="Open in default browser" aria-label="Open in default browser">${icon(13, 1.5, '<path d="M7 3H3v10h10V9M9.5 2.5h4v4M13.5 2.5L7.5 8.5"/>')}</button>
      </div>
      <div class="browser-area"></div>
    `;
    host.appendChild(this.surface);

    const find = <T extends HTMLElement>(selector: string) =>
      this.surface.querySelector<T>(selector)!;
    this.tools = find(".browser-tools");
    this.backBtn = find('[data-id="back"]');
    this.forwardBtn = find('[data-id="forward"]');
    this.reloadBtn = find('[data-id="reload"]');
    this.address = find(".browser-address");
    this.namingForm = find(".browser-naming");
    this.nameInput = find(".browser-name");
    this.noticeEl = find(".browser-notice");
    this.profileBtn = find(".browser-profile");
    this.externalBtn = find('[data-id="external"]');
    this.area = find(".browser-area");

    this.bindToolbar();
    new ResizeObserver(() => this.reportArea()).observe(this.area);

    void listen<{ tab_id: string | null; text: string }>("browser-notice", ({ payload }) => {
      if (payload.tab_id) this.notice(payload.tab_id, payload.text);
    });
    void listen<PageStatus>("browser-status", ({ payload }) => {
      this.status.set(payload.tab_id, payload);
      if (this.current?.tab.id === payload.tab_id) this.drawToolbar();
    });
    void listen<{ tab_id: string; icon: string | null }>("browser-icon", ({ payload }) => {
      if (payload.icon) this.icons.set(payload.tab_id, payload.icon);
      else this.icons.delete(payload.tab_id);
      this.hooks.onMarksChanged();
    });
  }

  // --- Profiles ---

  public profile(id: string | null | undefined): BrowserProfile | null {
    return this.profiles.find((p) => p.id === id) ?? null;
  }

  public allProfiles(): readonly BrowserProfile[] {
    return this.profiles;
  }

  /** The icon of the site a tab shows, as an image address. */
  public siteIcon(tabId: string): string | null {
    return this.icons.get(tabId) ?? null;
  }

  /** The profile new browser tabs of a workspace use. */
  public workspaceProfileId(ws: WorkspaceDto): string | null {
    return ws.browser_profile_id ?? this.profiles[0]?.id ?? null;
  }

  /** Why browser tabs cannot be used right now, or null when they can. */
  public async problem(): Promise<string | null> {
    if (!this.hooks.getState().supports_browser_tabs) {
      return "Fully quit and reopen tabmux to use browser tabs.";
    }
    try {
      if (this.profiles.length === 0) {
        // These need no key. If they fail, the reason follows below.
        await this.loadIcons()
          .then(() => this.loadProfiles())
          .catch(() => {});
      }
      const { reason, encrypted } = await backend.browserAvailability();
      this.encrypted = encrypted;
      return reason;
    } catch (err) {
      return String(err);
    }
  }

  private async loadIcons(): Promise<void> {
    const saved = await backend.browserIcons([...collectAllTabIds(this.hooks.getState())]);
    for (const [id, icon] of Object.entries(saved)) this.icons.set(id, icon);
  }

  private async loadProfiles(): Promise<void> {
    this.profiles = await backend.browserProfiles();
    this.hooks.onMarksChanged();
    if (this.current) this.drawToolbar();
  }

  // --- Showing tabs ---

  public async showTab(ws: WorkspaceDto, tab: TabDto): Promise<void> {
    const isNew = this.current?.tab.id !== tab.id;
    this.current = { ws, tab };
    if (this.going && this.going.from !== tab.browser?.url) this.going = null;
    if (isNew) {
      this.going = null;
      this.typingOver = null;
      this.naming = null;
      this.surface.classList.add("active");
    }
    this.drawToolbar();
    if (isNew) await this.showPage(tab);
  }

  private async showPage(tab: TabDto): Promise<void> {
    const url = tab.browser?.url ?? BLANK;
    if (url === BLANK && !this.live.has(tab.id)) {
      // Nothing to load yet, so no page covers the area.
      this.area.replaceChildren();
      await backend.browserHideAll();
      const problem = await this.problem();
      if (!this.isCurrent(tab.id)) return;
      if (problem) this.explain(problem);
      if (this.hooks.mayTakeFocus()) this.focusAddress();
      return;
    }
    await this.load(tab, url);
  }

  /** Shows the tab's page, creating it at `url` if it has none. */
  private async load(tab: TabDto, url: string): Promise<void> {
    // The area has its final size only after layout.
    await new Promise(requestAnimationFrame);
    if (!this.isCurrent(tab.id)) return;
    this.area.replaceChildren();
    // The system's question may be behind the window.
    const waiting = window.setTimeout(() => {
      if (this.isCurrent(tab.id)) this.explain(`Unlock ${KEYRING.name} to use your saved logins.`);
    }, KEYRING_MS);
    try {
      const problem = this.live.has(tab.id) ? null : await this.problem();
      window.clearTimeout(waiting);
      if (!this.isCurrent(tab.id)) return;
      this.area.replaceChildren();
      if (problem) throw problem;
      this.lastArea = "";
      await backend.browserShow(tab.id, url, tab.browser?.profile_id ?? "", this.areaRect());
      this.live.add(tab.id);
      if (this.isCurrent(tab.id) && this.hooks.mayTakeFocus()) await this.focusPage();
    } catch (err) {
      if (!this.isCurrent(tab.id)) return;
      await backend.browserHideAll();
      this.explain(String(err));
    }
  }

  private isCurrent(tabId: string): boolean {
    return this.current?.tab.id === tabId;
  }

  public hideAll(): void {
    if (!this.current) return;
    this.current = null;
    this.cancelFocus();
    this.surface.classList.remove("active");
    void backend.browserHideAll();
  }

  public pruneRemovedTabs(liveIds: Set<string>): void {
    const gone = [...this.live].filter((id) => !liveIds.has(id));
    for (const map of [this.status, this.notices, this.zooms, this.icons]) {
      for (const id of map.keys()) if (!liveIds.has(id)) map.delete(id);
    }
    if (this.current && !liveIds.has(this.current.tab.id)) this.hideAll();
    if (gone.length === 0) return;
    gone.forEach((id) => this.live.delete(id));
    void backend.browserRetain([...liveIds]);
  }

  private areaRect() {
    const { left, top, width, height } = this.area.getBoundingClientRect();
    return { x: left + this.aside, y: top, w: width, h: height };
  }

  /** Keeps a card of the interface visible, which pages would cover. */
  public makeRoom(card: DOMRect | null): void {
    if (this.live.size === 0) return;
    const { left, top } = this.area.getBoundingClientRect();
    if (isMacPlatform()) {
      // Pages cannot have holes there, so they step aside.
      const isBeside = card && card.left < left + 40;
      const covers = this.current && card && card.bottom > top;
      this.aside = !covers ? 0 : isBeside ? card.right + 4 - left : window.innerWidth;
      this.reportArea();
      return;
    }
    const hole = card && { x: card.left - left, y: card.top - top, w: card.width, h: card.height };
    void backend.browserCutOut(hole).catch(() => {});
  }

  private reportArea(): void {
    const tab = this.current?.tab;
    if (!tab || !this.live.has(tab.id)) return;
    const rect = this.areaRect();
    const key = JSON.stringify(rect);
    if (rect.w === 0 || key === this.lastArea) return;
    this.lastArea = key;
    void backend.browserSetRect(tab.id, rect).catch(() => {});
  }

  // --- Keyboard focus ---

  public async focusPage(): Promise<void> {
    const tab = this.current?.tab;
    if (!tab) return;
    if (this.live.has(tab.id)) await backend.browserFocus(tab.id).catch(() => {});
    else this.focusAddress();
  }

  /** Focuses the page after a click, unless it turns out to be a double-click. */
  public focusPageSoon(): void {
    this.cancelFocus();
    this.focusTimer = window.setTimeout(() => {
      if (this.hooks.mayTakeFocus()) void this.focusPage();
    }, 300);
  }

  private cancelFocus(): void {
    if (this.focusTimer !== null) window.clearTimeout(this.focusTimer);
    this.focusTimer = null;
  }

  /** Brings the keyboard back from a page, for typing in the interface. */
  public takeKeyboard(): void {
    this.cancelFocus();
    if (this.current) void backend.browserFocus(null);
  }

  public focusAddress(): void {
    this.closeNaming();
    this.takeKeyboard();
    this.address.focus();
    this.address.select();
  }

  // --- Toolbar ---

  private bindToolbar(): void {
    const go = (action: "back" | "forward" | "reload" | "stop") => {
      const tab = this.current?.tab;
      if (tab && this.live.has(tab.id)) void backend.browserGo(tab.id, action);
    };
    this.backBtn.addEventListener("click", () => go("back"));
    this.forwardBtn.addEventListener("click", () => go("forward"));
    this.reloadBtn.addEventListener("click", () => go(this.isLoading() ? "stop" : "reload"));

    this.address.addEventListener("input", () => {
      this.typingOver ??= this.shownUrl();
    });
    this.address.addEventListener("keydown", (e) => {
      if (e.key === "Enter") {
        const address = toAddress(this.address.value);
        if (address) void this.go(address);
      } else if (e.key === "Escape") {
        this.typingOver = null;
        this.drawToolbar();
        void this.focusPage();
      }
    });
    this.address.addEventListener("blur", () => {
      // Moving to another program must not lose what was typed.
      if (!document.hasFocus()) return;
      this.typingOver = null;
      this.drawToolbar();
    });
    let selectOnClick = false;
    this.address.addEventListener("mousedown", () => {
      selectOnClick = document.activeElement !== this.address;
    });
    this.address.addEventListener("click", () => {
      if (selectOnClick && this.address.selectionStart === this.address.selectionEnd) {
        this.address.select();
      }
    });

    this.externalBtn.addEventListener("click", () => {
      const url = this.shownUrl();
      if (url) void backend.openExternalUrl(url).catch(() => {});
    });
    this.profileBtn.addEventListener("click", () => void this.showProfileMenu());

    this.namingForm.addEventListener("submit", (e) => {
      e.preventDefault();
      void this.saveName();
    });
    this.nameInput.addEventListener("keydown", (e) => {
      e.stopPropagation();
      if (e.key === "Escape") this.cancelNaming();
    });
    this.surface
      .querySelector(".browser-cancel")!
      .addEventListener("click", () => this.cancelNaming());
  }

  private isLoading(): boolean {
    return Boolean(this.current && this.status.get(this.current.tab.id)?.loading);
  }

  /** The address the toolbar shows; empty for a new tab. */
  private shownUrl(): string {
    const url = this.going?.to ?? this.current?.tab.browser?.url ?? BLANK;
    return url === BLANK ? "" : url;
  }

  private async go(address: string): Promise<void> {
    const tab = this.current?.tab;
    if (!tab?.browser) return;
    this.typingOver = null;
    this.going = { from: tab.browser.url, to: address };
    this.drawToolbar();
    if (!this.live.has(tab.id)) {
      await this.load(tab, address);
      return;
    }
    try {
      await backend.browserNavigate(tab.id, address);
      await this.focusPage();
    } catch (err) {
      this.going = null;
      this.notice(tab.id, String(err));
    }
  }

  private drawToolbar(): void {
    const tab = this.current?.tab;
    if (!tab?.browser) return;
    const url = this.shownUrl();
    const typing =
      this.typingOver !== null &&
      (this.typingOver === url ||
        (document.hasFocus() && document.activeElement === this.address));
    if (!typing) {
      this.typingOver = null;
      if (this.address.value !== url) this.address.value = url;
    }

    const isLive = this.live.has(tab.id);
    const status = this.status.get(tab.id);
    this.backBtn.disabled = !isLive || status?.can_go_back === false;
    this.forwardBtn.disabled = !isLive || status?.can_go_forward === false;
    this.reloadBtn.disabled = !isLive;
    const reload = status?.loading ? "Stop" : "Reload";
    if (this.reloadBtn.title !== reload) {
      this.reloadBtn.title = reload;
      this.reloadBtn.setAttribute("aria-label", reload);
      this.reloadBtn.innerHTML = status?.loading ? STOP : RELOAD;
    }
    this.externalBtn.disabled = !url;

    const profile = this.profile(tab.browser.profile_id);
    const label = this.profileBtn.querySelector("span")!;
    const name = profile?.name ?? "Deleted profile";
    // Leaving the address bar redraws the toolbar in the middle of a click.
    // Replacing what is under the mouse then would cancel the click.
    if (label.textContent !== name) label.textContent = name;
    setProfileColor(this.profileBtn, profile);

    this.tools.hidden = this.naming !== null;
    this.profileBtn.hidden = this.externalBtn.hidden = this.naming !== null;
    this.namingForm.hidden = this.naming === null;
    this.drawNotice(tab.id);
  }

  private notice(tabId: string, text: string): void {
    this.notices.set(tabId, text);
    if (this.isCurrent(tabId)) this.drawNotice(tabId);
  }

  /** Shows a tab's message for a few seconds from when it is first visible. */
  private drawNotice(tabId: string): void {
    const text = this.notices.get(tabId) ?? "";
    if (this.noticeEl.textContent === text) return;
    this.noticeEl.textContent = this.noticeEl.title = text;
    if (this.noticeTimer !== null) window.clearTimeout(this.noticeTimer);
    this.noticeTimer = null;
    if (!text) return;
    this.noticeTimer = window.setTimeout(() => {
      this.notices.delete(tabId);
      this.noticeTimer = null;
      this.noticeEl.textContent = this.noticeEl.title = "";
    }, NOTICE_MS);
  }

  /** Fills the empty page area with the reason there is no page. */
  private explain(reason: string): void {
    const box = document.createElement("div");
    box.className = "browser-message";
    const text = document.createElement("p");
    box.appendChild(text);
    if (reason === "missing-profile") {
      text.textContent = "This tab's profile was deleted.";
      const row = document.createElement("div");
      for (const profile of this.profiles) {
        const button = document.createElement("button");
        button.className = "button";
        button.textContent = `Open in ${profile.name}`;
        button.addEventListener("click", () => void this.moveTo(profile.id));
        row.appendChild(button);
      }
      box.appendChild(row);
    } else {
      text.textContent = reason;
    }
    this.area.replaceChildren(box);
  }

  public zoom(delta: 1 | -1 | "reset"): void {
    const tab = this.current?.tab;
    if (!tab || !this.live.has(tab.id)) return;
    const now = this.zooms.get(tab.id) ?? 1;
    const at = ZOOM_STEPS.indexOf(now) + (delta === "reset" ? 0 : delta);
    const next = delta === "reset" ? 1 : ZOOM_STEPS[Math.max(0, Math.min(at, ZOOM_STEPS.length - 1))];
    this.zooms.set(tab.id, next);
    void backend.browserZoom(tab.id, next);
    this.notice(tab.id, `${Math.round(next * 100)}%`);
  }

  // --- Changing profiles ---

  private async showProfileMenu(): Promise<void> {
    const tab = this.current?.tab;
    if (!tab?.browser) return;
    const profile = this.profile(tab.browser.profile_id);
    const fixed = !profile || profile === this.profiles[0];
    await showMenu(
      [
        ...this.profiles.map((p) => ({
          text: p.name,
          checked: p === profile,
          action: () => {
            if (p !== profile) void this.moveTo(p.id);
          },
        })),
        { item: "Separator" as const },
        { text: "New Profile…", action: () => this.startNaming(null) },
        { text: "Rename Profile…", enabled: !fixed, action: () => this.startNaming(profile) },
        {
          text: "Delete Profile…",
          enabled: !fixed,
          action: () => {
            if (profile) void this.deleteProfile(profile);
          },
        },
        ...(this.encrypted
          ? []
          : [
              { item: "Separator" as const },
              { text: `Logins are not encrypted: ${KEYRING.missing}`, enabled: false },
            ]),
      ],
      this.profileBtn,
    );
  }

  /** Reopens the current address in another profile. A page cannot change its
   * logins once it exists, so a new tab replaces the old one. */
  private async moveTo(profileId: string): Promise<void> {
    if (!this.current?.tab.browser) return;
    const { ws, tab } = this.current;
    try {
      const url = this.shownUrl() || BLANK;
      const moved = await backend.openBrowserTab({
        workspaceId: ws.id,
        sourceTabId: tab.id,
        url,
        profileId,
        reuse: false,
      });
      if (tab.browser?.renamed) await backend.renameTab(moved.id, tab.name);
      await backend.closeTab(tab.id);
    } catch (err) {
      void backend.showMessage(String(err));
    }
  }

  private startNaming(profile: BrowserProfile | null): void {
    this.naming = { profile };
    this.namingForm.querySelector('[data-id="naming-label"]')!.textContent = profile
      ? "Rename profile"
      : "New profile";
    this.namingForm.querySelector(".browser-save")!.textContent = profile ? "Save" : "Create";
    this.nameInput.value = profile?.name ?? "";
    this.drawToolbar();
    this.takeKeyboard();
    this.nameInput.focus();
    this.nameInput.select();
  }

  private closeNaming(): void {
    this.naming = null;
    this.drawToolbar();
  }

  private cancelNaming(): void {
    this.closeNaming();
    void this.focusPage();
  }

  private async saveName(): Promise<void> {
    const tabId = this.current?.tab.id;
    if (!this.naming || !tabId) return;
    const { profile } = this.naming;
    try {
      if (profile) {
        await backend.browserProfileRename(profile.id, this.nameInput.value);
        await this.loadProfiles();
        this.cancelNaming();
      } else {
        const created = await backend.browserProfileCreate(this.nameInput.value);
        await this.loadProfiles();
        this.closeNaming();
        if (this.isCurrent(tabId)) await this.moveTo(created.id);
      }
    } catch (err) {
      this.notice(tabId, String(err));
      this.nameInput.focus();
    }
  }

  private async deleteProfile(profile: BrowserProfile): Promise<void> {
    const uses = (tab: TabDto) => tab.browser?.profile_id === profile.id;
    const count = this.hooks.getState().workspaces.flatMap((ws) => ws.tabs.filter(uses)).length;
    const tabs = count === 1 ? "1 tab" : `${count} tabs`;
    const question = `Delete profile "${profile.name}"? This closes ${tabs} and removes its logins.`;
    if (!(await backend.confirmMessage(question, "Delete"))) return;

    // Tabs may have changed while the question was open.
    const { workspaces, active_workspace_id: activeId } = this.hooks.getState();
    try {
      for (const ws of workspaces) {
        if (ws.browser_profile_id === profile.id) {
          await backend.setWorkspaceBrowserProfile(ws.id, null);
        }
        // Closing a workspace's last tab removes the workspace, so give it a terminal first.
        if (ws.tabs.length > 0 && ws.tabs.every(uses)) await backend.createTab(ws.id);
        for (const tab of ws.tabs.filter(uses)) await backend.closeTab(tab.id);
      }
      await backend.browserProfileDelete(profile.id);
    } catch (err) {
      void backend.showMessage(String(err));
    }
    if (activeId) await backend.selectWorkspace(activeId).catch(() => {});
    await this.loadProfiles();
  }
}

/** Colours an element for its profile. The built-in one has no colour. */
export function setProfileColor(el: HTMLElement, profile: BrowserProfile | null): void {
  el.classList.toggle("has-profile", Boolean(profile?.color));
  el.style.setProperty("--profile", profile?.color || null);
}
