import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { AttentionCard, attentionItems, countMarks, strongestMark, type Mark } from "./attention";
import { backend, run } from "./backend";
import { BrowserManager, globeIcon, setProfileColor } from "./browserManager";
import { h, icon } from "./dom";
import { LaptopPanel } from "./laptopPanel";
import { showMenu, type MenuItems } from "./menu";
import {
  allWorkspaces,
  collectAllTabIds,
  getActiveTab,
  getActiveWorkspace,
  getAdjacentTabId,
  getAdjacentWorkspaceId,
  getWorkspaceSubtitle,
  isFar,
  isMacPlatform,
  laptopOf,
  linkTarget,
} from "./state";
import { PhonePanel } from "./phonePanel";
import { PREVIEW_KINDS, isPreviewKind, type PreviewKind } from "./previewKinds";
import { PreviewManager } from "./previewManager";
import { keyPress, matchShortcut, type AppAction } from "./shortcuts";
import { TerminalManager } from "./terminalManager";
import { AGENTS, TabIcons } from "./tabIcons";
import type { BrowserProfile, LaptopDto, ResolvedPreview, ServerEvent, StateSnapshot, TabDto, WorkspaceDto } from "./types";

/** The laptops whose workspaces are folded away. */
const FOLDED_KEY = "folded-laptops";

export class TabmuxApp {
  private state: StateSnapshot = { active_workspace_id: null, workspaces: [] };
  private sidebarCollapsed = false;
  private editingWorkspaceId: string | null = null;
  private editingTabId: string | null = null;
  private itemPressed = false;
  private listsOutdated = false;
  private readonly isMac = isMacPlatform();

  private readonly root: HTMLElement;
  private readonly sidebarEl: HTMLElement;
  private readonly workspaceListEl: HTMLElement;
  private readonly tabListEl: HTMLElement;
  private readonly terminalHostEl: HTMLElement;
  private readonly terminals: TerminalManager;
  private readonly previews: PreviewManager;
  private readonly browser: BrowserManager;
  private readonly icons = new TabIcons(() => this.drawLists());
  private readonly attention: AttentionCard;
  private readonly phone: PhonePanel;
  private readonly laptops: LaptopPanel;
  private readonly folded = new Set<string>(loadFolded());
  /** Covers the bottom of a terminal that cannot be used at the moment. */
  private readonly note = h("div", { class: "terminal-note", hidden: true });

