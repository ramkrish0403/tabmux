import { ageText, closeQuestion, countMarks, detail, MARKS, numbers, sign, stateOf } from "../agentState";
import { h, icon } from "../dom";
import { fileGroups } from "../files";
import { fileKindOf } from "../paths";
import { pinAt, sortPins } from "../pins";
import { AWAKE_CHOICES, AWAKE_NOW, awakeText } from "../stayAwake";
import { AGENTS } from "../tabIcons";
import { agentActions, moreKeys } from "./agentActions";
import { choices, type Choice } from "./choices";
import { CopyView } from "./copyView";
import { FileView } from "./fileView";
import { Laptops, type Laptop } from "./laptops";
import type { AwakeWhen, ListedFile } from "../types";
import type { FromLaptop, PhoneTab, PhoneWorkspace, SharedFile } from "./link";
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
/** A tap must not answer a question that has only just appeared below the finger. */
const READING_MS = 400;
/** How long to say that a file was not found. */
const MENTION_MISSING_MS = 5_000;
const COPIED = "Copied";
const NEEDS_CONNECTION = "That needs a connection. It comes back by itself.";
/** The colours of the bar and of the overview, for what the phone shows above them. */
const [BAR_COLOUR, HOME_COLOUR] = ["#1c1e27", "#0f1015"];
/** What keys send. The codes for arrows depend on the program. */
const KEYS: Record<string, string | "A" | "B" | "C" | "D"> = {
  Esc: "\x1b", "↑": "A", "↓": "B", "→": "C", "←": "D", Enter: "\r", Tab: "\t", "⇧Tab": "\x1b[Z",
  "⌫": "\x7f", "/": "/", "Ctrl C": "\x03", "Ctrl O": "\x0f",
};
const ARROWS: Record<string, "up" | "down" | "left" | "right"> = { "↑": "up", "↓": "down", "←": "left", "→": "right" };
const KEY_ROW = ["Esc", "↑", "↓", "Enter", "Tab", "⇧Tab"];
/** These are often needed several times in a row. */
const REPEATED = ["←", "→", "⌫"];

type MenuKind = "tabs" | "files" | "more" | "agent" | "close" | "rename" | "move";

