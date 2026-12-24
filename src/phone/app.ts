import { ageText, reasonText, type Mark } from "../attention";
import { h, icon } from "../dom";
import { fileKindOf } from "../paths";
import { PREVIEW_KINDS } from "../previewKinds";
import { AGENTS } from "../tabIcons";
import { choices } from "./choices";
import { FileView } from "./fileView";
import { Laptops, type Laptop } from "./laptops";
import type { FromLaptop, ListedFile, PhoneTab, PhoneWorkspace, SharedFile } from "./link";
import { FileNames } from "./names";
import { NewTab } from "./newTab";
import { newId } from "./outbox";
import { PageUpdate } from "./pageUpdate";
import { Rename } from "./rename";
import { Screen } from "./screen";
import { swipedTo } from "./swipe";

/** Shorter interruptions are not worth a word. */
const MENTION_LOSS_MS = 1_500;
const PROBABLY_ASLEEP_MS = 12_000;
const CLOSED_KEY = "closed-workspaces";
/** The second tap of a quick double tap must not answer a question nobody has read. */
const READING_MS = 400;
/** How long to say that a file was not found. */
const MENTION_MISSING_MS = 5_000;
const LEFT = "←";
const RIGHT = "→";

interface Place {
  laptop: Laptop;
  ws: PhoneWorkspace;
  tab: PhoneTab;
}

function markOf(tab: PhoneTab): Mark | null {
  if (!tab.attention) return null;
  return tab.attention.reason === "finished" ? "done" : "needs";
}

/** The part of the page's address that opens a tab. */
function addressOf(tabId: string, laptop: Laptop | null): string {
  return `tab=${tabId}${laptop?.id ? `&on=${laptop.id}` : ""}`;
}

/** The browser's history has the overview, then a tab, then files. This is how many files
 * are open on top of each other. */
function filesDeep(): number {
  return (history.state as { files?: number } | null)?.files ?? 0;
}

export class PhoneApp {
  private readonly laptops: Laptops;
  private readonly screen: Screen;
  /** The tab on the screen, and its laptop. */
  private openId: string | null = null;
  private openOn: Laptop | null = null;
  /** The laptop that this phone wants to be allowed on. */
  private joining: Laptop | null = null;
  /** The only laptop in the overview, if the user chose one. */
  private onlyId: string | null = null;
  /** This phone decides how wide the open terminal is. */
  private holds = false;
  private closedReason: string | null = null;
  private loading = false;
  private revealTimer: number | undefined;
  private notes = new Map<string, string>();
  private pressed = false;
  private homeOutdated = false;
  private fitTimer: number | undefined;

  private readonly home = h("section", { class: "home scroll" });
  private readonly gate = h("section", { class: "gate scroll" });
  private readonly banner = h("div", { class: "banner", role: "status", hidden: true });
  private readonly title = h("button", { class: "title", "aria-haspopup": "true" });
  private readonly more = h("button", { class: "more", "aria-label": "More", "aria-haspopup": "true" }, icon("more", 3.4));
  /** Opens below the bar at the top: other tabs, or what is rarely needed. */
  private readonly menu = h("div", { class: "menu scroll" });
  private readonly shade = h("div", { class: "shade" });
  private menuShows: "tabs" | "more" | "close" | "rename" | null = null;
  private readonly renaming = new Rename();
  /** The last request for another name. */
  private renameId = "";
  private menuSince = 0;
  /** This page asked to close the open tab. After a lost connection only the list
   * tells whether that arrived. */
  private closing: "asked" | "unsure" | "left" | null = null;
  private readonly others = h("i", { class: "n needs" });
  private readonly terminal = h("div", { class: "terminals" });
  private readonly touch = h("div", { class: "touch" });
  private readonly small = h("div", { class: "pill small" }, "Laptop size. Tap to fit your phone");
  private readonly down = h("button", { class: "down", "aria-label": "Jump to the bottom" }, icon("down"));
  private readonly over = h("div", { class: "over" });
  /** The workspace that a swipe leads to. */
  private readonly ahead = h("div", { class: "ahead", hidden: true });
  /** The tab that was open last, for each workspace. */
  private readonly lastTabs = new Map<string, string>();
  private readonly keys = h("div", { class: "keys" });
  private readonly picks = h("span", { class: "picks" });
  private readonly sideways: HTMLElement[] = [];
  private readonly note = h("div", { class: "note", role: "status" });
  private readonly box = h("textarea", { rows: "1", "aria-label": "Message", autocapitalize: "sentences" });
  private readonly sendButton = h("button", { class: "send", type: "submit", "aria-label": "Send" }, icon("send", 2.4));
  private readonly form = h("form", { class: "say" }, this.box, this.sendButton);
  private readonly stage: HTMLElement;
  private readonly tabView: HTMLElement;
  /** A file, in front of the terminal. */
  private readonly view: FileView;
  private readonly names: FileNames;
  /** The file that the user wants to see, and is not here yet. */
  private wanted: { id: string; file: SharedFile | null } | null = null;
  /** What the menu lists below the tabs. */
  private files: { id: string; workspaceId: string; list: ListedFile[] } | null = null;
  private readonly plus = h("button", { class: "plus" }, icon("plus", 2.6), "New tab");
  private readonly newTab: NewTab;
  private readonly update = new PageUpdate({
    loaded: [...document.querySelectorAll("script[src], link[rel=stylesheet]")]
      .map((e) => e.getAttribute("src") ?? e.getAttribute("href")!),
    fetchPage: () => fetch("/", { cache: "no-store" }).then((answer) => (answer.ok ? answer.text() : ""), () => null),
    isBusy: () => this.isBusy,
    reload: () => location.reload(),
    storage: sessionStorage,
  });
  /** The tab that opens as soon as the sheet or the files in front of it are gone. */
  private nextId: string | null = null;