  constructor(root: HTMLElement) {
    this.root = root;
    this.root.innerHTML = `
      <div class="shell">
        <aside class="sidebar" id="sidebar">
          <div class="sidebar-header">
            <div class="brand">
              <img class="brand-icon" src="/icon.png" alt="tabmux" width="18" height="18" />
              <span class="brand-name">tabmux</span>
            </div>
            <button class="icon-btn phone-btn-open" id="btn-phone" title="Phone and laptops" aria-label="Phone and laptops" hidden>
              <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" aria-hidden="true">
                <rect x="4" y="1.5" width="8" height="13" rx="1.8"/><path d="M7.2 12h1.6"/>
              </svg>
            </button>
            <button class="icon-btn" id="btn-collapse" title="Toggle Sidebar (${this.isMac ? "⌘B" : "Ctrl+Shift+B"})" aria-label="Toggle Sidebar">
              <svg width="14" height="14" viewBox="0 0 16 16" fill="none">
                <rect x="2" y="2.5" width="12" height="11" rx="2" stroke="currentColor" stroke-width="1.4"/>
                <line x1="6" y1="2.5" x2="6" y2="13.5" stroke="currentColor" stroke-width="1.4"/>
              </svg>
            </button>
          </div>
          <div class="workspace-list" id="workspace-list"></div>
          <div class="sidebar-footer">
            <button class="footer-btn primary" id="btn-new-ws" title="New Workspace (${this.isMac ? "⌘⇧N" : "Ctrl+Shift+N"})">
              <span>+ Workspace</span>
            </button>
            <button class="footer-btn restart" id="btn-restart" title="Restart UI while keeping all live shells & agents running (closing the window saves & stops everything)">
              <svg width="12" height="12" viewBox="0 0 16 16" fill="none" aria-hidden="true">
                <path d="M13.5 8a5.5 5.5 0 1 1-1.4-3.67M13.5 2.5v3h-3" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>
              </svg>
              <span>Restart</span>
            </button>
          </div>
        </aside>

        <main class="main-pane">
          <header class="tabbar">
            <button class="icon-btn expand-btn" id="btn-expand" title="Show Sidebar" aria-label="Show Sidebar">
              <svg width="14" height="14" viewBox="0 0 16 16" fill="none">
                <rect x="2" y="2.5" width="12" height="11" rx="2" stroke="currentColor" stroke-width="1.4"/>
                <line x1="6" y1="2.5" x2="6" y2="13.5" stroke="currentColor" stroke-width="1.4"/>
              </svg>
            </button>
            <span class="where" id="where" hidden></span>
            <div class="tab-list" id="tab-list"></div>
            <button class="icon-btn new-tab-btn" id="btn-new-tab" title="New Tab (${this.isMac ? "⌘T" : "Ctrl+Shift+T"})" aria-label="New Tab">+</button>
            <button class="icon-btn" id="btn-new-browser" title="New Browser Tab (${this.isMac ? "⌘L" : "Ctrl+Shift+L"}). Right-click to pick a profile" aria-label="New Browser Tab">${globeIcon(14)}</button>
          </header>
          <section class="terminal-host" id="terminal-host"></section>
        </main>
      </div>
    `;

    this.sidebarEl = this.root.querySelector("#sidebar")!;
    this.workspaceListEl = this.root.querySelector("#workspace-list")!;
    this.tabListEl = this.root.querySelector("#tab-list")!;
    this.terminalHostEl = this.root.querySelector("#terminal-host")!;
    this.attention = new AttentionCard(this.root, this.workspaceListEl, {
      items: (id) => {
        const ws = allWorkspaces(this.state).find((w) => w.id === id);
        return ws ? attentionItems(this.state, ws) : [];
      },
      icon: (tab) => this.tabIcon(tab, "card"),
      open: (workspaceId, tabId) => void backend.selectTab(workspaceId, tabId),
      mayOpen: () => !this.phone.isOpen && !this.laptops.isOpen,
      placed: (card) => this.browser.makeRoom(card),
    });
    this.phone = new PhonePanel(this.root, this.root.querySelector("#btn-phone")!, {
      placed: (panel) => this.browser.makeRoom(panel),
      opened: () => {
        this.attention.close();
        this.laptops.close();
      },
      closed: () => { if (!this.isRenaming()) this.focusContent(); },
    });
    this.laptops = new LaptopPanel(this.root, {
      row: (id) => this.laptopRow(id)?.getBoundingClientRect() ?? null,
      placed: (panel) => this.browser.makeRoom(panel),
      opened: () => this.attention.close(),
      closed: () => { if (!this.isRenaming()) this.focusContent(); },
    });
    this.previews = new PreviewManager(this.terminalHostEl, (...file) => this.openPreview(...file));
    this.browser = new BrowserManager(this.terminalHostEl, {
      getState: () => this.state,
      onMarksChanged: () => this.drawLists(),
      mayTakeFocus: () => !this.isRenaming(),
    });
    this.terminals = new TerminalManager(this.terminalHostEl, {
      getTabContext: (tabId) => {
        const ws = allWorkspaces(this.state).find((w) => w.tabs.some((t) => t.id === tabId));
        const tab = ws?.tabs.find((t) => t.id === tabId);
        if (!ws || !tab) return null;
        const laptop = laptopOf(this.state, ws.id);
        if (laptop && !laptop.shows_files) return null;
        return { workspaceId: ws.id, cwd: tab.cwd, laptopId: laptop?.id ?? null };
      },
      onOpenPreview: (ctx, sourceTabId, resolved) => {
        void this.openPreview(ctx.workspaceId, sourceTabId, resolved);
      },
      onOpenUrl: (tabId, url) => void this.openLink(tabId, url),
      mayTakeFocus: () => !this.isRenaming(),
    });

    this.terminalHostEl.append(this.note);
    this.bindStaticControls();
    this.bindItemPresses();
    this.bindKeyboardShortcuts();
  }

  public async start(): Promise<void> {
    try {
      const initial = await backend.connectStream((event) => this.handleEvent(event));
      this.applyState(initial);
      if (initial.phone) await this.reportFocus();
      // Also loads the profile colours and site icons that tabs and workspaces show.
      if (initial.supports_browser_tabs) await this.browser.problem();
    } catch (err) {
      this.terminalHostEl.innerHTML = `
        <div class="error-banner">
          Failed to connect to <code>tabmuxd</code>: ${escapeHtml(String(err))}
        </div>
      `;
    }
  }

  private handleEvent(event: ServerEvent): void {
    switch (event.type) {
      case "state_changed":
        this.applyState(event.state);
        break;
      case "tab_output":
        this.terminals.writeOutput(event.tab_id, new Uint8Array(event.data));
        break;
      case "tab_picture": {
        this.terminals.drawPicture(event.tab_id, event);
        const tabs = allWorkspaces(this.state).flatMap((ws) => ws.tabs);
        const code = tabs.find((t) => t.id === event.tab_id)?.exited_code;
        if (code != null) this.terminals.markExited(event.tab_id, code);
        break;
      }
      case "tab_exited":
        this.terminals.markExited(event.tab_id, event.code);
        break;
    }
  }

