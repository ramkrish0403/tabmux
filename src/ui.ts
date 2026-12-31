import { getVersion } from "@tauri-apps/api/app";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { ageText, closeQuestion, countMarks, detail, leaveQuestion, sign, sortByState, stateOf, waitingText, words } from "./agentState";
import { PeekCard, waiting, type CardContent } from "./attention";
import { backend, run } from "./backend";
import { BrowserManager } from "./browserManager";
import { h, icon } from "./dom";
import { FileMenu } from "./fileMenu";
import { GoTo, type Place } from "./goTo";
import { LaptopPanel } from "./laptopPanel";
import { PhonePanel } from "./phonePanel";
import { pinAt, pinnedTabs } from "./pins";
import { Popup, separator, title } from "./popup";
import { isPreviewKind, type PreviewKind } from "./previewKinds";
import { PreviewManager } from "./previewManager";
import { SHORTCUT_NAMES, keyPress, matchShortcut, type AppAction } from "./shortcuts";
import {
  allWorkspaces,
  canArrange,
  collectAllTabIds,
  getActiveTab,
  getActiveWorkspace,
  getAdjacentTabId,
  getAdjacentWorkspaceId,
  isAwayFrom,
  isFar,
  isMacPlatform,
  laptopOf,
  linkTarget,
  shortPath,
} from "./state";
import { computersAwake } from "./stayAwake";
import { tabBar } from "./tabBar";
import { TabDrag } from "./tabDrag";
import { AGENTS, TabIcons } from "./tabIcons";
import { TerminalManager } from "./terminalManager";
import type { BrowserProfile, LaptopDto, ListedFile, ResolvedPreview, ServerEvent, StateSnapshot, TabDto, WorkspaceDto } from "./types";
import { computerIcon, pinnedRow, workspaceList, type PinnedRowHooks } from "./workspaceList";

/** The laptops whose workspaces are folded away. */
const FOLDED_KEY = "folded-laptops";
/** What the line at the top is called for its card. Workspace IDs look different. */
const WAITING = "waiting";
/** How old the files of other workspaces may be when somebody looks for one. */
const SEARCHED_FILES_MS = 10_000;

export class TabmuxApp {
  private state: StateSnapshot = { active_workspace_id: null, workspaces: [] };
  private sidebarCollapsed = false;
  private editingWorkspaceId: string | null = null;
  private editingTabId: string | null = null;
  /** The pinned tab whose name is typed in the list instead. */
  private editingPinId: string | null = null;
  /** The workspace or pinned tab whose menu is open. */
  private menuOf: string | null = null;
  private itemPressed = false;
  private listsOutdated = false;
  private windowTitle = "";
  /** The tab that was scrolled to last. */
  private shownTab: string | null = null;
  private readonly isMac = isMacPlatform();

  private readonly sidebarEl = h("nav", { class: "sidebar", id: "sidebar" });
  private readonly waitingEl = h("button", { class: "waiting", id: "btn-waiting", "data-peek": WAITING, hidden: true });
  private readonly workspaceListEl = h("div", { class: "workspace-list", id: "workspace-list" });
  private readonly devicesEl = h("span", {});
  private readonly showBtn = h("button", { class: "show-list", id: "btn-expand", hidden: true });
  private readonly tabListEl = h("div", { class: "tab-list", id: "tab-list" });
  private readonly newTabBtn: HTMLElement;
  private readonly appBtn: HTMLElement;
  private readonly whereEl = h("span", { class: "where", id: "where", hidden: true });
  private readonly terminalHostEl = h("section", { class: "terminal-host", id: "terminal-host" });
  /** Covers the bottom of a terminal that cannot be used at the moment. */
  private readonly note = h("div", { class: "terminal-note", hidden: true });

  private readonly terminals: TerminalManager;
  private readonly previews: PreviewManager;
  private readonly browser: BrowserManager;
  private readonly icons = new TabIcons(() => this.drawLists());
  private readonly peek: PeekCard;
  private readonly popup: Popup;
  private readonly goTo: GoTo;
  private readonly files: FileMenu;
  private readonly phone: PhonePanel;
  private readonly laptops: LaptopPanel;
  private readonly drag: TabDrag;
  private readonly folded = new Set<string>(loadFolded());