  constructor(private readonly root: HTMLElement) {
    this.stage = h("div", { class: "stage" }, this.terminal, this.touch, this.small, this.down, this.over, this.ahead, this.note);
    this.view = new FileView({
      onChanged: () => this.draw(),
      onLink: (name) => this.askForFile(name, this.view.path),
    });
    this.names = new FileNames((id, names) =>
      this.openOn?.link.send({ type: "find_files", id, tab_id: this.openId, names }) ?? false);
    this.tabView = h(
      "section",
      { class: "tab" },
      h("header", { class: "head" }, h("button", { class: "back", "aria-label": "Back" }, icon("back"), this.others), this.title, this.more),
      h("div", { class: "middle" }, this.stage, this.keys, this.view.element),
      this.form,
      this.shade,
      this.menu,
    );
    this.newTab = new NewTab({
      close: () => history.back(),
      created: (tabId) => {
        this.nextId = tabId;
        history.back();
      },
    });
    root.append(this.banner, this.home, this.plus, this.tabView, this.gate, this.newTab.element);
    this.laptops = new Laptops({
      onWelcome: (laptop) => {
        this.newTab.connected(laptop);
        if (laptop === this.openOn && this.openId) this.ask();
        this.view.connected(laptop);
        if (laptop === this.joining) history.back();
        if (laptop === this.laptops.own) void this.update.look();
      },
      onMessage: (laptop, message) => this.receive(laptop, message),
      onOutput: (laptop, bytes) => {
        if (laptop === this.openOn) this.screen.write(bytes);
      },
      onStatus: (laptop) => {
        if (laptop === this.openOn && !laptop.isOpen && this.closing === "asked") this.closing = "unsure";
        this.newTab.update(this.laptops.shown);
        this.draw();
      },
      onOutbox: () => this.drawForm(),
      onReturned: (tabId, text, reason) => {
        this.notes.set(tabId, reason);
        if (text) this.saveDraft(tabId, [this.draft(tabId), text].filter(Boolean).join("\n"));
        if (tabId === this.openId) this.loadDraft();
        this.drawForm();
      },
    });
    this.screen = new Screen(this.terminal, this.touch, {
      onKeys: (data) => this.openId && this.openOn?.link.send({ type: "keys", tab_id: this.openId, data }),
      onTap: () => {
        if (this.screen.isSmall) this.hold();
        else this.box.blur();
      },
      onFile: (name) => this.askForFile(name),
      onNames: (names) => (this.openOn?.showsFiles ? this.names.see(names, performance.now()) : new Set()),
      onSwipe: (moved, speed, done) => this.swipe(moved, speed, done),
      onChanged: () => this.drawStage(),
    });
    this.buildKeys();
    this.bind();
  }

  public start(): void {
    // The address may name another laptop.
    this.laptops.start();
    this.route(true);
    window.setInterval(() => {
      this.draw();
      // Agents name files before they write them.
      if (!document.hidden) this.screen.markFiles();
      void this.update.tick();
    }, 1000);
  }

  /** The user is in the middle of something that would be gone or closed on a new page.
   * Drafts are saved, but the keyboard would close. */
  private get isBusy(): boolean {
    const field = document.activeElement;
    const view = window.visualViewport;
    const hasKeyboard = view !== null && window.innerHeight - view.height * view.scale > 100;
    const isTyping = (field instanceof HTMLTextAreaElement || field instanceof HTMLInputElement)
      && (field.value !== "" || hasKeyboard);
    return document.hidden || !this.laptops.own.isOpen || this.joining !== null || this.pressed || isTyping
      || this.menuShows !== null || this.newTab.isOpen || this.view.isOpen;
  }

  private receive(laptop: Laptop, message: FromLaptop): void {
    switch (message.type) {
      case "laptops":
        // The others know the same ones, but would list this one as well.
        if (laptop !== this.laptops.own) return;
        this.laptops.update(message.laptops);
        this.newTab.update(this.laptops.shown);
        this.draw();
        return;
      case "state":
        this.newTab.update(this.laptops.shown);
        this.forgetOldDrafts();
        this.seeIfClosed();
        this.draw();
        return;
      case "created":
      case "folder":
      case "no_folder":
        this.newTab.answered(laptop, message);
        return;
      case "file":
      case "no_file":
        if (message.id !== this.wanted?.id) this.view.answered(laptop, message);
        else if (message.type === "file") this.openFile(message.path, message);
        else this.say(message.reason);
        return;
      case "files":
        if (message.id === this.files?.id) this.files.list = message.files;
        this.drawMenu();
        return;
      case "found":
        this.names.answered(message.id, message.files.map(({ raw }) => raw));
        this.screen.markFiles();
        return;
      case "sent":
      case "unknown":
        laptop.outbox.answered(message);
        return;
      case "failed":
        if (message.id === this.renameId) this.say(message.reason);
        else if (!this.newTab.answered(laptop, message)) laptop.outbox.answered(message);
        return;
    }
    // The rest is about the terminal on the screen.
    if (laptop !== this.openOn) return;
    switch (message.type) {
      case "picture":
        if (message.tab_id === this.openId) this.screen.picture();
        break;
      case "size": {
        const fits = this.screen.fits();
        // Wider than this phone: somebody used the terminal on the laptop.
        if (!this.screen.isLoading && fits) this.holds = message.cols <= fits.cols;
        this.screen.resize(message);
        if (this.holds) this.reveal(80);
        break;
      }
      case "ready":
        this.screen.ready(() => {
          this.loading = false;
          if (this.holds) this.hold();
          // Nothing more comes if the size was right already.
          this.reveal(this.holds && this.screen.isSmall ? 600 : 0);
          this.draw();
        });
        break;
      case "closed":
        if (message.tab_id !== this.openId) break;
        this.closedReason = message.reason;
        this.draw();
        break;
    }
  }

  // ---- Where the user is -------------------------------------------------