  private applyState(next: StateSnapshot): void {
    const ended = new Set(allWorkspaces(this.state).flatMap((ws) => ws.tabs).filter((t) => t.exited_code != null).map((t) => t.id));
    this.state = next;
    const tabs = allWorkspaces(next).flatMap((ws) => ws.tabs);
    const liveIds = collectAllTabIds(next);
    this.terminals.pruneRemovedTabs(liveIds);
    this.previews.pruneRemovedTabs(liveIds);
    this.browser.pruneRemovedTabs(liveIds);
    this.icons.prune(liveIds);
    this.phone.update(next.phone ?? null);
    this.terminals.setSizes(tabs);
    // Somebody may have started a new shell on the other laptop.
    for (const tab of tabs) {
      if (tab.exited_code == null && ended.has(tab.id) && this.terminals.hasExited(tab.id)) this.terminals.markRestarted(tab.id);
    }
    const activeWs = getActiveWorkspace(this.state);
    // Stop renaming what is gone or no longer listed.
    if (!activeWs?.tabs.some((t) => t.id === this.editingTabId)) this.editingTabId = null;
    if (!allWorkspaces(next).some((w) => w.id === this.editingWorkspaceId)) this.editingWorkspaceId = null;
    this.drawLists();
    this.laptops.update(next.laptops ?? []);

    const activeTab = getActiveTab(activeWs);
    this.showNote(activeWs, activeTab);
    if (activeWs && activeTab) {
      // Pages cover the interface, so hide them before anything else shows.
      if (activeTab.kind !== "browser") this.browser.hideAll();
      if (isPreviewTab(activeTab)) {
        this.terminals.hideAll();
        void this.previews.showTab(activeWs.id, activeTab);
      } else if (activeTab.kind === "browser") {
        this.terminals.hideAll();
        this.previews.hideAll();
        void this.browser.showTab(activeWs, activeTab);
      } else {
        this.previews.hideAll();
        void this.terminals.showTab(activeTab.id);
      }
    } else {
      // Everything in a workspace on another laptop can be something else than a terminal.
      this.browser.hideAll();
      this.previews.hideAll();
      this.terminals.hideAll();
    }
  }

  /** Says why nothing happens in the terminal of another laptop. */
  private showNote(ws: WorkspaceDto | null, tab: TabDto | null): void {
    const laptop = ws && laptopOf(this.state, ws.id);
    const isAway = laptop != null && isAwayFrom(laptop);
    this.terminalHostEl.classList.toggle("away", isAway);
    this.note.hidden = !laptop || (!isAway && tab !== null);
    if (!laptop || this.note.hidden) return;
    const [first, rest] = laptop.status === "asleep"
      ? [`${laptop.name} is asleep.`, " Its agents pause until it wakes up."]
      : isAway
        ? [`tabmux is closed on ${laptop.name}.`, " Open it there to go on."]
        : ["No terminals in here.", " Press + to open one."];
    this.note.replaceChildren(h("b", {}, first), rest);
  }

  /** Marks of finished agents only go once the user can have seen them. */
  private async reportFocus(): Promise<void> {
    const appWindow = getCurrentWindow();
    await appWindow.onFocusChanged(({ payload }) => void backend.setWindowFocus(payload));
    await backend.setWindowFocus(await appWindow.isFocused());
  }

  private isRenaming(): boolean {
    return this.editingWorkspaceId !== null || this.editingTabId !== null;
  }

  /** Draws the workspaces and tabs again. Pages change their titles at any time, and
   * replacing an item then would lose the name being typed or the click being made
   * on it. So this waits until both are finished. */
  private drawLists(): void {
    this.listsOutdated = this.itemPressed || this.isRenaming();
    if (this.listsOutdated) return;
    this.renderWorkspaces();
    this.renderTabs();
    this.attention.refresh();
  }

  private bindItemPresses(): void {
    for (const list of [this.workspaceListEl, this.tabListEl, this.attention.element]) {
      // Capture: this must be known before a name field loses the keyboard.
      list.addEventListener("mousedown", (ev) => { this.itemPressed = ev.button === 0; }, true);
    }
    const released = () => {
      // The click itself comes right after this event.
      window.setTimeout(() => {
        this.itemPressed = false;
        if (this.listsOutdated) this.drawLists();
      });
    };
    window.addEventListener("mouseup", released);
    window.addEventListener("blur", released);
  }

  /** Opens an empty browser tab, in the workspace's profile unless one is given.
   * The current tab's profile never applies. */
  private async openBrowserTab(ws: WorkspaceDto, profileId?: string): Promise<void> {
    // Pages open on this laptop only.
    if (isFar(ws.id)) return;
    try {
      const problem = await this.browser.problem();
      if (problem) {
        await backend.showMessage(problem);
        return;
      }
      await backend.openBrowserTab({
        workspaceId: ws.id,
        sourceTabId: null,
        url: "about:blank",
        profileId: profileId ?? this.browser.workspaceProfileId(ws),
        reuse: false,
      });
    } catch (err) {
      void backend.showMessage(String(err));
    }
  }