  constructor(root: HTMLElement) {
    const square = (id: string, name: string, shown: Node, key?: string) =>
      h("button", { class: "square", id, title: key ? `${name}  ${this.key(key)}` : name, "aria-label": name }, shown);
    const goToBtn = h("button", { id: "btn-goto" }, icon("find", 2), "Go to…", h("kbd", {}, this.key("Go to…")));
    const hideBtn = square("btn-collapse", "Hide the list", icon("side", 2), "Hide the list");
    const devicesBtn = h("button", { id: "btn-phone", hidden: true }, icon("phone", 2), "Devices", this.devicesEl);
    const filesBtn = h("button", { class: "files", id: "btn-files", hidden: true });
    this.appBtn = square("btn-app", "More", icon("more", 3.2));
    this.newTabBtn = square("btn-new-tab", "New tab", icon("plus", 2));
    this.showBtn.title = `Show the list  ${this.key("Hide the list")}`;
    this.sidebarEl.append(
      h("div", { class: "find" }, goToBtn, hideBtn),
      this.waitingEl,
      this.workspaceListEl,
      h("div", { class: "foot" }, devicesBtn, this.appBtn),
    );
    root.replaceChildren(h("div", { class: "shell" },
      this.sidebarEl,
      h("main", { class: "main-pane" },
        h("header", { class: "tabbar" },
          this.showBtn, this.tabListEl, this.newTabBtn, h("div", { class: "tabbar-end" }, this.whereEl, filesBtn)),
        this.terminalHostEl),
    ));

    const placed = (box: DOMRect | null) => this.browser.makeRoom(box);
    const closed = () => { if (this.mayTakeFocus()) this.focusContent(); };
    this.popup = new Popup(root, {
      placed,
      opened: () => {
        this.closeOthers(this.popup);
        this.browser.takeKeyboard();
      },
      closed: () => {
        closed();
        this.drawLists();
      },
    });
    this.goTo = new GoTo(this.popup, () => this.places());
    this.files = new FileMenu(filesBtn, this.popup, {
      list: (workspaceId) => backend.listFiles(workspaceId),
      open: (ws, file) => void this.openFile(ws, file),
      changed: () => this.goTo.refresh(),
    });
    this.peek = new PeekCard(root, this.sidebarEl, {
      content: (key) => this.cardContent(key),
      isUrgent: (key) => key === WAITING || waiting(this.state).some(({ ws }) => ws.id === key),
      icon: (tab) => this.tabIcon(tab, "card"),
      open: (workspaceId, tabId) => run(backend.selectTab(workspaceId, tabId)),
      mayOpen: () => !this.phone.isOpen && !this.laptops.isOpen && !this.popup.isOpen && !this.drag.isOn,
      placed,
    });
    this.phone = new PhonePanel(root, devicesBtn, this.devicesEl, { placed, opened: () => this.closeOthers(this.phone), closed });
    this.laptops = new LaptopPanel(root, {
      row: (id) => this.laptopRow(id)?.getBoundingClientRect() ?? null,
      placed,
      opened: () => this.closeOthers(this.laptops),
      closed,
    });
    this.previews = new PreviewManager(this.terminalHostEl, (...file) => this.openPreview(...file));
    this.browser = new BrowserManager(this.terminalHostEl, {
      getState: () => this.state,
      onMarksChanged: () => this.drawLists(),
      mayTakeFocus: () => this.mayTakeFocus(),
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
      mayTakeFocus: () => this.mayTakeFocus(),
    });

    this.terminalHostEl.append(this.note);
    goToBtn.addEventListener("click", () => this.openGoTo());
    hideBtn.addEventListener("click", () => this.toggleSidebar());
    this.showBtn.addEventListener("click", () => this.toggleSidebar());
    this.newTabBtn.addEventListener("click", () => this.toggleNewTabMenu());
    this.appBtn.addEventListener("click", () => this.toggleAppMenu());
    this.waitingEl.addEventListener("click", () => {
      const [first] = waiting(this.state);
      if (first) run(backend.selectTab(first.ws.id, first.tab.id));
    });
    this.drag = new TabDrag(root, this.tabListEl, this.workspaceListEl, {
      state: () => this.state,
      icon: (tab) => this.tabIcon(tab, "drag"),
      row: (ws, tab) => pinnedRow(this.state, ws, tab, { renaming: null, menuOf: null }, this.pinHooks),
      started: () => this.closeOthers(null),
      move: (tab, workspaceId, before) => this.moveTab(tab, workspaceId, before),
      pin: (tab, place) => this.pinTab(tab, place),
      ended: () => {
        this.drawLists();
        if (this.mayTakeFocus()) this.focusContent();
      },
    });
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
      this.terminalHostEl.replaceChildren(
        h("div", { class: "error-banner" }, "Failed to connect to ", h("code", {}, "tabmuxd"), `: ${String(err)}`));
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
    const workspaces = allWorkspaces(next);
    const tabs = workspaces.flatMap((ws) => ws.tabs);
    const liveIds = collectAllTabIds(next);
    this.terminals.pruneRemovedTabs(liveIds);
    this.previews.pruneRemovedTabs(liveIds);
    this.browser.pruneRemovedTabs(liveIds);
    this.icons.prune(liveIds);
    this.files.prune(new Set(workspaces.map((ws) => ws.id)));
    this.phone.update(next.phone ?? null, computersAwake(next));
    this.terminals.setSizes(tabs);
    // Somebody may have started a new shell on the other laptop.
    for (const tab of tabs) {
      if (tab.exited_code == null && ended.has(tab.id) && this.terminals.hasExited(tab.id)) this.terminals.markRestarted(tab.id);
    }
    const activeWs = getActiveWorkspace(this.state);
    // Stop renaming what is gone or no longer listed.
    if (!activeWs?.tabs.some((t) => t.id === this.editingTabId)) this.editingTabId = null;
    if (!workspaces.some((w) => w.id === this.editingWorkspaceId)) this.editingWorkspaceId = null;
    if (!tabs.some((t) => t.id === this.editingPinId && t.pinned != null)) this.editingPinId = null;
    this.drawLists();
    this.files.show(activeWs && this.listsFiles(activeWs) ? activeWs : null);
    this.goTo.refresh();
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
      ? laptop.server
        ? [`${laptop.name} does not answer.`, " It may be switched off. This window connects again by itself."]
        : [`${laptop.name} is asleep.`, " Its agents pause until it wakes up."]
      : isAway
        ? laptop.server
          ? [`tabmux does not run on ${laptop.name}.`, " Start it there: tabmux server on"]
          : [`tabmux is closed on ${laptop.name}.`, " Open it there to go on."]
        : ["No terminals in here.", " Press + to open one."];
    this.note.replaceChildren(h("b", {}, first), rest);
  }