  private bind(): void {
    window.addEventListener("hashchange", () => this.route());
    document.addEventListener("visibilitychange", () => {
      if (document.hidden) {
        this.openOn?.link.send({ type: "away" });
        return;
      }
      for (const laptop of this.laptops.all) laptop.link.wake();
      // The user is back, so the terminal gets the phone's width again.
      if (this.openId) {
        this.holds = true;
        this.ask();
      }
      this.view.look();
      this.draw();
    });
    // An item that is redrawn while it is pressed would miss the tap.
    for (const list of [this.home, this.menu]) {
      list.addEventListener("pointerdown", () => { this.pressed = true; });
    }
    for (const end of ["pointerup", "pointercancel"]) {
      window.addEventListener(end, () => window.setTimeout(() => {
        this.pressed = false;
        if (this.homeOutdated) this.drawHome();
        this.drawMenu();
      }, 50));
    }
    this.root.addEventListener("click", (ev) => this.clicked(ev.target as Element));
    this.down.addEventListener("click", () => this.screen.jump("bottom"));
    this.plus.addEventListener("click", () => this.askForTab());
    this.title.addEventListener("click", () => this.openMenu("tabs"));
    this.more.addEventListener("click", () => this.openMenu("more"));
    this.shade.addEventListener("click", () => this.openMenu(null));
    this.view.said.addEventListener("click", () => this.openId && this.goTo(this.openId));
    this.form.addEventListener("submit", (ev) => {
      ev.preventDefault();
      this.submit();
    });
    this.box.addEventListener("keydown", (ev) => {
      // Shells take one line. Agents get a new line, as in other chats on a phone.
      if (ev.key !== "Enter" || ev.shiftKey || ev.isComposing || this.place()?.tab.agent) return;
      ev.preventDefault();
      this.submit();
    });
    this.box.addEventListener("input", () => {
      if (this.openId) this.saveDraft(this.openId, this.box.value);
      this.fitBox();
      this.drawForm();
    });
    // Keeps the phone's keyboard open.
    for (const row of [this.keys, this.sendButton, this.down]) {
      row.addEventListener("mousedown", (ev) => ev.preventDefault());
    }
    const settle = () => this.settle();
    window.visualViewport?.addEventListener("resize", settle);
    window.visualViewport?.addEventListener("scroll", settle);
    window.addEventListener("resize", settle);
    this.box.addEventListener("blur", settle);
    // The message box grows with its text.
    new ResizeObserver(settle).observe(this.terminal);
    settle();
  }

  private clicked(target: Element): void {
    const button = target.closest<HTMLElement>("button");
    if (!button) return;
    const { tab, ws, laptop, file } = button.dataset;
    if (tab) this.goTo(tab);
    else if (file) this.openFile(file, null, true);
    else if (ws) this.toggleWorkspace(ws);
    else if (button.classList.contains("back")) this.goBack();
    else if (button.classList.contains("again")) (this.joining ?? this.laptops.own).link.ask();
    else if (button.classList.contains("not-now")) history.back();
    else if (button.classList.contains("join")) location.hash = `join=${laptop}`;
    else if (button.classList.contains("only")) {
      this.onlyId = laptop ?? null;
      this.pressed = false;
      this.draw();
    }
  }

  private goTo(tabId: string): void {
    this.openMenu(null);
    if (filesDeep() > 0) {
      this.nextId = tabId;
      history.go(-filesDeep());
      return;
    }
    const address = `#${addressOf(tabId, this.place(tabId)?.laptop ?? null)}`;
    if (this.openId === null) history.pushState("from home", "", address);
    // From one tab to another, "Back" still leads to the overview.
    else history.replaceState(history.state, "", address);
    this.route();
  }

  private goBack(): void {
    // The phone's own back button does the same.
    if (history.state === "from home" || filesDeep() > 0) history.back();
    else if (this.view.isOpen) {
      history.replaceState(null, "", `#${addressOf(this.openId!, this.openOn)}`);
      this.route();
    } else location.hash = "";
  }

  /** Opens a file that the terminal mentions, or one with a link in another file. */
  private askForFile(name: string, beside: string | null = null): void {
    const id = newId();
    const from = beside === null ? { tab_id: this.openId } : { beside };
    if (this.openOn?.link.send({ type: "file", id, names: [name], ...from })) this.wanted = { id, file: null };
  }

  /** `instead` of the file that is open. "Back" would lead to that one otherwise. */
  private openFile(path: string, file: SharedFile | null, instead = false): void {
    this.openMenu(null);
    if (!this.openId || path === this.view.path) return;
    this.wanted = file && { id: "", file };
    const address = `#${addressOf(this.openId, this.openOn)}&file=${encodeURIComponent(path)}`;
    if (instead && this.view.isOpen) history.replaceState(history.state, "", address);
    else history.pushState({ files: filesDeep() + 1 }, "", address);
    this.route();
  }

  /** Something that is only worth a moment. */
  private say(text: string): void {
    const tabId = this.openId;
    if (!tabId) return;
    this.notes.set(tabId, text);
    this.drawForm();
    window.setTimeout(() => {
      if (this.notes.get(tabId) === text) this.notes.delete(tabId);
      this.drawForm();
    }, MENTION_MISSING_MS);
  }

  /** Opens the sheet for a new tab. "Back" closes it, so it has an address too. */
  private askForTab(): void {
    this.openMenu(null);
    location.hash = this.openId ? `${addressOf(this.openId, this.openOn)}&new` : "new";
  }

  private route(first = false): void {
    const address = new URLSearchParams(location.hash.slice(1));
    const tabId = address.get("tab");
    const laptop = tabId === null ? null : this.laptops.find(address.get("on") ?? "");
    // On a page that was loaded again, "Back" would leave it instead of closing these.
    const isNew = address.has("new") && !first;
    const joining = first ? null : this.laptops.find(address.get("join") || "none");
    if (first && (address.has("new") || address.has("join"))) {
      history.replaceState(null, "", tabId ? `#${addressOf(tabId, laptop)}` : "#");
    }
    if (joining !== this.joining) {
      this.joining?.link.stopAsking();
      this.joining = joining;
      joining?.link.ask();
    }
    if (isNew && !this.newTab.isOpen) {
      const place = this.place();
      this.newTab.open(place?.laptop ?? this.only, place?.ws.id ?? null);
    }
    else if (!isNew && this.newTab.isOpen) {
      this.newTab.hide();
      this.settle();
    }
    const next = this.nextId;
    if (next && !isNew) {
      this.nextId = null;
      this.goTo(next);
      return;
    }
    if (tabId !== this.openId) {
      if (this.openId === null && !first) history.replaceState("from home", "");
      if (this.openOn !== laptop) this.openOn?.link.send({ type: "leave" });
      this.openId = tabId;
      this.openOn = laptop;
      this.menuShows = null;
      this.closing = null;
      this.closedReason = null;
      this.names.clear();
      this.view.close();
      this.screen.clear();
      this.box.blur();
      if (tabId) {
        this.holds = true;
        this.loading = true;
        this.terminal.classList.add("settling");
        this.loadDraft();
        this.ask();
      } else this.holds = false;
    }
    this.showFile(tabId === null ? null : address.get("file"));
    this.draw();
    if (tabId) this.fitBox();
  }