  /** Opens a link clicked in a terminal, or shows the tab that has it open. */
  private async openLink(tabId: string, url: string): Promise<void> {
    const ws = this.state.workspaces.find((w) => w.tabs.some((t) => t.id === tabId));
    try {
      const available = (await this.browser.problem()) === null;
      if (ws && linkTarget(this.state, available) === "tab") {
        await backend.openBrowserTab({
          workspaceId: ws.id,
          sourceTabId: tabId,
          url,
          profileId: this.browser.workspaceProfileId(ws),
          reuse: true,
        });
        return;
      }
    } catch {
      // Fall through: a link should always open somewhere.
    }
    void backend.openExternalUrl(url).catch(() => {});
  }

  /** Opens a file in a tab beside another one. */
  private async openPreview(workspaceId: string, sourceTabId: string, file: ResolvedPreview): Promise<void> {
    // A daemon that does not know them would end the connection, and this window with it.
    if (file.kind === "image" && !this.state.supports_images) {
      await backend.showMessage("Save your work, fully quit tabmux and open it again to see images.");
      return;
    }
    await backend.openPreviewTab(workspaceId, sourceTabId, file)
      .catch((err) => backend.showMessage(String(err)));
  }

  /** Gives the keyboard back to the active tab. */
  private focusContent(): void {
    if (getActiveTab(getActiveWorkspace(this.state))?.kind === "browser") {
      this.browser.focusPageSoon();
    } else {
      this.terminals.focusActive();
    }
  }

  private startRename(target: { workspaceId: string } | { tabId: string }): void {
    this.browser.takeKeyboard();
    if ("tabId" in target) {
      this.editingTabId = target.tabId;
      this.renderTabs();
    } else {
      this.editingWorkspaceId = target.workspaceId;
      this.renderWorkspaces();
    }
  }

  private async chooseFolder(ws?: WorkspaceDto): Promise<void> {
    if (!this.state.supports_workspace_folders) {
      void backend.showMessage("Fully quit and reopen Tabmux to enable workspace folders with the updated daemon.");
      return;
    }
    try {
      const folder = await backend.pickWorkspaceFolder(ws?.folder ?? getActiveTab(ws ?? null)?.cwd);
      if (!folder) return;
      if (ws) {
        await backend.setWorkspaceFolder(ws.id, folder);
      } else {
        await backend.createWorkspace(folder.split("/").pop() || "/", folder);
      }
    } catch (err) {
      void backend.showMessage(String(err));
    }
  }

  private renderWorkspaces(): void {
    const activeWs = getActiveWorkspace(this.state);
    this.workspaceListEl.innerHTML = "";
    // With the sidebar hidden, its button is all that can show a mark.
    this.root.querySelector<HTMLElement>("#btn-expand")!.dataset.mark = strongestMark(this.state) ?? "";

    let number = 0;
    const list = (workspaces: WorkspaceDto[], laptop: LaptopDto | null) =>
      this.workspaceListEl.append(...workspaces.map((ws) => this.workspaceItem(ws, ++number, activeWs, laptop)));
    list(this.state.workspaces, null);
    for (const laptop of this.state.laptops ?? []) {
      if (["found", "asking", "too_old"].includes(laptop.status)) {
        this.workspaceListEl.append(this.laptopToConnect(laptop));
        continue;
      }
      this.workspaceListEl.append(this.laptopHeading(laptop, activeWs));
      if (!this.folded.has(laptop.id)) list(laptop.workspaces, laptop);
    }
  }

  private laptopRow(id: string): HTMLElement | undefined {
    return [...this.workspaceListEl.querySelectorAll<HTMLElement>("[data-laptop]")].find((row) => row.dataset.laptop === id);
  }

  private laptopToConnect(laptop: LaptopDto): HTMLElement {
    const text = {
      found: `Connect ${laptop.name}`,
      asking: `Waiting for ${laptop.name}…`,
      too_old: `Update tabmux on ${laptop.name}`,
    }[laptop.status as "found" | "asking" | "too_old"];
    const row = h("button", { class: "laptop-connect", "data-laptop": laptop.id }, laptopIcon(), h("span", {}, text));
    row.addEventListener("click", () => {
      if (laptop.status === "too_old") {
        void backend.showMessage(`${laptop.name} has an older version of tabmux. Update it there, and then you can connect it here.`);
      } else {
        this.laptops.connect(laptop);
      }
    });
    return row;
  }