  /** Marks of finished agents only go once the user can have seen them. */
  private async reportFocus(): Promise<void> {
    const appWindow = getCurrentWindow();
    await appWindow.onFocusChanged(({ payload }) => void backend.setWindowFocus(payload));
    await backend.setWindowFocus(await appWindow.isFocused());
  }

  // --- The lists ---

  private isRenaming(): boolean {
    return this.editingWorkspaceId !== null || this.editingTabId !== null || this.editingPinId !== null;
  }

  /** Whether the content may have the keyboard. */
  private mayTakeFocus(): boolean {
    return !this.isRenaming() && !this.popup.isOpen;
  }

  /** Draws the workspaces and tabs again. Pages change their titles at any time, and
   * replacing an item then would lose the name being typed or the click being made
   * on it. So this waits until both are finished, and while a tab is dragged. */
  private drawLists(): void {
    this.listsOutdated = this.itemPressed || this.isRenaming() || this.drag.isBusy;
    if (this.listsOutdated) return;
    this.drawWorkspaces();
    this.drawTabs();
    this.peek.refresh();
  }

  private bindItemPresses(): void {
    for (const list of [this.sidebarEl, this.tabListEl, this.peek.element]) {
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

  private readonly pinHooks: PinnedRowHooks = {
    tabIcon: (tab, place) => this.tabIcon(tab, place),
    profile: (id) => this.browser.profile(id),
    selectTab: (ws, tab) => this.selectTab(ws, tab),
    startTabRename: (tab) => this.startRename({ pinId: tab.id }),
    tabRenamed: (tab, name) => {
      this.editingPinId = null;
      this.renamed(name && backend.renameTab(tab.id, name));
    },
    tabMenu: (ws, tab, at) => this.openTabMenu(ws, tab, at, true),
  };

  private selectTab(ws: WorkspaceDto, tab: TabDto): void {
    const active = getActiveWorkspace(this.state);
    if (active?.id === ws.id && getActiveTab(active)?.id === tab.id) this.focusContent();
    else run(backend.selectTab(ws.id, tab.id));
  }

  private drawWorkspaces(): void {
    const { scrollTop } = this.workspaceListEl;
    const view = { folded: this.folded, renaming: this.editingWorkspaceId ?? this.editingPinId, menuOf: this.menuOf };
    this.workspaceListEl.replaceChildren(...workspaceList(this.state, view, {
      ...this.pinHooks,
      select: (ws) => {
        if (getActiveWorkspace(this.state)?.id === ws.id) this.focusContent();
        else run(backend.selectWorkspace(ws.id));
      },
      startRename: (ws) => this.startRename({ workspaceId: ws.id }),
      renamed: (ws, name) => {
        this.editingWorkspaceId = null;
        this.renamed(name && backend.renameWorkspace(ws.id, name));
      },
      menu: (ws, at) => this.toggleWorkspaceMenu(ws, at),
      laptopMenu: (laptop, at) => this.toggleLaptopMenu(laptop, at),
      newWorkspace: (laptop) => (laptop ? this.laptops.chooseFolder(laptop) : void this.chooseFolder()),
      connect: (laptop) => {
        if (laptop.status !== "too_old") this.laptops.connect(laptop);
        else void backend.showMessage(`${laptop.name} has an older version of tabmux. Update it there, and then you can connect it here.`);
      },
      fold: (laptop) => {
        if (!this.folded.delete(laptop.id)) this.folded.add(laptop.id);
        saveFolded(this.folded);
        this.drawLists();
        this.focusContent();
      },
    }));
    this.workspaceListEl.scrollTop = scrollTop;

    const all = waiting(this.state);
    const count = countMarks(all.map(({ tab }) => tab));
    const text = waitingText(count);
    this.waitingEl.hidden = !text;
    this.waitingEl.classList.toggle("calm", count.needs + count.failed === 0);
    if (text) this.waitingEl.replaceChildren(sign(stateOf(all[0].tab))!, h("b", {}, text[0]), h("small", {}, text[1]));
  }

  private laptopRow(id: string): HTMLElement | undefined {
    return [...this.workspaceListEl.querySelectorAll<HTMLElement>("[data-laptop]")].find((row) => row.dataset.laptop === id);
  }

  private drawTabs(): void {
    const ws = getActiveWorkspace(this.state);
    const laptop = ws && laptopOf(this.state, ws.id);
    const isAway = laptop !== null && isAwayFrom(laptop);
    this.newTabBtn.hidden = !ws || isAway;
    this.drawWhere(ws, laptop);
    const { scrollLeft } = this.tabListEl;
    this.tabListEl.replaceChildren(...(ws ? tabBar(ws, isAway, this.editingTabId, {
      tabIcon: (tab, place) => this.tabIcon(tab, place),
      profile: (id) => this.browser.profile(id),
      select: (tab) => this.selectTab(ws, tab),
      close: (tab) => void this.closeTab(tab),
      startRename: (tab) => this.startRename({ tabId: tab.id }),
      renamed: (tab, name) => {
        this.editingTabId = null;
        this.renamed(name && backend.renameTab(tab.id, name));
      },
      menu: (tab, at) => this.openTabMenu(ws, tab, at),
    }) : []));
    this.tabListEl.scrollLeft = scrollLeft;
    const active = getActiveTab(ws)?.id ?? null;
    if (active !== this.shownTab) {
      this.shownTab = active;
      for (const list of [this.tabListEl, this.workspaceListEl]) showActive(list);
    }
  }

  /** Says where these tabs are, so that nobody types on the wrong laptop. */
  private drawWhere(ws: WorkspaceDto | null, laptop: LaptopDto | null): void {
    const tab = getActiveTab(ws);
    const name = [ws?.name, tab?.name].filter(Boolean).join(" · ") || "tabmux";
    if (name !== this.windowTitle) {
      this.windowTitle = name;
      void getCurrentWindow().setTitle(name);
    }
    this.showBtn.hidden = !this.sidebarCollapsed;
    this.whereEl.hidden = !laptop || this.sidebarCollapsed;
    if (laptop) {
      this.whereEl.title = `These tabs run on ${laptop.name}`;
      this.whereEl.replaceChildren(computerIcon(laptop), `on ${laptop.name}`);
    }
    // With the list hidden, its button is all that can say these things.
    const all = waiting(this.state);
    const mark = all.length > 0 ? stateOf(all[0].tab) : null;
    const number = mark && h("span", { class: `number ${mark}` }, String(all.filter((w) => stateOf(w.tab) === mark).length));
    this.showBtn.replaceChildren(...[
      icon("side", 2), h("b", {}, ws?.name ?? "Workspaces"), laptop && h("small", {}, `on ${laptop.name}`), number,
    ].filter((n) => n !== null));
  }

  /** The logo of a terminal's agent, the icon of a browser tab's site, or a plain one. */
  private tabIcon(tab: TabDto, place: string): Element {
    if (isPreviewTab(tab)) {
      const plain = icon(tab.kind === "image" ? "image" : "file", 2);
      plain.classList.add("tab-kind");
      return plain;
    }
    const agent = tab.agent && AGENTS[tab.agent.tool];
    const src = tab.kind === "browser" ? this.browser.siteIcon(tab.id) : agent?.logo;
    const image = src && this.icons.image(tab.id, place, src);
    if (image) {
      if (agent) image.title = image.alt = agent.name;
      return image;
    }
    return icon(tab.kind === "browser" ? "web" : "shell", 2);
  }

  private startRename(target: { workspaceId: string } | { tabId: string } | { pinId: string }): void {
    this.browser.takeKeyboard();
    if ("tabId" in target) {
      this.editingTabId = target.tabId;
      this.drawTabs();
    } else {
      if (this.sidebarCollapsed) this.toggleSidebar();
      if ("pinId" in target) this.editingPinId = target.pinId;
      else this.editingWorkspaceId = target.workspaceId;
      this.drawWorkspaces();
    }
  }

  private renamed(change: Promise<void> | "" | null): void {
    if (change) run(change.finally(() => this.drawLists()));
    else this.drawLists();
    this.focusContent();
  }

  private toggleSidebar(): void {
    this.sidebarCollapsed = !this.sidebarCollapsed;
    this.sidebarEl.classList.toggle("collapsed", this.sidebarCollapsed);
    this.closeOthers(this.phone);
    this.phone.place();
    this.drawTabs();
    this.terminals.scheduleFitActive();
    this.focusContent();
  }

  // --- What opens above the content ---

  /** Only one thing is open at a time. */
  private closeOthers(open: unknown): void {
    this.peek.close();
    for (const other of [this.popup, this.phone, this.laptops]) if (other !== open) other.close();
  }

  private key(name: string): string {
    const found = SHORTCUT_NAMES.find(([what]) => what === name);
    return found ? found[this.isMac ? 2 : 1] : "";
  }

  /** Names a workspace, and its laptop if that is another one. */
  private whereIs(ws: WorkspaceDto): string {
    const laptop = laptopOf(this.state, ws.id);
    return laptop ? `${ws.name} · ${laptop.name}` : ws.name;
  }

  private cardContent(key: string): CardContent | null {
    if (key === WAITING) {
      const rows = waiting(this.state).map(({ ws, tab }) => ({ ws, tab, where: this.whereIs(ws) }));
      return { title: "Waiting for you", rows };
    }
    const listed = allWorkspaces(this.state, this.folded);
    const at = listed.findIndex((ws) => ws.id === key);
    if (at < 0) return null;
    const ws = listed[at];
    const number = at < 9 && `${this.isMac ? "⌥" : "Alt "}${at + 1}`;
    const note = [ws.folder && shortPath(ws.folder), number].filter(Boolean).join("  ·  ");
    return { title: ws.name, note, rows: sortByState(ws.tabs).map((tab) => ({ ws, tab })) };
  }

  private openGoTo(): void {
    this.goTo.toggle();
    if (!this.popup.shows("go-to")) return;
    for (const ws of allWorkspaces(this.state)) if (this.listsFiles(ws)) void this.files.load(ws.id, SEARCHED_FILES_MS);
  }

  /** Everything that can be found by its name. */
  private places(): Place[] {
    const now = Date.now();
    const onScreen = getActiveTab(getActiveWorkspace(this.state))?.id;
    const ranks = { needs: 5, failed: 4, done: 3, work: 2 };
    const workspaces = allWorkspaces(this.state).map((ws) => {
      const where = this.whereIs(ws);
      return { ws, where, words: isFar(ws.id) ? where : `${where} ${this.state.computer ?? ""}` };
    });
    const tabs = workspaces.flatMap(({ ws, where, words: also }) => ws.tabs.map((tab): Place => {
      const state = stateOf(tab);
      const agent = (tab.agent && AGENTS[tab.agent.tool]?.name) ?? { browser: "web page", terminal: "terminal" }[tab.kind as string] ?? "file";
      return {
        id: tab.id, kind: "tab", text: tab.name, words: `${also} ${agent} ${words(tab)}`,
        rank: tab.id === onScreen ? -1 : state ? ranks[state] : ws.active_tab_id === tab.id ? 1 : 0,
        sub: [where, detail(tab)].filter(Boolean).join(" · "),
        icon: () => this.tabIcon(tab, "go-to"), sign: () => sign(state),
        open: () => run(backend.selectTab(ws.id, tab.id)),
      };
    }));
    const files = workspaces.flatMap(({ ws, where, words: also }) => this.files.of(ws.id).map((file): Place => ({
      id: `${ws.id} ${file.path}`, kind: "file", text: file.name, words: `${file.path} ${also} file`, rank: file.modified_ms,
      sub: `${where} · ${file.folder}`, key: ageText(file.modified_ms, now),
      icon: () => icon(file.kind === "image" ? "image" : "file", 2),
      open: () => void this.openFile(ws, file),
    })));
    const command = (text: string, picture: Parameters<typeof icon>[0], open: () => void, key = ""): Place =>
      ({ id: text, kind: "command", text, words: "", rank: 0, icon: () => icon(picture, 2), key, open });
    return [...tabs, ...files,
      command("New tab…", "plus", () => this.toggleNewTabMenu()),
      command("New workspace…", "folder", () => void this.chooseFolder(), this.key("New workspace")),
      ...(this.terminals.isShowing ? [command("Find in this terminal", "find", () => this.terminals.find(), this.key("Find in a terminal"))] : []),
      ...(this.state.phone ? [command("Devices", "phone", () => this.phone.open())] : []),
      command(this.sidebarCollapsed ? "Show the list" : "Hide the list", "side", () => this.toggleSidebar(), this.key("Hide the list")),
      command("Keyboard shortcuts", "keys", () => this.openShortcuts()),
      command("Restart the window", "again", () => void backend.restartUi()),
      command(this.staysOn() ? "Close the window" : "Quit tabmux", "close", () => void this.leave(), this.key("Quit")),
    ];
  }

  private toggleAppMenu(): void {
    const { popup } = this;
    popup.toggle({ name: "app", at: this.appBtn, side: "above", content: [
      popup.choice({ text: "Restart the window", sub: "Programs keep running", icon: icon("again", 2), action: () => void backend.restartUi() }),
      popup.choice({ text: "Keyboard shortcuts", icon: icon("keys", 2), action: () => this.openShortcuts() }),
      separator(),
      popup.choice({
        text: this.staysOn() ? "Close the window" : "Quit tabmux", sub: this.staysOn() ? "Programs keep running" : "",
        icon: icon("close", 2), key: this.key("Quit"), action: () => void this.leave(),
      }),
    ] });
  }

  /** Whether everything goes on without this window anyway (`tabmux server on`). */
  private staysOn(): boolean {
    return this.state.phone?.stays_on === true;
  }

  /** Closes the window. Asks first whether everything may go on without it. */
  private async leave(): Promise<void> {
    if (this.staysOn()) {
      await backend.closeWindow();
      return;
    }
    const { phone, version, workspaces } = this.state;
    const newest = await getVersion().catch(() => version);
    const question = leaveQuestion(workspaces.flatMap((ws) => ws.tabs), {
      onPhone: phone?.enabled === true && phone.devices.some((device) => !device.laptop),
      isOutdated: version !== newest,
    });
    const answer = await this.popup.choose(question, [
      { text: "Stop everything", is: "stop" },
      { text: "Keep running", className: "go", is: "keep" },
    ]);
    if (answer === "stop") await backend.fullQuit();
    if (answer === "keep") await backend.closeWindow();
  }

  private openShortcuts(): void {
    const list = SHORTCUT_NAMES.map(([name]) => h("div", {}, name, h("kbd", {}, this.key(name))));
    this.popup.open({ name: "shortcuts", className: "shortcuts", content: [title("Keyboard shortcuts"), h("section", {}, ...list)] });
  }

  private toggleNewTabMenu(): void {
    const ws = getActiveWorkspace(this.state);
    if (!ws || this.newTabBtn.hidden) return;
    this.popup.toggle({ name: "new-tab", at: this.newTabBtn, content: this.newTabMenu(ws) });
  }

  private newTabMenu(ws: WorkspaceDto): Node[] {
    const { popup } = this;
    const laptop = laptopOf(this.state, ws.id);
    const agents = this.state.supports_agent_tabs ? Object.entries(AGENTS) : [];
    const chosen = this.browser.workspaceProfileId(ws);
    const otherProfiles = laptop ? [] : this.browser.allProfiles().filter((profile) => profile.id !== chosen);
    return [
      title(`New tab in ${ws.name}`, laptop && `on ${laptop.name}`),
      ...agents.map(([tool, agent]) => popup.choice({
        text: agent!.name, icon: h("img", { class: "tab-icon", src: agent!.logo, alt: "" }),
        action: () => run(backend.createTab(ws.id, { tool, name: agent!.name })),
      })),
      ...(agents.length > 0 ? [separator()] : []),
      popup.choice({ text: "Terminal", icon: icon("shell", 2), key: this.key("New tab"), action: () => run(backend.createTab(ws.id)) }),
      popup.choice({
        text: "Web page", icon: icon("web", 2), off: laptop !== null, sub: laptop ? "Only on this laptop" : "",
        action: () => void this.openBrowserTab(ws),
      }),
      ...otherProfiles.map((profile) => popup.choice({
        text: `Web page in ${profile.name}`, icon: profileSquare(profile), action: () => void this.openBrowserTab(ws, profile.id),
      })),
    ];
  }

  private toggleWorkspaceMenu(ws: WorkspaceDto, at: HTMLElement | MouseEvent): void {
    const { popup } = this;
    const laptop = laptopOf(this.state, ws.id);
    const profile = laptop ? null : this.browser.profile(this.browser.workspaceProfileId(ws));
    const folder = ws.folder && shortPath(ws.folder);
    popup.toggle({
      name: `workspace ${ws.id}`,
      at,
      side: "beside",
      closed: () => { this.menuOf = null; },
      content: [
        title(ws.name, laptop && `on ${laptop.name}`),
        popup.choice({ text: "New tab", icon: icon("plus", 2), stays: true, action: () => popup.draw(this.newTabMenu(ws)) }),
        popup.choice({ text: "Rename", icon: icon("pencil", 2), key: this.key("Rename workspace"), action: () => this.startRename({ workspaceId: ws.id }) }),
        popup.choice({
          text: folder ? "Change folder…" : "Choose a folder…", icon: icon("folder", 2), off: laptop !== null,
          sub: laptop ? `Only on ${laptop.name} itself` : (folder ?? "New tabs start there"), action: () => void this.chooseFolder(ws),
        }),
        ...(profile || laptop ? [popup.choice({
          text: "Browser profile", icon: profileSquare(profile), sub: profile?.name ?? "Only on this laptop", off: !profile, stays: true,
          action: () => popup.draw(this.profileMenu(ws)),
        })] : []),
        separator(),
        popup.choice({ text: "Close workspace", icon: icon("close", 2), bad: true, action: () => void this.closeWorkspace(ws) }),
      ],
    });
    if (popup.isOpen) {
      this.menuOf = ws.id;
      this.drawLists();
    }
  }

  private profileMenu(ws: WorkspaceDto): Node[] {
    const current = this.browser.workspaceProfileId(ws);
    return [title("Browser profile", ws.name), ...this.browser.allProfiles().map((profile) => this.popup.choice({
      text: profile.name, icon: profileSquare(profile), sign: profile.id === current ? icon("tick", 2.4) : null,
      action: () => run(backend.setWorkspaceBrowserProfile(ws.id, profile.id)),
    }))];
  }

  private toggleLaptopMenu(laptop: LaptopDto, at: MouseEvent): void {
    const { popup } = this;
    const disconnect = async () => {
      const yes = await popup.ask({
        title: `Disconnect ${laptop.name}?`, confirm: "Disconnect",
        text: "The two no longer see each other's terminals. What runs there goes on.",
      });
      if (yes) await backend.forgetLaptop(laptop.id);
    };
    popup.toggle({ name: `laptop ${laptop.id}`, at, content: [
      title(laptop.name),
      popup.choice({
        text: "New workspace…", icon: icon("plus", 2), off: isAwayFrom(laptop),
        sub: isAwayFrom(laptop) ? "Not connected at the moment" : "", action: () => this.laptops.chooseFolder(laptop),
      }),
      separator(),
      popup.choice({ text: "Disconnect…", icon: icon("close", 2), bad: true, action: () => run(disconnect()) }),
    ] });
  }

  /** `inList` for a pinned tab whose menu is opened in the list. */
  private openTabMenu(ws: WorkspaceDto, tab: TabDto, at: HTMLElement | MouseEvent, inList = false): void {
    const { popup } = this;
    const laptop = laptopOf(this.state, ws.id);
    const hasEnded = tab.exited_code != null || this.terminals.hasExited(tab.id);
    const url = tab.browser?.url;
    const copy = async () => backend.writeClipboard(url ?? tab.file_path ?? await backend.tabCwd(tab.id));
    const isTerminal = !isPreviewTab(tab) && !tab.browser;
    const saveChat = async () => {
      await backend.bindSession(tab.id);
      await backend.showMessage("Chat ID saved for this agent. If you switch chats, save the new ID.");
    };
    const rename = () => this.startRename(inList ? { pinId: tab.id } : { tabId: tab.id });
    popup.toggle({ name: `tab ${tab.id}`, at, side: inList ? "beside" : "below", closed: () => { this.menuOf = null; }, content: [
      title(tab.name, laptop && `on ${laptop.name}`),
      ...this.arrangeChoices(ws, tab, laptop),
      popup.choice({ text: "Rename", icon: icon("pencil", 2), key: this.key("Rename tab"), action: rename }),
      popup.choice({ text: url ? "Copy address" : tab.file_path ? "Copy file path" : "Copy folder path", icon: icon("copy", 2), action: () => run(copy()) }),
      ...(isTerminal && this.terminals.isShowing === tab.id
        ? [popup.choice({ text: "Find…", icon: icon("find", 2), key: this.key("Find in a terminal"), action: () => this.terminals.find() })] : []),
      ...(this.state.supports_session_binding && !laptop && isTerminal && !hasEnded
        ? [popup.choice({ text: "Save chat ID from clipboard", sub: "For agents that are not recognised", icon: icon("tick", 2), action: () => run(saveChat()) })] : []),
      ...(hasEnded ? [popup.choice({
        text: "Start the shell again", icon: icon("again", 2),
        action: () => run(backend.restartTab(tab.id).then(() => this.terminals.markRestarted(tab.id))),
      })] : []),
      separator(),
      popup.choice({ text: "Close tab", icon: icon("close", 2), bad: true, key: this.key("Close tab"), action: () => void this.closeTab(tab) }),
    ] });
    if (inList && popup.isOpen) {
      this.menuOf = tab.id;
      this.drawLists();
    }
  }

  private arrangeChoices(ws: WorkspaceDto, tab: TabDto, laptop: LaptopDto | null): Node[] {
    // An own daemon from before the last update. The next start of tabmux brings the new one.
    if (!laptop && !canArrange(this.state, ws.id)) return [];
    const { popup } = this;
    const outdated = laptop && !laptop.arranges_tabs ? `Update tabmux on ${laptop.name}` : "";
    const isAlone = (laptop ?? this.state).workspaces.length < 2;
    return [
      tab.pinned != null
        ? popup.choice({ text: "Unpin", icon: icon("pin", 2), off: outdated !== "", sub: outdated, action: () => run(backend.pinTab(tab.id, null)) })
        : popup.choice({ text: "Pin", icon: icon("pin", 2), off: outdated !== "", sub: outdated || "Keeps it at the top of the list", action: () => void this.pinTab(tab) }),
      popup.choice({
        text: "Move to…", icon: icon("right", 2), off: outdated !== "" || isAlone, stays: true,
        sub: outdated || (isAlone ? `There is no other workspace on ${laptop?.name ?? this.state.computer ?? "this laptop"}` : ""),
        action: () => popup.draw(this.moveMenu(ws, tab)),
      }),
    ];
  }

  private moveMenu(from: WorkspaceDto, tab: TabDto): Node[] {
    const { workspaces } = laptopOf(this.state, from.id) ?? this.state;
    return [title("Move to", tab.name), ...workspaces.map((ws) => this.popup.choice({
      text: ws.name, icon: icon("folder", 2), off: ws.id === from.id, sub: ws.id === from.id ? "It is here now" : "",
      action: () => void this.moveTab(tab, ws.id, null),
    }))];
  }

  /** Puts a tab among the other pinned ones, at the end if no place is given. */
  private async pinTab(tab: TabDto, place?: number): Promise<void> {
    const others = pinnedTabs(this.state).map((pinned) => pinned.tab).filter((other) => other.id !== tab.id);
    try {
      for (const { id, rank } of pinAt(others, tab.id, place ?? others.length, Date.now())) await backend.pinTab(id, rank);
    } catch (err) {
      void backend.showMessage(String(err));
    }
  }

  /** Moves a tab, and shows for a moment where it went. */
  private async moveTab(tab: TabDto, workspaceId: string, before: string | null): Promise<void> {
    try {
      await backend.moveTab(tab.id, workspaceId, before);
    } catch (err) {
      void backend.showMessage(String(err));
      return;
    }
    // The list is drawn again first.
    window.setTimeout(() => {
      if (getActiveWorkspace(this.state)?.id === workspaceId) return;
      const rows = [...this.workspaceListEl.querySelectorAll<HTMLElement>("[data-ws]")];
      rows.find((row) => row.dataset.ws === workspaceId)?.classList.add("moved");
    });
  }

  // --- Opening and closing ---

  private async closeTab(tab: TabDto): Promise<void> {
    if (await this.mayStop(tab.name, [tab], "Close tab")) run(backend.closeTab(tab.id));
  }

  private async closeWorkspace(ws: WorkspaceDto): Promise<void> {
    if (await this.mayStop(ws.name, ws.tabs, "Close workspace")) run(backend.closeWorkspace(ws.id));
  }

  /** Asks if an agent in one of these tabs is in the middle of something. */
  private async mayStop(name: string, tabs: TabDto[], confirm: string): Promise<boolean> {
    const text = closeQuestion(tabs.map((tab) => ({ ...tab, agentName: AGENTS[tab.agent?.tool ?? ""]?.name ?? "A program" })));
    return text === null || this.popup.ask({ title: `Close ${name}?`, text, confirm });
  }

  /** Whether the files of a workspace can be listed. */
  private listsFiles(ws: WorkspaceDto): boolean {
    const laptop = laptopOf(this.state, ws.id);
    return this.state.supports_file_lists === true && (!laptop || (laptop.shows_files === true && !isAwayFrom(laptop)));
  }

  private async openFile(ws: WorkspaceDto, file: ListedFile): Promise<void> {
    await this.openPreview(ws.id, null, { raw: file.path, canonical_path: file.path, file_name: file.name, kind: file.kind });
  }

  /** Opens a file in a tab, beside another one if that is given. */
  private async openPreview(workspaceId: string, sourceTabId: string | null, file: ResolvedPreview): Promise<void> {
    // A daemon that does not know them would end the connection, and this window with it.
    if (file.kind === "image" && !this.state.supports_images) {
      await backend.showMessage("Save your work, fully quit tabmux and open it again to see images.");
      return;
    }
    await backend.openPreviewTab(workspaceId, sourceTabId, file)
      .catch((err) => backend.showMessage(String(err)));
    const ws = allWorkspaces(this.state).find((ws) => ws.id === workspaceId);
    if (ws && this.listsFiles(ws)) this.files.opened(workspaceId);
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

  // --- The keyboard ---

  /** Gives the keyboard back to the active tab. */
  private focusContent(): void {
    if (getActiveTab(getActiveWorkspace(this.state))?.kind === "browser") {
      this.browser.focusPageSoon();
    } else {
      this.terminals.focusActive();
    }
  }

  private bindKeyboardShortcuts(): void {
    window.addEventListener("keydown", (ev: KeyboardEvent) => {
      if (this.isRenaming()) return;
      const action = matchShortcut(keyPress(ev), this.isMac);
      if (action && this.runAction(action)) ev.preventDefault();
    });
    // Keys pressed while a web page has the keyboard.
    void listen<AppAction>("app-shortcut", (event) => this.runAction(event.payload));
    // The button of the window, or the menu bar.
    void listen("close-window", () => {
      void backend.asksBeforeClosing();
      void this.leave();
    });
  }

  /** Runs a shortcut. Returns false when there was nothing for it to act on. */
  private runAction(action: AppAction): boolean {
    const ws = getActiveWorkspace(this.state);
    const tab = getActiveTab(ws);
    switch (action) {
      case "go-to":
        this.openGoTo();
        return true;
      case "find":
        return this.terminals.find();
      case "new-tab":
        if (ws) run(backend.createTab(ws.id));
        return true;
      case "close-tab":
        if (tab) void this.closeTab(tab);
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
        void this.leave();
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

/** Scrolls to what is selected. A pinned tab is listed twice, and one of the two is enough. */
function showActive(list: HTMLElement): void {
  const active = [...list.querySelectorAll<HTMLElement>(".active")];
  const [box, boxes] = [list.getBoundingClientRect(), active.map((item) => item.getBoundingClientRect())];
  const isSeen = boxes.some((item) => item.top >= box.top && item.bottom <= box.bottom && item.left >= box.left && item.right <= box.right);
  if (!isSeen) active.at(-1)?.scrollIntoView({ block: "nearest", inline: "nearest" });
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

/** Squares stand for profiles, and round signs for what agents are doing. */
function profileSquare(profile: BrowserProfile | null): HTMLElement {
  const square = h("i", { class: "profile-square" });
  if (profile?.color) square.style.setProperty("--profile", profile.color);
  return square;
}

function isPreviewTab(tab: TabDto): tab is TabDto & { kind: PreviewKind } {
  return isPreviewKind(tab.kind);
}