  private showFile(path: string | null): void {
    const file = this.wanted?.file ?? null;
    this.wanted = null;
    if (path === null) this.view.close();
    else if (path !== this.view.path) this.view.open(this.openOn, path, file?.path === path ? file : null);
    // It has to be readable in front of both.
    (this.view.isOpen ? this.view.body : this.stage).append(this.note);
  }

  /** To the workspace beside this one, in the order of the overview. */
  private swipe(moved: number, speed: number, done: boolean): void {
    const all = this.laptops.all
      .filter((laptop) => laptop.isOpen || laptop === this.openOn)
      .flatMap((laptop) => (laptop.workspaces ?? []).map((ws) => ({ ...ws, laptop })))
      .filter((ws) => ws.tabs.length > 0);
    const at = all.findIndex((ws) => ws.tabs.some((tab) => tab.id === this.openId));
    const next = at < 0 ? undefined : all[at + (moved < 0 ? 1 : -1)];
    const goes = next !== undefined && swipedTo(moved, speed) !== 0;
    this.terminal.classList.toggle("swiping", !done);
    this.terminal.style.transform = done ? "" : `translateX(${next ? moved : moved / 4}px)`;
    this.ahead.hidden = done;
    this.ahead.className = `ahead ${moved < 0 ? "right" : "left"}${goes ? " enough" : ""}`;
    const isElsewhere = next !== undefined && next.laptop !== this.openOn;
    this.ahead.textContent = next ? next.name + (isElsewhere ? ` · ${next.laptop.name}` : "") : "No more workspaces";
    if (!done || !goes) return;
    const last = this.lastTabs.get(next.id);
    this.goTo((next.tabs.find((tab) => tab.id === last) ?? next.tabs[0]!).id);
  }

  private closeTab(tabId: string): void {
    this.openMenu(null);
    if (tabId !== this.openId || !this.openOn?.link.send({ type: "close", tab_id: tabId })) return;
    this.closing = "asked";
    this.draw();
  }

  private rename(what: "tab" | "workspace"): void {
    const { laptop, tab, ws } = this.place()!;
    const [name, target] = what === "tab" ? [tab.name, { tab_id: tab.id }] : [ws.name, { workspace_id: ws.id }];
    this.renaming.open(what, name, (next) => {
      const id = newId();
      // The list tells the new name. If the connection breaks now, it tells whether that arrived.
      if (next !== null && !laptop.link.send({ type: "rename", id, name: next, ...target })) return;
      this.renameId = id;
      this.openMenu(null);
    });
    this.openMenu("rename");
    this.renaming.focus();
  }

  private seeIfClosed(): void {
    if (this.closing !== "asked" && this.closing !== "unsure") return;
    if (!this.place()) {
      this.closing = "left";
      this.goBack();
    } else if (this.closing === "unsure") this.closing = null;
  }

  private ask(): void {
    this.openOn?.link.send({ type: "open", tab_id: this.openId });
  }

  private place(id = this.openId): Place | null {
    return id === null ? null : (this.places().find(({ tab }) => tab.id === id) ?? null);
  }

  private places(laptops = this.laptops.all): Place[] {
    return laptops.flatMap((laptop) =>
      (laptop.workspaces ?? []).flatMap((ws) => ws.tabs.map((tab) => ({ laptop, ws, tab }))));
  }

  /** The laptop that the overview is limited to. */
  private get only(): Laptop | null {
    const laptop = this.onlyId === null ? null : this.laptops.find(this.onlyId);
    return laptop?.workspaces ? laptop : null;
  }

  private get hasSeveral(): boolean {
    return this.laptops.shown.filter((l) => l.status.state !== "found").length > 1;
  }

  // ---- The terminal's width ----------------------------------------------

  /** A tab opens in the laptop's size and changes to this phone's right after.
   * It is only shown then. */
  private reveal(afterMs: number): void {
    if (!this.terminal.classList.contains("settling")) return;
    window.clearTimeout(this.revealTimer);
    this.revealTimer = window.setTimeout(() => this.terminal.classList.remove("settling"), afterMs);
  }

  /** This phone is used now, so its width counts. */
  private hold(): void {
    const size = this.screen.fits();
    if (!size) return;
    this.holds = true;
    this.openOn?.link.send({ type: "hold", ...size });
  }

  /** Fits everything into what the phone's keyboard leaves free. */
  private settle(): void {
    const view = window.visualViewport;
    // Somebody who looks at a design closely does not want to move anything.
    if (view && Math.abs(view.scale - 1) < 0.01) {
      this.root.style.height = `${view.height}px`;
      this.root.style.transform = `translateY(${view.offsetTop}px)`;
    }
    // The keyboard belongs to the sheet, and the terminal below it stays as it is.
    if (this.newTab.isOpen) {
      this.newTab.settle();
      return;
    }
    if (this.menuShows === "rename") return;
    const before = this.screen.fits();
    this.screen.layOut(document.activeElement === this.box);
    const after = this.screen.fits();
    if (!this.holds || !after || (before?.cols === after.cols && before.rows === after.rows)) return;
    // The keyboard slides, and every step in between would redraw the program.
    window.clearTimeout(this.fitTimer);
    this.fitTimer = window.setTimeout(() => {
      if (this.holds) this.hold();
    }, 250);
  }