  /** The name of another laptop above its workspaces. */
  private laptopHeading(laptop: LaptopDto, activeWs: WorkspaceDto | null): HTMLElement {
    const isFolded = this.folded.has(laptop.id);
    const isAway = isAwayFrom(laptop);
    const holdsActive = isFolded && laptop.workspaces.some((ws) => ws.id === activeWs?.id);
    const marks = isFolded && countMarks(laptop.workspaces.flatMap((ws) => attentionItems(this.state, ws)));
    const status = { asleep: "asleep", closed: "closed", connecting: "connecting…" }[laptop.status as string];
    const add = h("button", { class: "icon-btn", title: `New Workspace on ${laptop.name}`, "aria-label": `New Workspace on ${laptop.name}` }, "+");
    add.addEventListener("click", (ev) => {
      ev.stopPropagation();
      this.laptops.chooseFolder(laptop);
    });
    const row = h("div", {
      class: `laptop${isFolded ? " folded" : ""}${isAway ? " away" : ""}${holdsActive ? " active" : ""}`,
      "data-laptop": laptop.id,
      title: `${isFolded ? "Show" : "Hide"} the workspaces on ${laptop.name}`,
    }, icon("chevron", 2.6), h("b", {}, laptop.name), h("i", {}), status && h("small", {}, status), marks, !isAway && add);
    row.addEventListener("click", () => {
      if (!this.folded.delete(laptop.id)) this.folded.add(laptop.id);
      saveFolded(this.folded);
      this.drawLists();
      this.focusContent();
    });
    row.addEventListener("contextmenu", (ev) => {
      ev.preventDefault();
      const disconnect = async () => {
        const question = `Disconnect ${laptop.name}? The two laptops no longer see each other's terminals. What runs there goes on.`;
        if (await backend.confirmMessage(question, "Disconnect")) await backend.forgetLaptop(laptop.id);
      };
      void showMenu([
        ...(isAway ? [] : [{ text: "New Workspace…", action: () => this.laptops.chooseFolder(laptop) }, { item: "Separator" as const }]),
        { text: `Disconnect ${laptop.name}…`, action: () => run(disconnect()) },
      ]);
    });
    return row;
  }

  /** `laptop` is the one it is on, if that is another one. */
  private workspaceItem(ws: WorkspaceDto, number: number, activeWs: WorkspaceDto | null, laptop: LaptopDto | null): HTMLElement {
    const isActive = activeWs?.id === ws.id;
    const isAway = laptop !== null && isAwayFrom(laptop);
    const activeTab = getActiveTab(ws);
    const item = document.createElement("div");
    item.className = `ws-item${isActive ? " active" : ""}${isAway ? " away" : ""}`;

    if (this.editingWorkspaceId === ws.id) {
      const input = document.createElement("input");
      input.className = "inline-rename";
      input.value = ws.name;
      let committed = false;
      const commit = () => {
        if (committed || this.editingWorkspaceId !== ws.id) return;
        committed = true;
        const val = input.value.trim();
        this.editingWorkspaceId = null;
        if (val && val !== ws.name) {
          run(backend.renameWorkspace(ws.id, val).finally(() => this.drawLists()));
        } else {
          this.drawLists();
        }
        this.focusContent();
      };
      input.addEventListener("keydown", (e) => {
        e.stopPropagation();
        if (e.key === "Enter") commit();
        if (e.key === "Escape") {
          committed = true;
          this.editingWorkspaceId = null;
          this.drawLists();
          this.focusContent();
        }
      });
      input.addEventListener("blur", commit);
      item.appendChild(input);
      requestAnimationFrame(() => {
        input.focus();
        input.select();
      });
    } else {
      const main = document.createElement("div");
      main.className = "ws-content";

      const top = document.createElement("div");
      top.className = "ws-title-row";

      const title = document.createElement("span");
      title.className = "ws-title";
      title.textContent = ws.name;
      top.appendChild(title);

      const preferred = laptop ? null : this.browser.profile(ws.browser_profile_id);
      if (preferred?.color) top.appendChild(profileDot(preferred));

      if (number <= 9) {
        const badge = document.createElement("span");
        badge.className = "ws-shortcut";
        badge.textContent = `${number}`;
        top.appendChild(badge);
      }

      const sub = document.createElement("div");
      sub.className = "ws-subtitle";
      if (activeTab && isPreviewTab(activeTab)) {
        const dot = document.createElement("span");
        dot.className = `preview-dot ${PREVIEW_KINDS[activeTab.kind].style}`;
        dot.title = `${PREVIEW_KINDS[activeTab.kind].name} preview`;
        sub.appendChild(dot);
      } else if (activeTab) {
        const icon = this.tabIcon(activeTab, "sidebar");
        if (icon) sub.appendChild(icon);
      }
      const subText = document.createElement("span");
      subText.className = "ws-subtitle-text";
      subText.textContent = getWorkspaceSubtitle(ws);
      sub.appendChild(subText);
      const marks = this.attention.marks(ws);
      if (marks) sub.appendChild(marks);

      main.appendChild(top);
      main.appendChild(sub);

      const closeBtn = document.createElement("button");
      closeBtn.className = "item-close";
      closeBtn.title = "Close Workspace";
      closeBtn.textContent = "×";
      closeBtn.addEventListener("click", (e) => {
        e.stopPropagation();
        void backend.closeWorkspace(ws.id);
      });

      const folderBtn = document.createElement("button");
      folderBtn.className = "item-close workspace-folder";
      folderBtn.title = ws.folder ? `Change workspace folder — ${ws.folder}` : "Set workspace folder";
      folderBtn.setAttribute("aria-label", folderBtn.title);
      folderBtn.innerHTML = `<svg width="15" height="15" viewBox="0 0 16 16" fill="none" aria-hidden="true">
        <path d="M2 3h4l2 2h6v8H2Z" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round"/>
      </svg>`;
      folderBtn.addEventListener("click", (e) => {
        e.stopPropagation();
        void this.chooseFolder(ws);
      });
      item.addEventListener("contextmenu", (e) => {
        e.preventDefault();
        if (isAway) return;
        if (laptop) {
          void showMenu([
            { text: `New Tab on ${laptop.name}`, action: () => run(backend.createTab(ws.id)) },
            { text: "Rename Workspace", action: () => this.startRename({ workspaceId: ws.id }) },
            { item: "Separator" },
            { text: `Close Workspace on ${laptop.name}`, action: () => run(backend.closeWorkspace(ws.id)) },
          ]);
          return;
        }
        void showMenu([
          { text: "New Tab", action: () => void backend.createTab(ws.id) },
          { text: "New Browser Tab", action: () => void this.openBrowserTab(ws) },
          ...this.profileChoices(ws),
          { item: "Separator" },
          { text: ws.folder ? "Change Folder…" : "Set Folder…", action: () => void this.chooseFolder(ws) },
          { text: "Rename Workspace", action: () => this.startRename({ workspaceId: ws.id }) },
          { item: "Separator" },
          { text: "Close Workspace", action: () => void backend.closeWorkspace(ws.id) },
        ]);
      });

      item.appendChild(main);
      // On another laptop, its menu does the same, and names that laptop.
      if (!laptop) item.append(folderBtn, closeBtn);

      item.addEventListener("click", () => {
        if (activeWs?.id !== ws.id) {
          void backend.selectWorkspace(ws.id);
        } else {
          this.focusContent();
        }
      });

      item.addEventListener("dblclick", (e) => {
        e.stopPropagation();
        if (!isAway) this.startRename({ workspaceId: ws.id });
      });
    }
    return item;
  }