interface Place {
  laptop: Laptop;
  ws: PhoneWorkspace;
  tab: PhoneTab;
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
  /** The laptop for which the user chooses when it stays awake. */
  private awakeOf: Laptop | null = null;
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
  /** Opens below the bar at the top, or above the keys if it is about the agent. */
  private readonly menu = h("div", { class: "menu scroll" });
  private readonly shade = h("div", { class: "shade" });
  private menuShows: MenuKind | null = null;
  private readonly renaming = new Rename();
  /** The last request to change a name or a place. */
  private changeId = "";
  private menuSince = 0;
  /** This page asked to close the open tab. After a lost connection only the list
   * tells whether that arrived. */
  private closing: "asked" | "unsure" | "left" | null = null;
  private readonly others = h("span", { class: "number needs" });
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
  private readonly agentMore = h("button", { type: "button", class: "agent-more", "aria-haspopup": "true" }, icon("more", 3.4));
  /** The answers to choose from, while the program waits for one. */
  private readonly picks = h("div", { class: "picks", hidden: true });
  private picksSince = 0;
  private readonly note = h("div", { class: "note", role: "status" });
  private readonly box = h("textarea", { rows: "1", "aria-label": "Message", autocapitalize: "sentences" });
  private readonly sendButton = h("button", { class: "send", type: "submit", "aria-label": "Send" }, icon("send", 2.4));
  private readonly form = h("form", { class: "say" }, this.box, this.sendButton);
  private readonly stage: HTMLElement;
  private readonly tabView: HTMLElement;
  /** A file, in front of the terminal. */
  private readonly view: FileView;
  /** The text of the terminal, to copy from. */
  private readonly copying = new CopyView(() => this.say(COPIED));
  private readonly names: FileNames;
  /** The file that the user wants to see, and is not here yet. */
  private wanted: { id: string; file: SharedFile | null } | null = null;
  /** What the menu lists beside the tabs. */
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
      h("div", { class: "middle" }, this.stage, this.picks, this.keys, this.copying.element, this.view.element),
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
        if (laptop === this.awakeOf && !laptop.isOpen) this.awakeOf = null;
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
      onHold: (x, y) => this.copyText({ x, y }),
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
      || this.awakeOf !== null || this.menuShows !== null || this.newTab.isOpen || this.view.isOpen || this.copying.isOpen;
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
      case "stays_awake":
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
        if (message.id === this.changeId) this.say(message.reason);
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
    this.title.addEventListener("click", () => this.openMenu(this.lists ? null : this.view.isOpen && this.hasFiles ? "files" : "tabs"));
    this.more.addEventListener("click", () => this.openMenu("more"));
    this.agentMore.addEventListener("click", () => this.openMenu("agent"));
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
    for (const row of [this.keys, this.picks, this.sendButton, this.down]) {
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
    const { tab, ws, laptop, file, when } = button.dataset;
    if (tab) this.goTo(tab);
    else if (file) this.openFile(file, null, true);
    else if (ws) this.toggleWorkspace(ws);
    else if (when) this.stayAwake(when as AwakeWhen);
    else if (button.classList.contains("awake")) this.chooseAwake(this.laptops.find(laptop ?? ""));
    else if (button.classList.contains("back")) this.goBack();
    else if (button.classList.contains("again")) (this.joining ?? this.laptops.own).link.ask();
    else if (button.classList.contains("start-again")) {
      // The list tells once it runs.
      if (this.openId) this.openOn?.link.send({ type: "restart", id: newId(), tab_id: this.openId });
    } else if (button.classList.contains("not-now")) history.back();
    else if (button.classList.contains("join")) location.hash = `join=${laptop}`;
    else if (button.classList.contains("only")) {
      this.onlyId = laptop ?? null;
      this.pressed = false;
      this.draw();
    }
  }

  /** Opens the choices below the name of the laptop, or closes them. */
  private chooseAwake(laptop: Laptop | null): void {
    this.awakeOf = laptop === this.awakeOf ? null : laptop;
    this.pressed = false;
    this.draw();
  }