  // ---- Typing -------------------------------------------------------------

  private buildKeys(): void {
    const keys: [string, () => string][] = [
      ["Esc", () => "\x1b"],
      ["↑", () => this.screen.arrow("A")],
      ["↓", () => this.screen.arrow("B")],
      ["Enter", () => "\r"],
      ["Tab", () => "\t"],
      ["⇧Tab", () => "\x1b[Z"],
      [LEFT, () => this.screen.arrow("D")],
      [RIGHT, () => this.screen.arrow("C")],
      ["/", () => "/"],
      ["⌫", () => "\x7f"],
      ["Ctrl+C", () => "\x03"],
    ];
    this.keys.append(this.picks);
    for (const [label, data] of keys) {
      const button = h("button", { type: "button" }, label);
      button.addEventListener("click", () => this.press(data()));
      this.keys.append(button);
      if (label === LEFT || label === RIGHT) this.sideways.push(button);
    }
  }

  private press(data: string): void {
    if (!this.openId) return;
    navigator.vibrate?.(8);
    this.notes.delete(this.openId);
    if (this.openOn?.outbox.submit(this.openId, data, true)) this.hold();
  }

  private submit(): void {
    const text = this.box.value.trim();
    if (!this.openId || !text) return;
    this.notes.delete(this.openId);
    if (this.openOn?.outbox.submit(this.openId, text)) {
      this.saveDraft(this.openId, "");
      this.loadDraft();
      this.hold();
      this.screen.jump("bottom");
    }
    this.drawForm();
  }

  private draft(tabId: string): string {
    return localStorage.getItem(`draft:${tabId}`) ?? "";
  }

  private saveDraft(tabId: string, text: string): void {
    if (text) localStorage.setItem(`draft:${tabId}`, text);
    else localStorage.removeItem(`draft:${tabId}`);
  }

  private loadDraft(): void {
    if (this.openId) this.box.value = this.draft(this.openId);
    this.fitBox();
    this.drawForm();
  }

  private forgetOldDrafts(): void {
    // The tab may be on a laptop that has not answered yet.
    if (this.laptops.shown.some((l) => !l.workspaces && l.link.isAllowed)) return;
    for (const key of Object.keys(localStorage)) {
      if (key.startsWith("draft:") && !this.place(key.slice(6))) localStorage.removeItem(key);
    }
  }

  // ---- Drawing --------------------------------------------------------------

  private draw(): void {
    const { state } = this.laptops.own.status;
    const gate = state === "compare" || state === "refused" ? this.laptops.own : this.joining;
    this.gate.hidden = gate === null;
    this.home.hidden = gate !== null || this.openId !== null;
    this.tabView.hidden = gate !== null || this.openId === null;
    this.plus.hidden = this.home.hidden || !this.laptops.all.some((l) => l.workspaces);
    this.drawBanner(gate);
    if (gate) this.drawGate(gate);
    else if (this.openId) this.drawTab();
    else this.drawHome();
    const needs = this.count("needs");
    document.title = needs > 0 ? `(${needs}) tabmux` : "tabmux";
  }

  private count(mark: Mark, except: string | null = null): number {
    return this.places().filter(({ tab }) => tab.id !== except && markOf(tab) === mark).length;
  }

  private drawBanner(gate: Laptop | null): void {
    // In the overview each laptop has a mark of its own, as long as one answers.
    const isFine = gate !== null || (this.openId === null && this.laptops.all.some((l) => l.isOpen));
    const laptop = this.openId === null ? this.laptops.own : this.openOn;
    const name = laptop?.name || "your laptop";
    let text = "";
    if (!isFine && laptop?.status.state === "lost") {
      const lostFor = performance.now() - laptop.status.since;
      if (laptop.status.reason) text = laptop.status.reason;
      else if (lostFor > PROBABLY_ASLEEP_MS) {
        text = `No answer from ${name}. It may be asleep. This page connects again by itself.`;
      } else if (lostFor > MENTION_LOSS_MS) text = "Connecting…";
    }
    if (this.banner.textContent === text) return;
    this.banner.textContent = text;
    this.banner.hidden = !text;
  }

  private drawGate(laptop: Laptop): void {
    const { status } = laptop;
    const name = (status.state === "compare" && status.laptop) || laptop.name || "your laptop";
    const isSlow = status.state === "lost" && performance.now() - status.since > PROBABLY_ASLEEP_MS;
    const key = JSON.stringify([laptop.id, name, status.state, status.state === "compare" && status.code, isSlow]);
    if (this.gate.dataset.shows === key) return;
    this.gate.dataset.shows = key;
    const notNow = laptop !== this.laptops.own && h("button", { class: "not-now" }, "Not now");
    if (status.state === "compare") {
      this.gate.replaceChildren(
        h("h1", {}, `Allow this phone on ${name}`),
        h("p", {}, "Check that the laptop shows the same number, then choose Allow there. You only do this once."),
        h("div", { class: "code" }, status.code),
        h("p", {}, "Only devices signed in to your own Tailscale can get this far."),
        notNow || "",
      );
    } else if (status.state === "refused") {
      this.gate.replaceChildren(
        h("h1", {}, "This phone was not allowed"),
        h("p", {}, "Somebody chose Refuse on the laptop, or nobody answered."),
        h("button", { class: "go again" }, "Ask again"),
        notNow || "",
      );
    } else {
      this.gate.replaceChildren(
        h("h1", {}, `Connecting to ${name}…`),
        h("p", {}, isSlow ? "No answer. The laptop may be asleep." : ""),
        notNow || "",
      );
    }
  }