  private renderTabs(): void {
    const activeWs = getActiveWorkspace(this.state);
    const activeTab = getActiveTab(activeWs);
    this.tabListEl.innerHTML = "";
    if (!activeWs) return;
    const laptop = laptopOf(this.state, activeWs.id);
    const isAway = laptop !== null && isAwayFrom(laptop);
    this.showWhere(laptop);
    this.root.querySelector<HTMLElement>("#btn-new-browser")!.hidden = laptop !== null;
    this.root.querySelector<HTMLElement>("#btn-new-tab")!.hidden = isAway;
    const marked = new Map(attentionItems(this.state, activeWs).map((i) => [i.tab.id, i.mark]));

    for (const tab of activeWs.tabs) {
      const isActive = activeTab?.id === tab.id;
      const el = document.createElement("div");
      el.className = `tab-item${isActive ? " active" : ""}${isAway ? " away" : ""}`;

      if (this.editingTabId === tab.id) {
        const input = document.createElement("input");
        input.className = "inline-rename tab-rename";
        input.value = tab.name;
        let committed = false;
        const commit = () => {
          if (committed || this.editingTabId !== tab.id) return;
          committed = true;
          const val = input.value.trim();
          this.editingTabId = null;
          if (val && val !== tab.name) {
            run(backend.renameTab(tab.id, val).finally(() => this.drawLists()));
          } else {
            this.drawLists();
          }
          this.focusContent();
        };
        input.addEventListener("keydown", (e) => {
          e.stopPropagation();
          if (e.key === "Enter") commit();
          if (e.key === "Escape") {
            committed = true;
            this.editingTabId = null;
            this.drawLists();
            this.focusContent();
          }
        });
        input.addEventListener("blur", commit);
        el.appendChild(input);
        requestAnimationFrame(() => {
          input.focus();
          input.select();
        });
      } else {
        if (isPreviewTab(tab)) {
          const pill = document.createElement("span");
          pill.className = `kind-pill ${PREVIEW_KINDS[tab.kind].style}`;
          pill.textContent = PREVIEW_KINDS[tab.kind].short;
          el.appendChild(pill);
        } else {
          const icon = this.tabIcon(tab, "tab");
          const mark = marked.get(tab.id);
          if (mark) el.appendChild(withDot(icon, mark));
          else if (icon) el.appendChild(icon);
        }

        const label = document.createElement("span");
        label.className = "tab-label";
        label.textContent = tab.name;
        label.title = tab.browser?.url ?? tab.file_path ?? tab.cwd;
        if (tab.browser) {
          const profile = this.browser.profile(tab.browser.profile_id);
          setProfileColor(el, profile);
          if (profile?.color) label.title += `\nProfile: ${profile.name}`;
        }
        el.appendChild(label);

        const closeBtn = document.createElement("button");
        closeBtn.className = "item-close tab-close";
        closeBtn.title = "Close Tab";
        closeBtn.textContent = "×";
        closeBtn.addEventListener("click", (e) => {
          e.stopPropagation();
          run(backend.closeTab(tab.id));
        });
        if (!isAway) el.appendChild(closeBtn);

        el.addEventListener("click", () => {
          if (activeTab?.id !== tab.id) {
            void backend.selectTab(activeWs.id, tab.id);
          } else {
            this.focusContent();
          }
        });

        el.addEventListener("contextmenu", (e) => {
          e.preventDefault();
          if (isAway) return;
          const url = tab.browser?.url;
          const items: MenuItems = [
            { text: "Rename Tab", action: () => this.startRename({ tabId: tab.id }) },
            url
              ? { text: "Copy Address", action: () => void backend.writeClipboard(url) }
              : { text: tab.file_path ? "Copy File Path" : "Copy Working Directory",
                  action: async () => {
                    const path = tab.file_path ?? await backend.tabCwd(tab.id);
                    await backend.writeClipboard(path);
                  } },
          ];
          if (this.state.supports_session_binding && !laptop && !isPreviewTab(tab) && !tab.browser &&
              tab.exited_code == null && !this.terminals.hasExited(tab.id)) {
            items.push({
              text: "Save Chat ID from Clipboard",
              action: async () => {
                try {
                  await backend.bindSession(tab.id);
                  void backend.showMessage("Chat ID saved for this agent. If you switch chats, save the new ID.");
                } catch (err) {
                  void backend.showMessage(String(err));
                }
              },
            });
          }
          if (tab.exited_code != null || this.terminals.hasExited(tab.id)) {
            items.push({ text: "Restart Shell", action: () =>
              run(backend.restartTab(tab.id).then(() => this.terminals.markRestarted(tab.id))) });
          }
          items.push({ item: "Separator" }, { text: laptop ? `Close Tab on ${laptop.name}` : "Close Tab", action: () => run(backend.closeTab(tab.id)) });
          void showMenu(items);
        });

        el.addEventListener("dblclick", (e) => {
          e.stopPropagation();
          if (!isAway) this.startRename({ tabId: tab.id });
        });
      }

      this.tabListEl.appendChild(el);
    }
  }