  /** The laptop says so itself once it is changed. */
  private stayAwake(when: AwakeWhen): void {
    this.awakeOf?.link.send({ type: "stay_awake", id: newId(), when });
    this.chooseAwake(null);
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
    if (this.copying.isOpen) {
      this.copying.close();
      return;
    }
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
    const opened_in = this.place()?.ws.id;
    if (this.openOn?.link.send({ type: "file", id, names: [name], opened_in, ...from })) this.wanted = { id, file: null };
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

  private copyText(finger?: { x: number; y: number }): void {
    const picked = this.screen.isLoading ? null : this.screen.pick(finger);
    if (!picked) return;
    if (finger) navigator.vibrate?.(10);
    this.copying.open(picked);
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
      this.awakeOf = null;
      this.closing = null;
      this.closedReason = null;
      this.names.clear();
      this.view.close();
      this.copying.close();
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
    else if (path !== this.view.path) {
      this.view.open(this.openOn, path, file?.path === path ? file : null, this.place()?.ws.id ?? null);
    }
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
      this.changeId = id;
      this.openMenu(null);
    });
    this.openMenu("rename");
    this.renaming.focus();
  }

  /** Asks for another place of a tab. The list tells once it has it. */
  private arrange(laptop: Laptop, message: { type: "pin"; tab_id: string; rank?: number } | { type: "move"; tab_id: string; workspace_id: string }): void {
    this.changeId = newId();
    if (!laptop.link.send({ ...message, id: this.changeId })) this.say(NEEDS_CONNECTION);
  }

  private pin({ laptop, tab }: Place): void {
    const others = sortPins(this.places().map((place) => place.tab)).filter((other) => other.id !== tab.id);
    // At the end, so nothing else has to make room.
    const [change] = pinAt(others, tab.id, others.length, Date.now());
    this.arrange(laptop, { type: "pin", tab_id: tab.id, rank: change!.rank });
  }

  /** The pinned tabs of these laptops. */
  private pinned(laptops: Laptop[]): Place[] {
    const places = this.places(laptops);
    return sortPins(places.map(({ tab }) => tab)).map((tab) => places.find((place) => place.tab === tab)!);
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
    this.screen.layOut(document.activeElement === this.box, this.picks.offsetHeight);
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
    this.keys.append(...KEY_ROW.map((name) => this.key(name)), this.agentMore);
  }

  private key(name: string): HTMLElement {
    // Not every phone has good letters for these.
    const arrow = ARROWS[name];
    const button = h("button", { type: "button", "aria-label": arrow ?? false }, arrow ? icon(arrow) : name);
    button.addEventListener("click", () => {
      if (this.menuShows && !REPEATED.includes(name)) this.openMenu(null);
      this.pressKey(name);
    });
    return button;
  }

  private pressKey(name: string): void {
    const code = KEYS[name]!;
    this.press("ABCD".includes(code) ? this.screen.arrow(code as "A" | "B" | "C" | "D") : code);
  }

  private press(data: string): void {
    if (!this.openId) return;
    navigator.vibrate?.(8);
    this.notes.delete(this.openId);
    if (this.openOn?.outbox.submit(this.openId, data, true)) this.hold();
  }

  /** Sends a message that the user has not typed. */
  private tell(text: string): void {
    if (!this.openId) return;
    this.notes.delete(this.openId);
    if (this.openOn?.outbox.submit(this.openId, text)) {
      this.hold();
      this.screen.jump("bottom");
    }
    this.drawForm();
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
    const { needs } = countMarks(this.places().map(({ tab }) => tab));
    document.title = needs > 0 ? `(${needs}) tabmux` : "tabmux";
    const colour = this.tabView.hidden ? HOME_COLOUR : BAR_COLOUR;
    document.querySelector("meta[name=theme-color]")?.setAttribute("content", colour);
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
        text = `No answer from ${name}. It may be ${laptop.isServer ? "switched off" : "asleep"}. This page connects again by itself.`;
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
    const key = JSON.stringify([laptop.id, name, laptop.isServer, status.state, status.state === "compare" && status.code, isSlow]);
    if (this.gate.dataset.shows === key) return;
    this.gate.dataset.shows = key;
    const notNow = laptop !== this.laptops.own && h("button", { class: "not-now" }, "Not now");
    if (status.state === "compare") {
      this.gate.replaceChildren(
        h("h1", {}, `Allow this phone on ${name}`),
        h("p", {}, laptop.isServer
          ? "Check that the terminal of the server shows the same number, then type y there. You only do this once."
          : "Check that the laptop shows the same number, then choose Allow there. You only do this once."),
        h("div", { class: "code" }, status.code),
        ...(laptop.isServer ? [h("p", {}, "No number there? Run ", h("code", {}, "tabmux server allow"), " on it.")] : []),
        h("p", {}, "Only devices signed in to your own Tailscale can get this far."),
        notNow || "",
      );
    } else if (status.state === "refused") {
      this.gate.replaceChildren(
        h("h1", {}, "This phone was not allowed"),
        h("p", {}, `Somebody refused it on the ${laptop.kind}, or nobody answered.`),
        h("button", { class: "go again" }, "Ask again"),
        notNow || "",
      );
    } else {
      this.gate.replaceChildren(
        h("h1", {}, `Connecting to ${name}…`),
        h("p", {}, isSlow ? `No answer. The ${laptop.kind} may be ${laptop.isServer ? "switched off" : "asleep"}.` : ""),
        notNow || "",
      );
    }
  }

  private drawHome(): void {
    const several = this.hasSeveral;
    const { only } = this;
    const minute = Math.floor(Date.now() / 60_000);
    const shown = this.laptops.shown.map((l) => [l.id, l.name, l.kind, this.stateOf(l), l.workspaces, l.staysAwake]);
    const key = JSON.stringify([shown, only?.id, this.awakeOf?.id, this.closedWorkspaces(), minute]);
    if (this.home.dataset.shows === key) return;
    this.homeOutdated = this.pressed;
    if (this.pressed) return;
    this.home.dataset.shows = key;
    const { own } = this.laptops;
    const top = h(
      "div",
      { class: "top" },
      "tabmux",
      !several && own.name && h("small", {}, icon(own.kind, 1.8), own.name),
    );
    const laptops = (only ? [only] : this.laptops.shown).filter((l) => l.workspaces);
    const chips = this.laptops.shown.length > 1 && this.chips(only);
    if (laptops.length === 0) {
      this.home.replaceChildren(top, chips || "");
      return;
    }
    const places = this.places(laptops);
    const waiting = MARKS.flatMap((mark) => places.filter(({ tab }) => stateOf(tab) === mark));
    const closed = this.closedWorkspaces();
    const pinned = this.pinned(laptops);
    this.home.replaceChildren(
      top,
      chips || "",
      h("h2", {}, waiting.length > 0 ? "Waiting for you" : "Nothing waits for you"),
      ...waiting.map((place) => this.waitingRow(place)),
      ...(pinned.length > 0 ? [pinTitle(), h("div", { class: "group" }, this.pinnedRows(pinned))] : []),
      ...laptops.flatMap((laptop) => [
        ...this.heading(laptop, several),
        ...laptop.workspaces!.map((ws) => this.workspace(laptop, ws, !closed.includes(ws.id))),
      ]),
    );
  }

  private heading(laptop: Laptop, several: boolean): Node[] {
    const title = h("h2", {}, several && icon(laptop.kind, 1.8), h("span", {}, several ? laptop.name : "Workspaces"));
    const { staysAwake: now } = laptop;
    if (!now) return [title];
    const isOpen = laptop === this.awakeOf;
    title.append(h("button", { class: "awake", "data-laptop": laptop.id, "aria-expanded": String(isOpen) },
      AWAKE_NOW[now.when], icon("chevron", 2.4)));
    if (!isOpen) return [title];
    const choices = AWAKE_CHOICES.map(([when, name]) => h(
      "button",
      { class: "row", "data-when": when, "aria-pressed": String(when === now.when) },
      h("span", { class: "about" }, h("b", {}, name), h("small", {}, awakeText({ ...now, when }, laptop.isServer))),
      when === now.when && icon("tick", 2.4),
    ));
    return [title, h("div", { class: "group choose-awake" }, h("h3", {}, "Stay awake"), ...choices)];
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
        h("span", {}, laptop.name + about),
      );
      chip.disabled = !laptop.workspaces;
      return chip;
    });
    return h("div", { class: "chips" }, all, ...rest);
  }

  private waitingRow({ laptop, ws, tab }: Place): HTMLElement {
    const where = [ws.name, this.hasSeveral && laptop.name, ageText(tab.attention!.since_ms, Date.now())];
    return h(
      "button",
      { class: laptop.isOpen ? "row ask" : "row ask stale", "data-tab": tab.id },
      this.logo(tab),
      h(
        "span",
        { class: "about" },
        h("b", {}, tab.name),
        h("small", {}, where.filter(Boolean).join(" · ")),
        h("small", { class: `why says-${stateOf(tab)}` }, detail(tab)),
      ),
      sign(stateOf(tab)),
    );
  }

  private workspace(laptop: Laptop, ws: PhoneWorkspace, open: boolean): HTMLElement {
    const head = h(
      "button",
      { class: open ? "ws open" : "ws", "data-ws": ws.id, "aria-expanded": String(open) },
      h("b", {}, ws.name),
      !open && h("small", {}, ws.tabs.length === 1 ? "1 tab" : `${ws.tabs.length} tabs`),
      !open && numbers(ws.tabs),
      icon("chevron", 2.4),
    );
    return h("div", { class: laptop.isOpen ? "group" : "group stale" }, head, open && this.tabs(ws));
  }

  private row(tab: PhoneTab, about: string, className = ""): HTMLElement {
    return h(
      "button",
      { class: "row", "data-tab": tab.id, "aria-current": tab.id === this.openId && !this.view.isOpen && "true" },
      this.logo(tab),
      h("span", { class: "about" }, h("b", {}, tab.name), about && h("small", { class: className }, about)),
      sign(stateOf(tab)),
    );
  }

  /** These say where they are, and their sign says what they do. */
  private pinnedRows(pinned: Place[]): HTMLElement {
    const rows = pinned.map(({ laptop, ws, tab }) => {
      const row = this.row(tab, [ws.name, this.hasSeveral && laptop.name].filter(Boolean).join(" · "));
      row.classList.toggle("stale", !laptop.isOpen);
      return row;
    });
    return h("div", { class: "tabs" }, ...rows);
  }

  private tabs(ws: PhoneWorkspace): HTMLElement {
    const rows = ws.tabs.map((tab) => this.row(tab, tab.ended ? "Ended" : detail(tab), `says-${stateOf(tab)}`));
    const empty = rows.length === 0 && h("p", { class: "empty" }, "No terminals here");
    return h("div", { class: "tabs" }, ...rows, empty);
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
    const others = countMarks(this.places().filter(({ tab }) => tab.id !== this.openId).map(({ tab }) => tab));
    this.others.textContent = String(others.needs);
    this.others.hidden = others.needs === 0;
    // While the list is still on its way, nothing is known about the tab.
    const gone = !place && (this.openOn === null || this.openOn.workspaces !== null);
    const isForgotten = this.openOn?.status.state === "found";
    if (place) {
      const { tab, ws } = place;
      this.lastTabs.set(ws.id, tab.id);
      if (this.files?.workspaceId !== ws.id) this.askForFiles();
      const agent = tab.agent ? AGENTS[tab.agent]?.name : undefined;
      this.agentMore.setAttribute("aria-label", agent ? `More for ${agent}` : "More keys");
      this.box.placeholder = agent ? `Message ${agent}` : "Type a command";
      this.box.enterKeyHint = agent ? "enter" : "send";
    }
    if (this.view.isOpen) this.drawFile(place);
    else if (place) this.drawTitle(place);
    let over = "";
    if (this.closing) over = "loading";
    else if (isForgotten) over = `This phone is no longer allowed on ${this.openOn!.name}. Go back to connect it again.`;
    else if (gone || this.closedReason) over = this.closedReason ?? `This tab was closed on the ${this.openOn?.kind ?? "laptop"}.`;
    else if (this.loading) over = "loading";
    else if (place?.tab.ended) over = "ended";
    if (this.over.dataset.shows !== over) {
      this.over.dataset.shows = over;
      this.over.replaceChildren(
        over === "loading" ? h("i", { class: "busy" })
          : over === "ended" ? h("p", {}, "This program has ended.", h("button", { class: "start-again" }, "Start the shell again"))
            : over && h("p", {}, over),
      );
    }
    this.title.disabled = this.more.disabled = this.agentMore.disabled = !place;
    this.drawStage();
    this.drawForm();
    this.drawMenu();
  }

  private drawTitle({ laptop, tab, ws }: Place): void {
    const key = JSON.stringify([tab.name, tab.agent, stateOf(tab), ws.name, laptop.name]);
    if (this.title.dataset.shows === key) return;
    this.title.dataset.shows = key;
    const where = [ws.name, laptop.name].filter(Boolean).join(" · ");
    const name = h("span", { class: "about" }, h("b", {}, tab.name), h("small", {}, where));
    this.title.replaceChildren(this.logo(tab), name, sign(stateOf(tab)) ?? "", icon("chevron", 2.4));
  }

  /** The bar above a file, and what its agent says below it. */
  private drawFile(place: Place | null): void {
    const { path, file, isUpdated } = this.view;
    const title = JSON.stringify([path, file?.folder, isUpdated, this.openOn?.name]);
    if (this.title.dataset.shows !== title) {
      this.title.dataset.shows = title;
      const about = isUpdated
        ? h("small", { class: "new-now", role: "status" }, "Updated")
        : h("small", {}, [file?.folder, this.openOn?.name].filter(Boolean).join(" · "));
      const name = path!.split("/").pop()!;
      this.title.replaceChildren(fileIcon(name), h("span", { class: "about" }, h("b", {}, name), about), icon("chevron", 2.4));
    }
    const { said } = this.view;
    const tab = place?.tab;
    const isAsking = tab !== undefined && stateOf(tab) === "needs";
    const key = JSON.stringify([tab?.agent, tab?.working, isAsking && tab?.attention, tab?.said]);
    if (said.dataset.shows === key) return;
    said.dataset.shows = key;
    const agent = (tab?.agent && AGENTS[tab.agent]?.name) || "The agent";
    said.disabled = true;
    if (isAsking) {
      said.disabled = false;
      said.replaceChildren(this.logo(tab), h("span", { class: "says-needs" }, detail(tab)));
    } else if (tab?.working) {
      said.replaceChildren(sign("work")!, h("span", {}, `${agent} is working…`));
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
    if (this.lists) this.askForFiles();
    this.drawMenu();
    // The own workspace comes first, and the tab in it that is open has to be there too.
    const here = this.menu.querySelector<HTMLElement>("[data-here]");
    const sides = this.menu.querySelector<HTMLElement>(".sides");
    this.menu.scrollTop = here ? here.offsetTop - (sides?.offsetHeight ?? 0) - 6 : 0;
    this.menu.querySelector("[aria-current]")?.scrollIntoView({ block: "nearest" });
  }

  /** The menu shows what else can be opened. */
  private get lists(): boolean {
    return this.menuShows === "tabs" || this.menuShows === "files";
  }

  private get hasFiles(): boolean {
    return (this.files?.list.length ?? 0) > 0;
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
    this.title.setAttribute("aria-expanded", String(this.lists));
    this.agentMore.setAttribute("aria-expanded", String(this.menuShows === "agent"));
    this.more.setAttribute("aria-expanded", String(this.menuShows !== null && this.menuShows !== "agent" && !this.lists));
    this.menu.classList.toggle("up", this.menuShows === "agent");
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
      ...(this.menuShows === "more" ? this.tabActions(place)
        : this.menuShows === "agent" ? this.agentMenu(place)
          : this.menuShows === "move" ? this.moveMenu(place)
          : this.menuShows === "close" ? [this.closeQuestion(place)]
            : [this.sides(), ...(this.menuShows === "files" ? this.listed() : this.allTabs())]),
    );
    this.menu.scrollTop = scrollTop;
  }

  /** Files get a side of their own, because they would push the workspaces away. */
  private sides(): Node | string {
    if (!this.hasFiles) return "";
    const side = (kind: "tabs" | "files", ...content: (Node | string)[]) => {
      const button = h("button", { "aria-pressed": String(this.menuShows === kind) }, ...content);
      button.addEventListener("click", () => {
        if (this.menuShows !== kind) this.openMenu(kind);
      });
      return button;
    };
    const count = h("small", {}, String(this.files!.list.length));
    return h("div", { class: "sides" }, side("tabs", "Tabs"), side("files", "Files", count));
  }

  private allTabs(): HTMLElement[] {
    const several = this.hasSeveral;
    const laptops = this.laptops.all.filter((l) => l.isOpen || l === this.openOn);
    const workspaces = laptops.flatMap((laptop) =>
      (laptop.workspaces ?? []).filter((ws) => ws.tabs.length > 0).map((ws) => ({ laptop, ws })));
    const here = this.place()?.ws.id;
    const pinned = this.pinned(laptops);
    // The menu opens at the workspace of this tab. That comes right after the pinned ones,
    // so that both are there at once.
    if (pinned.length > 0) workspaces.sort((a, b) => Number(b.ws.id === here) - Number(a.ws.id === here));
    const add = h("button", { class: "add" }, icon("plus", 2.4), "New tab");
    add.addEventListener("click", () => this.askForTab());
    return [
      ...(pinned.length > 0 ? [pinTitle(), this.pinnedRows(pinned)] : []),
      ...workspaces.flatMap(({ laptop, ws }) => [
        h("h2", { "data-here": ws.id === here && pinned.length === 0 }, ws.name, several && h("small", {}, laptop.name)),
        this.tabs(ws),
      ]),
      add,
    ];
  }

  private listed(): HTMLElement[] {
    const row = (file: ListedFile) => h(
      "button",
      { class: "row", "data-file": file.path, "aria-current": file.path === this.view.path && "true" },
      fileIcon(file.name),
      h("span", { class: "about" }, h("b", {}, file.name), h("small", {}, file.folder)),
      h("time", {}, ageText(file.modified_ms, Date.now())),
    );
    return fileGroups(this.files?.list ?? []).flatMap(([title, files]) =>
      [h("h2", {}, title), h("div", { class: "tabs" }, ...files.map(row))]);
  }

  private action(picture: Node | null, name: string, about: string, run: () => void): HTMLButtonElement {
    const words = h("span", { class: "about" }, h("b", {}, name), about && h("small", {}, about));
    const button = h("button", { class: "row action" }, picture, words);
    button.addEventListener("click", () => {
      this.openMenu(null);
      run();
    });
    return button;
  }

  /** What concerns the tab itself, or the file in front of it. */
  private tabActions(place: Place): HTMLElement[] {
    const { laptop, tab, ws } = place;
    if (this.view.isOpen) {
      const title = h("h2", {}, "This file");
      const chat = this.action(this.logo(tab), tab.agent ? "Go to the chat" : "Go to the terminal", tab.name, () => this.goTo(tab.id));
      if (!this.view.file || this.view.file.kind === "image") return [title, chat];
      const [name, about] = this.view.isSource ? ["Show the page", "As a browser shows it"] : ["Show the source", "The text of the file"];
      return [title, this.action(icon("file", 1.8), name!, about!, () => this.view.toggleSource()), chat];
    }
    const actions = [
      h("h2", {}, "This tab"),
      ...(laptop.arrangesTabs ? this.arrangeActions(place) : []),
      this.action(icon("copy", 1.8), "Copy text", "Or hold a word in the terminal", () => this.copyText()),
      this.action(icon("up", 1.8), "Jump to the top", "", () => this.screen.jump("top")),
    ];
    // Versions that show files know this too.
    if (laptop.showsFiles) {
      actions.push(this.action(icon("pencil", 1.8), "Rename tab", tab.name, () => this.rename("tab")));
      actions.push(this.action(icon("folder", 1.8), "Rename workspace", ws.name, () => this.rename("workspace")));
    }
    const close = this.action(icon("close", 1.8), "Close tab", "", () => this.openMenu("close"));
    close.classList.add("stop");
    return [...actions, close];
  }

  private arrangeActions(place: Place): HTMLElement[] {
    const { laptop, tab } = place;
    const isAlone = laptop.workspaces!.length < 2;
    const pin = tab.pinned != null
      ? this.action(icon("pin", 1.8), "Unpin", "", () => this.arrange(laptop, { type: "pin", tab_id: tab.id }))
      : this.action(icon("pin", 1.8), "Pin", "Keeps it at the top of the list", () => this.pin(place));
    const move = this.action(icon("right", 1.8), "Move to…", isAlone ? `There is no other workspace on ${laptop.name}` : "", () => this.openMenu("move"));
    move.disabled = isAlone;
    return [pin, move];
  }

  private moveMenu({ laptop, tab, ws: here }: Place): HTMLElement[] {
    return [h("h2", {}, "Move to"), ...laptop.workspaces!.map((ws) => {
      const button = this.action(icon("folder", 1.8), ws.name, ws === here ? "It is here now" : "", () =>
        this.arrange(laptop, { type: "move", tab_id: tab.id, workspace_id: ws.id }));
      // It appears below the finger that has just opened it.
      button.addEventListener("click", (ev) => {
        if (performance.now() - this.menuSince < READING_MS) ev.stopImmediatePropagation();
      }, { capture: true });
      button.disabled = ws === here;
      return button;
    })];
  }

  /** How to work with the agent in the tab, and the keys that have no room in the row. */
  private agentMenu({ tab }: Place): HTMLElement[] {
    const isAsking = stateOf(tab) === "needs";
    const actions = agentActions(tab.agent).map(({ name, about, does, isKey }) => {
      const button = this.action(null, name, about, () => (isKey ? this.pressKey(does) : this.tell(does)));
      // What is typed now would answer the question.
      button.disabled = isAsking;
      return button;
    });
    const keys = h("div", { class: "keys" }, ...moreKeys(tab.agent, isAsking).map((name) => this.key(name)));
    if (actions.length === 0) return [h("h2", {}, "More keys"), keys];
    return [
      h("h1", {}, AGENTS[tab.agent!]!.name),
      h("p", {}, isAsking ? "Answer its question first, then these work again" : "How you work with it"),
      ...actions,
      h("h2", {}, "More keys"),
      keys,
    ];
  }

  private closeQuestion({ laptop, ws, tab }: Place): HTMLElement {
    const agent = tab.agent ? AGENTS[tab.agent]?.name : undefined;
    let about = agent ? `${agent} stops.` : "Whatever runs in it stops.";
    if (tab.ended) about = "Its program has ended already.";
    else about = closeQuestion([{ ...tab, agentName: agent ?? "Its program" }]) ?? about;
    if (tab.closes_workspace) about += ` The workspace “${ws.name}” closes too, because this is its only tab.`;
    if (!laptop.isOpen) about = NEEDS_CONNECTION;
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

  private drawPicks(): void {
    const tab = this.place()?.tab;
    const isAsking = tab !== undefined && stateOf(tab) === "needs";
    const answers: Choice[] = isAsking ? choices(this.screen.lines(), this.screen.cols) : [];
    const key = JSON.stringify(answers);
    if ((this.picks.dataset.shows ?? "[]") === key) return;
    this.picks.dataset.shows = key;
    this.picksSince = performance.now();
    this.picks.hidden = answers.length === 0;
    this.picks.replaceChildren(
      ...answers.map(({ number, text }) => {
        const button = h("button", { type: "button", class: "hit" }, h("b", {}, String(number)), h("span", {}, text));
        button.addEventListener("click", () => {
          if (performance.now() - this.picksSince > READING_MS) this.press(String(number));
        });
        return button;
      }),
    );
    this.picks.scrollTop = this.picks.scrollLeft = 0;
  }

  private drawForm(): void {
    if (!this.openId) return;
    const waiting = this.openOn?.outbox.waiting(this.openId).filter((p) => !p.keys) ?? [];
    const note = this.notes.get(this.openId);
    const text = waiting.length > 0 ? `Sending “${waiting[0]!.text}”` : (note ?? "");
    this.note.textContent = text;
    this.note.classList.toggle("problem", waiting.length === 0 && !!note && note !== COPIED);
    this.note.hidden = !text;
    const usable = this.openOn?.isOpen && !this.closedReason && !this.place()?.tab.ended;
    this.sendButton.disabled = !usable || this.box.value.trim() === "";
  }

  private fitBox(): void {
    this.box.style.height = "auto";
    this.box.style.height = `${this.box.scrollHeight + 2}px`;
  }
}

function pinTitle(): HTMLElement {
  return h("h2", {}, icon("pin", 1.8), h("span", {}, "Pinned"));
}

function fileIcon(name: string): SVGSVGElement {
  return icon(fileKindOf(name) === "image" ? "image" : "file", 1.8);
}