  private drawHome(): void {
    const several = this.hasSeveral;
    const { only } = this;
    const minute = Math.floor(Date.now() / 60_000);
    const shown = this.laptops.shown.map((l) => [l.id, l.name, this.stateOf(l), l.workspaces]);
    const key = JSON.stringify([shown, only?.id, this.closedWorkspaces(), minute]);
    if (this.home.dataset.shows === key) return;
    this.homeOutdated = this.pressed;
    if (this.pressed) return;
    this.home.dataset.shows = key;
    const { own } = this.laptops;
    const top = h(
      "div",
      { class: "top" },
      "tabmux",
      !several && own.name && h("small", {}, h("i", { class: own.isOpen ? "dot up" : "dot" }), own.name),
    );
    const laptops = (only ? [only] : this.laptops.shown).filter((l) => l.workspaces);
    const chips = this.laptops.shown.length > 1 && this.chips(only);
    if (laptops.length === 0) {
      this.home.replaceChildren(top, chips || "");
      return;
    }
    const places = this.places(laptops);
    const needs = places.filter((p) => markOf(p.tab) === "needs");
    const done = places.filter((p) => markOf(p.tab) === "done");
    const closed = this.closedWorkspaces();
    this.home.replaceChildren(
      top,
      chips || "",
      h("h2", {}, needs.length > 0 ? "Needs you" : "Nothing needs you right now"),
      ...needs.map((p) => this.item(p, "ask")),
      ...(done.length > 0 ? [h("h2", {}, "Finished"), ...done.map((p) => this.item(p, "row"))] : []),
      ...laptops.flatMap((laptop) => [
        h("h2", {}, several ? `Workspaces on ${laptop.name}` : "Workspaces"),
        ...laptop.workspaces!.map((ws) => this.workspace(laptop, ws, !closed.includes(ws.id))),
      ]),
    );
  }

  /** What to say about a laptop that does not answer. Null while it may only take a moment. */
  private stateOf(laptop: Laptop): "open" | "found" | "offline" | "closed" | null {
    const { status } = laptop;
    if (status.state === "open" || status.state === "found") return status.state;
    if (status.state !== "lost" || performance.now() - status.since < MENTION_LOSS_MS * 2) return null;
    return laptop.online ? "closed" : "offline";
  }

  private chips(only: Laptop | null): HTMLElement {
    const several = this.hasSeveral;
    const all = several && h("button", { class: "chip only", "aria-pressed": String(only === null) }, "All");
    const rest = this.laptops.shown.map((laptop) => {
      const state = this.stateOf(laptop);
      if (!several && state !== "found") return "";
      if (state === "found") {
        return h("button", { class: "chip join", "data-laptop": laptop.id }, icon("plus", 2.4), h("span", {}, `Connect ${laptop.name}`));
      }
      const about = state === "offline" ? " · offline" : state === "closed" ? " · not open" : "";
      const chip = h(
        "button",
        { class: "chip only", "data-laptop": laptop.id, "aria-pressed": String(laptop === only) },
        h("i", { class: laptop.isOpen ? "dot up" : "dot" }),
        h("span", {}, laptop.name + about),
      );
      chip.disabled = !laptop.workspaces;
      return chip;
    });
    return h("div", { class: "chips" }, all, ...rest);
  }

  private item({ laptop, ws, tab }: Place, kind: "ask" | "row"): HTMLElement {
    const attention = tab.attention!;
    return h(
      "button",
      { class: laptop.isOpen ? kind : `${kind} stale`, "data-tab": tab.id },
      h(
        "span",
        { class: "r" },
        this.logo(tab),
        h("b", {}, tab.name),
        h("time", {}, ageText(attention.since_ms, Date.now())),
        h("span", { class: "where" }, this.hasSeveral ? `${laptop.name} · ${ws.name}` : ws.name),
        h(
          "span",
          { class: "why" },
          h("em", { class: markOf(tab)! }, reasonText(attention.reason)),
          attention.message && ` · ${attention.message}`,
        ),
      ),
    );
  }

  private workspace(laptop: Laptop, ws: PhoneWorkspace, open: boolean): HTMLElement {
    const head = h(
      "button",
      { class: open ? "ws open" : "ws", "data-ws": ws.id, "aria-expanded": String(open) },
      icon("chevron", 3),
      h("b", {}, ws.name),
      h("span", {}, open ? "" : ws.tabs.length === 1 ? "1 tab" : `${ws.tabs.length} tabs`),
      ...this.numbers(ws),
    );
    return h("div", { class: laptop.isOpen ? "group" : "group stale" }, head, open && this.tabs(ws));
  }

  private tabs(ws: PhoneWorkspace): HTMLElement {
    const rows = ws.tabs.map((tab) =>
      h(
        "button",
        { class: "row", "data-tab": tab.id, "aria-current": tab.id === this.openId && !this.view.isOpen && "true" },
        h("span", { class: "r" }, this.logo(tab), h("b", {}, tab.name), this.state(tab)),
      ),
    );
    const empty = rows.length === 0 && h("p", { class: "empty" }, "No terminals here");
    return h("div", { class: "tabs" }, ...rows, empty);
  }

  private numbers(ws: PhoneWorkspace): (HTMLElement | false)[] {
    return (["needs", "done"] as const).map((mark) => {
      const n = ws.tabs.filter((t) => markOf(t) === mark).length;
      return n > 0 && h("i", { class: `n ${mark}` }, String(n));
    });
  }

  private state(tab: PhoneTab): HTMLElement | null {
    if (tab.ended) return h("span", { class: "state" }, "ended");
    if (tab.working) return h("span", { class: "state" }, h("i", { class: "busy" }), "working");
    const mark = markOf(tab);
    return mark && h("i", { class: `mark ${mark}`, "aria-label": reasonText(tab.attention!.reason) });
  }

  private logo(tab: PhoneTab): Node {
    const agent = tab.agent ? AGENTS[tab.agent] : undefined;
    return agent ? h("img", { src: agent.logo, alt: agent.name }) : icon("shell", 2);
  }

  private closedWorkspaces(): string[] {
    return JSON.parse(localStorage.getItem(CLOSED_KEY) ?? "[]") as string[];
  }

  private toggleWorkspace(id: string): void {
    const closed = this.closedWorkspaces();
    const next = closed.includes(id) ? closed.filter((c) => c !== id) : [...closed, id];
    localStorage.setItem(CLOSED_KEY, JSON.stringify(next));
    this.pressed = false;
    this.drawHome();
  }