  /** Names the laptop these tabs are on, so that nobody types on the wrong one. */
  private showWhere(laptop: LaptopDto | null): void {
    const where = this.root.querySelector<HTMLElement>("#where")!;
    where.hidden = !laptop;
    if (!laptop) return;
    where.title = `These tabs run on ${laptop.name}`;
    where.classList.toggle("away", isAwayFrom(laptop));
    where.replaceChildren(laptopIcon(), laptop.name);
  }

  /** The logo of a terminal's agent, or the icon of a browser tab's site. */
  private tabIcon(tab: TabDto, place: "tab" | "sidebar" | "card"): HTMLElement | null {
    if (tab.kind === "browser") {
      const src = this.browser.siteIcon(tab.id);
      const image = src && this.icons.image(tab.id, place, src);
      if (image) return image;
      const globe = document.createElement("span");
      globe.className = "tab-globe";
      globe.innerHTML = globeIcon(place === "tab" ? 13 : 11);
      return globe;
    }
    if (!tab.agent) return null;
    const agent = AGENTS[tab.agent.tool];
    const image = agent && this.icons.image(tab.id, place, agent.logo);
    if (image) {
      image.title = image.alt = agent.name;
      return image;
    }
    const dot = document.createElement("span");
    dot.className = "agent-dot";
    dot.title = `${tab.agent.tool} running`;
    return dot;
  }

  /** "Browser Profile ▸" of a workspace's menu, with the current one ticked. */
  private profileChoices(ws: WorkspaceDto): MenuItems {
    const current = this.browser.workspaceProfileId(ws);
    const items = this.browser.allProfiles().map((profile) => ({
      text: profile.name,
      checked: profile.id === current,
      action: () => {
        void backend
          .setWorkspaceBrowserProfile(ws.id, profile.id)
          .catch((err) => backend.showMessage(String(err)));
      },
    }));
    return items.length > 0 ? [{ text: "Browser Profile", items }] : [];
  }

  private toggleSidebar(): void {
    this.sidebarCollapsed = !this.sidebarCollapsed;
    this.sidebarEl.classList.toggle("collapsed", this.sidebarCollapsed);
    this.attention.close();
    this.laptops.close();
    this.phone.place();
    this.root
      .querySelector("#btn-expand")
      ?.classList.toggle("visible", this.sidebarCollapsed);
    this.terminals.scheduleFitActive();
    this.focusContent();
  }