  private drawTab(): void {
    const place = this.place();
    const others = this.count("needs", this.openId);
    this.others.textContent = others > 0 ? String(others) : "";
    this.others.hidden = others === 0;
    // While the list is still on its way, nothing is known about the tab.
    const gone = !place && (this.openOn === null || this.openOn.workspaces !== null);
    const isForgotten = this.openOn?.status.state === "found";
    if (place) {
      const { tab, ws } = place;
      this.lastTabs.set(ws.id, tab.id);
      // Claude Code moves the chat to the background with the left one, which is too
      // easily pressed. That is in the menu instead.
      for (const key of this.sideways) key.hidden = tab.agent === "claude";
      const agent = tab.agent ? AGENTS[tab.agent]?.name : undefined;
      this.box.placeholder = agent ? `Message ${agent}` : "Type a command";
      this.box.enterKeyHint = agent ? "enter" : "send";
    }
    if (this.view.isOpen) this.drawFile(place);
    else if (place) this.drawTitle(place);
    let over = "";
    if (this.closing) over = "loading";
    else if (isForgotten) over = `This phone is no longer allowed on ${this.openOn!.name}. Go back to connect it again.`;
    else if (gone || this.closedReason) over = this.closedReason ?? "This tab was closed on the laptop.";
    else if (this.loading) over = "loading";
    else if (place?.tab.ended) over = "This program has ended. Press Enter in its tab on the laptop to start again.";
    if (this.over.dataset.shows !== over) {
      this.over.dataset.shows = over;
      this.over.replaceChildren(over === "loading" ? h("i", { class: "busy" }) : over && h("p", {}, over));
    }
    this.title.disabled = this.more.disabled = !place;
    this.drawStage();
    this.drawForm();
    this.drawMenu();
  }

  private drawTitle({ laptop, tab, ws }: Place): void {
    const key = JSON.stringify([tab.name, tab.agent, tab.working, tab.ended, tab.attention, ws.name, laptop.name]);
    if (this.title.dataset.shows === key) return;
    this.title.dataset.shows = key;
    const name = h("span", { class: "names" }, h("b", {}, tab.name), h("span", {}, [laptop.name, ws.name].filter(Boolean).join(" · ")));
    this.title.replaceChildren(this.logo(tab), name, this.state(tab) ?? "", icon("chevron", 3));
  }

  /** The bar above a file, and what its agent says below it. */
  private drawFile(place: Place | null): void {
    const { path, file, isUpdated } = this.view;
    const title = JSON.stringify([path, file?.folder, isUpdated, this.openOn?.name]);
    if (this.title.dataset.shows !== title) {
      this.title.dataset.shows = title;
      const about = isUpdated
        ? h("span", { class: "new-now", role: "status" }, "Updated")
        : h("span", {}, [file?.folder, this.openOn?.name].filter(Boolean).join(" · "));
      const name = path!.split("/").pop()!;
      this.title.replaceChildren(fileIcon(name), h("span", { class: "names" }, h("b", {}, name), about), icon("chevron", 3));
    }
    const { said } = this.view;
    const tab = place?.tab;
    const mark = tab ? markOf(tab) : null;
    const isAsking = mark === "needs";
    const key = JSON.stringify([tab?.agent, tab?.working, isAsking && tab?.attention, tab?.said]);
    if (said.dataset.shows === key) return;
    said.dataset.shows = key;
    const agent = (tab?.agent && AGENTS[tab.agent]?.name) || "The agent";
    said.disabled = true;
    if (tab && isAsking) {
      const { reason, message } = tab.attention!;
      said.disabled = false;
      said.replaceChildren(this.logo(tab), h("span", {}, h("em", { class: "needs" }, reasonText(reason)), message && ` · ${message}`));
    } else if (tab?.working) {
      said.replaceChildren(h("i", { class: "busy" }), h("span", {}, `${agent} is working…`));
    } else if (tab?.said) {
      said.disabled = false;
      said.replaceChildren(this.logo(tab), h("span", {}, tab.said));
    } else said.replaceChildren();
  }

  private openMenu(menu: PhoneApp["menuShows"]): void {
    this.menuShows = menu === this.menuShows ? null : menu;
    this.menuSince = performance.now();
    this.pressed = false;
    if (this.menuShows) this.box.blur();
    if (this.menuShows === "tabs") this.askForFiles();
    this.drawMenu();
    this.menu.scrollTop = 0;
    this.menu.querySelector("[aria-current]")?.scrollIntoView({ block: "nearest" });
  }

  private askForFiles(): void {
    const place = this.place();
    const known = this.files?.workspaceId === place?.ws.id ? this.files?.list : null;
    // A tap on one asks the laptop of the open tab, so those of others must not stay.
    this.files = null;
    if (!place?.laptop.showsFiles) return;
    const id = newId();
    if (!place.laptop.link.send({ type: "files", id, workspace_id: place.ws.id })) return;
    this.files = { id, workspaceId: place.ws.id, list: known ?? [] };
  }

  private drawMenu(): void {
    const place = this.place();
    if (!place) this.menuShows = null;
    this.menu.hidden = this.shade.hidden = this.menuShows === null;
    this.title.setAttribute("aria-expanded", String(this.menuShows === "tabs"));
    this.more.setAttribute("aria-expanded", String(this.menuShows !== null && this.menuShows !== "tabs"));
    if (!place || !this.menuShows) {
      delete this.menu.dataset.shows;
      return;
    }
    if (this.menuShows === "rename") {
      this.renaming.connected(place.laptop.isOpen);
      // Drawing it again would close the keyboard.
      if (this.menu.dataset.shows !== "rename") this.menu.replaceChildren(this.renaming.element);
      this.menu.dataset.shows = "rename";
      return;
    }
    const laptops = this.laptops.all.map((l) => [l.name, l.isOpen, l.workspaces]);
    const key = JSON.stringify([this.menuShows, this.openId, this.view.path, this.view.isSource, this.files, laptops]);
    if (this.menu.dataset.shows === key || this.pressed) return;
    this.menu.dataset.shows = key;
    const { scrollTop } = this.menu;
    this.menu.replaceChildren(
      ...(this.menuShows === "tabs" ? this.allTabs()
        : this.menuShows === "more" ? this.rareActions(place)
          : [this.closeQuestion(place)]),
    );
    this.menu.scrollTop = scrollTop;
  }