  private bindStaticControls(): void {
    this.root
      .querySelector("#btn-collapse")
      ?.addEventListener("click", () => this.toggleSidebar());
    this.root
      .querySelector("#btn-expand")
      ?.addEventListener("click", () => this.toggleSidebar());
    this.root.querySelector("#btn-new-ws")?.addEventListener("click", () => {
      void this.chooseFolder();
    });
    this.root.querySelector("#btn-new-tab")?.addEventListener("click", () => {
      const ws = getActiveWorkspace(this.state);
      if (ws) run(backend.createTab(ws.id));
    });
    const globe = this.root.querySelector<HTMLElement>("#btn-new-browser")!;
    globe.addEventListener("click", () => {
      const ws = getActiveWorkspace(this.state);
      if (ws) void this.openBrowserTab(ws);
    });
    globe.addEventListener("contextmenu", (e) => {
      e.preventDefault();
      const ws = getActiveWorkspace(this.state);
      if (!ws) return;
      const items = this.browser.allProfiles().map((profile) => ({
        text: `New Browser Tab in ${profile.name}`,
        action: () => void this.openBrowserTab(ws, profile.id),
      }));
      if (items.length > 0) void showMenu(items);
      else void this.openBrowserTab(ws); // Says why it cannot.
    });
    this.root.querySelector("#btn-restart")?.addEventListener("click", () => {
      void backend.restartUi();
    });
  }

  private bindKeyboardShortcuts(): void {
    window.addEventListener("keydown", (ev: KeyboardEvent) => {
      if (this.isRenaming()) return;
      const action = matchShortcut(keyPress(ev), this.isMac);
      if (action && this.runAction(action)) ev.preventDefault();
    });
    // Keys pressed while a web page has the keyboard.
    void listen<AppAction>("app-shortcut", (event) => this.runAction(event.payload));
  }

  /** Runs a shortcut. Returns false when there was nothing for it to act on. */
  private runAction(action: AppAction): boolean {
    const ws = getActiveWorkspace(this.state);
    const tab = getActiveTab(ws);
    switch (action) {
      case "new-tab":
        if (ws) run(backend.createTab(ws.id));
        return true;
      case "close-tab":
        if (tab) run(backend.closeTab(tab.id));
        return true;
      case "new-workspace":
        void this.chooseFolder();
        return true;
      case "rename-workspace":
        if (ws) this.startRename({ workspaceId: ws.id });
        return true;
      case "rename-tab":
        if (tab) this.startRename({ tabId: tab.id });
        return true;
      case "toggle-sidebar":
        this.toggleSidebar();
        return true;
      case "full-quit":
        // Saves everything and stops the daemon.
        void backend.fullQuit();
        return true;
      case "address-bar":
        if (tab?.kind === "browser") this.browser.focusAddress();
        else if (ws) void this.openBrowserTab(ws);
        return true;
      case "next-workspace":
      case "prev-workspace": {
        const id = getAdjacentWorkspaceId(this.state, action === "next-workspace" ? 1 : -1, this.folded);
        if (id) void backend.selectWorkspace(id);
        return true;
      }
      case "next-tab":
      case "prev-tab": {
        const id = getAdjacentTabId(ws, action === "next-tab" ? 1 : -1);
        if (ws && id) void backend.selectTab(ws.id, id);
        return true;
      }
      case "zoom-in":
        if (tab?.kind === "browser") this.browser.zoom(1);
        else this.terminals.adjustFontSize(1);
        return true;
      case "zoom-out":
        if (tab?.kind === "browser") this.browser.zoom(-1);
        else this.terminals.adjustFontSize(-1);
        return true;
      case "zoom-reset":
        if (tab?.kind === "browser") this.browser.zoom("reset");
        else this.terminals.adjustFontSize("reset");
        return true;
      default: {
        const target = allWorkspaces(this.state, this.folded)[Number(action.slice("workspace-".length)) - 1];
        if (target) void backend.selectWorkspace(target.id);
        return Boolean(target);
      }
    }
  }
}

/** Whether nothing can be done there at the moment. */
function isAwayFrom(laptop: LaptopDto): boolean {
  return laptop.status !== "open";
}

function laptopIcon(): SVGSVGElement {
  return icon("laptop", 2);
}

function loadFolded(): string[] {
  try {
    return JSON.parse(localStorage.getItem(FOLDED_KEY) ?? "[]");
  } catch {
    return [];
  }
}

function saveFolded(folded: ReadonlySet<string>): void {
  try {
    localStorage.setItem(FOLDED_KEY, JSON.stringify([...folded]));
  } catch {
    // Not remembered then.
  }
}

function profileDot(profile: BrowserProfile): HTMLElement {
  const dot = document.createElement("span");
  dot.className = "profile-dot";
  dot.title = `New browser tabs use the profile ${profile.name}`;
  setProfileColor(dot, profile);
  return dot;
}

/** Puts a coloured dot on the corner of a tab's logo, or in its place if it has none. */
function withDot(icon: HTMLElement | null, mark: Mark): HTMLElement {
  const wrap = document.createElement("span");
  wrap.className = "tab-marked";
  const dot = document.createElement("i");
  dot.className = mark;
  wrap.append(...(icon ? [icon] : []), dot);
  return wrap;
}

function isPreviewTab(tab: TabDto): tab is TabDto & { kind: PreviewKind } {
  return isPreviewKind(tab.kind);
}

function escapeHtml(raw: string): string {
  return raw
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;");
}