  private allTabs(): HTMLElement[] {
    const several = this.hasSeveral;
    const laptops = this.laptops.all.filter((l) => l.isOpen || l === this.openOn);
    const workspaces = laptops.flatMap((laptop) =>
      (laptop.workspaces ?? []).filter((ws) => ws.tabs.length > 0).map((ws) => ({ laptop, ws })));
    const add = h("button", { class: "add" }, icon("plus", 2.4), "New tab");
    add.addEventListener("click", () => this.askForTab());
    return [
      ...workspaces.flatMap(({ laptop, ws }) => [
        h("h2", {}, ws.name, several && h("small", {}, ` · ${laptop.name}`)),
        this.tabs(ws),
        ...(ws.id === this.files?.workspaceId ? this.listed(this.files.list) : []),
      ]),
      add,
    ];
  }

  private listed(files: ListedFile[]): HTMLElement[] {
    if (files.length === 0) return [];
    const rows = files.map((file) => h(
      "button",
      { class: "row", "data-file": file.path, "aria-current": file.path === this.view.path && "true" },
      h(
        "span",
        { class: "r" },
        fileIcon(file.name),
        h("b", {}, file.name),
        h("time", {}, ageText(file.modified_ms, Date.now())),
        h("span", { class: "where" }, file.folder),
      ),
    ));
    return [h("h2", {}, "Files ", h("small", {}, "newest first")), h("div", { class: "tabs" }, ...rows)];
  }

  private rareActions({ laptop, tab, ws }: Place): HTMLElement[] {
    const action = (name: string, about: string, run: () => void) => {
      const button = h("button", { class: "action" }, h("b", {}, name), about && h("span", {}, about));
      button.addEventListener("click", () => {
        this.openMenu(null);
        run();
      });
      return button;
    };
    if (this.view.isOpen) {
      const terminal = action("Go to the terminal", tab.name, () => this.goTo(tab.id));
      if (!this.view.file || this.view.file.kind === "image") return [terminal];
      const [name, about] = this.view.isSource ? ["Show the page", "As a browser shows it"] : ["Show the source", "The text of the file"];
      return [action(name!, about!, () => this.view.toggleSource()), terminal];
    }
    const actions = [action("Jump to the top", "", () => this.screen.jump("top"))];
    // Versions that show files know this too.
    if (laptop.showsFiles) {
      actions.push(action("Rename tab", tab.name, () => this.rename("tab")));
      actions.push(action("Rename workspace", ws.name, () => this.rename("workspace")));
    }
    if (tab.agent === "claude") {
      const about = "Shows Claude’s list of chats. This one keeps running, and Enter opens it again.";
      actions.push(action("Move to the background", about, () => this.press(this.screen.arrow("D"))));
    }
    const close = action("Close tab", "", () => this.openMenu("close"));
    close.classList.add("stop");
    return [...actions, close];
  }

  private closeQuestion({ laptop, ws, tab }: Place): HTMLElement {
    const agent = tab.agent ? AGENTS[tab.agent]?.name : undefined;
    let about = agent ? `${agent} stops.` : "Whatever runs in it stops.";
    if (tab.ended) about = "Its program has ended already.";
    else if (tab.working) about = `${agent ?? "Its program"} is still working and would stop.`;
    if (tab.closes_workspace) about += ` The workspace “${ws.name}” closes too, because this is its only tab.`;
    if (!laptop.isOpen) about = "That needs a connection to the laptop. It comes back by itself.";
    const keep = h("button", { class: "keep" }, "Keep it");
    const close = h("button", { class: "close-it" }, "Close tab");
    close.disabled = !laptop.isOpen;
    keep.addEventListener("click", () => this.openMenu(null));
    close.addEventListener("click", () => {
      if (performance.now() - this.menuSince > READING_MS) this.closeTab(tab.id);
    });
    return h("div", { class: "question" }, h("b", {}, `Close “${tab.name}”?`), h("p", {}, about), h("div", {}, keep, close));
  }

  private drawStage(): void {
    this.small.hidden = this.holds || !this.screen.isSmall;
    this.down.hidden = this.screen.isAtBottom;
    this.drawPicks();
  }

  /** The numbers to choose from, while the program waits for an answer. */
  private drawPicks(): void {
    const tab = this.place()?.tab;
    const numbers = tab && markOf(tab) === "needs" ? choices(this.screen.lines()) : [];
    if (this.picks.dataset.shows === numbers.join()) return;
    this.picks.dataset.shows = numbers.join();
    this.picks.replaceChildren(
      ...numbers.map((n) => {
        const button = h("button", { type: "button", class: "hit" }, String(n));
        button.addEventListener("click", () => this.press(String(n)));
        return button;
      }),
    );
    if (numbers.length > 0) this.keys.scrollLeft = 0;
  }

  private drawForm(): void {
    if (!this.openId) return;
    const waiting = this.openOn?.outbox.waiting(this.openId).filter((p) => !p.keys) ?? [];
    const note = this.notes.get(this.openId);
    const text = waiting.length > 0 ? `Sending “${waiting[0]!.text}”` : (note ?? "");
    this.note.textContent = text;
    this.note.classList.toggle("problem", waiting.length === 0 && !!note);
    this.note.hidden = !text;
    const usable = this.openOn?.isOpen && !this.closedReason && !this.place()?.tab.ended;
    this.sendButton.disabled = !usable || this.box.value.trim() === "";
  }

  private fitBox(): void {
    this.box.style.height = "auto";
    this.box.style.height = `${this.box.scrollHeight + 2}px`;
  }
}

function fileIcon(name: string): SVGSVGElement {
  const kind = fileKindOf(name);
  const svg = icon(kind === "image" ? "image" : "file", 1.8);
  svg.classList.add("kind", PREVIEW_KINDS[kind].style);
  return svg;
}
