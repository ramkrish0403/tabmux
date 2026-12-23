import { ageText, reasonText, type Mark } from "../attention";
import { AGENTS } from "../tabIcons";
import { choices } from "./choices";
import { h, icon } from "../dom";
import { Link, type FromLaptop, type PhoneTab, type PhoneWorkspace, type Status } from "./link";
import { NewTab } from "./newTab";
import { Outbox } from "./outbox";
import { Screen } from "./screen";
import { swipedTo } from "./swipe";

/** Shorter interruptions are not worth a word. */
const MENTION_LOSS_MS = 1_500;
const PROBABLY_ASLEEP_MS = 12_000;
const CLOSED_KEY = "closed-workspaces";
/** The second tap of a quick double tap must not answer a question nobody has read. */
const READING_MS = 400;
const LEFT = "←";
const RIGHT = "→";

interface Place {
  ws: PhoneWorkspace;
  tab: PhoneTab;
}

function markOf(tab: PhoneTab): Mark | null {
  if (!tab.attention) return null;
  return tab.attention.reason === "finished" ? "done" : "needs";
}

export class PhoneApp {
  private readonly link: Link;
  private readonly outbox: Outbox;
  private readonly screen: Screen;
  private status: Status = { state: "lost", since: performance.now(), reason: null };
  private laptop = "";
  private workspaces: PhoneWorkspace[] | null = null;
  /** The tab on the screen. */
  private openId: string | null = null;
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
  private menuShows: "tabs" | "more" | "close" | null = null;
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
  private readonly tabView: HTMLElement;
  private readonly plus = h("button", { class: "plus" }, icon("plus", 2.6), "New tab");
  private readonly newTab: NewTab;
  /** A new tab that opens as soon as its sheet is gone. */
  private nextId: string | null = null;

  constructor(private readonly root: HTMLElement) {
    this.tabView = h(
      "section",
      { class: "tab" },
      h("header", { class: "head" }, h("button", { class: "back", "aria-label": "Back" }, icon("back"), this.others), this.title, this.more),
      h("div", { class: "stage" }, this.terminal, this.touch, this.small, this.down, this.over, this.ahead, this.note),
      this.keys,
      this.form,
      this.shade,
      this.menu,
    );
    this.newTab = new NewTab({
      send: (request) => this.link.send(request),
      close: () => history.back(),
      created: (tabId) => {
        this.nextId = tabId;
        history.back();
      },
    });
    root.append(this.banner, this.home, this.plus, this.tabView, this.gate, this.newTab.element);
    this.link = new Link({
      onWelcome: (startId, laptop) => {
        this.laptop = laptop;
        this.outbox.connected(startId);
        this.newTab.connected(startId);
        if (this.openId) this.ask(this.openId);
      },
      onMessage: (message) => this.receive(message),
      onOutput: (bytes) => this.screen.write(bytes),
      onStatus: (status) => {
        this.status = status;
        if (status.state !== "open") {
          this.outbox.disconnected();
          this.newTab.disconnected();
          if (this.closing === "asked") this.closing = "unsure";
        }
        this.draw();
      },
    });
    this.outbox = new Outbox(localStorage, {
      send: (request) => this.link.send(request),
      onChanged: () => this.drawForm(),
      onReturned: (tabId, text, reason) => {
        this.notes.set(tabId, reason);
        if (text) this.saveDraft(tabId, [this.draft(tabId), text].filter(Boolean).join("\n"));
        if (tabId === this.openId) this.loadDraft();
        this.drawForm();
      },
    });
    this.screen = new Screen(this.terminal, this.touch, {
      onKeys: (data) => this.openId && this.link.send({ type: "keys", tab_id: this.openId, data }),
      onTap: () => {
        if (this.screen.isSmall) this.hold();
        else this.box.blur();
      },
      onSwipe: (moved, speed, done) => this.swipe(moved, speed, done),
      onChanged: () => this.drawStage(),
    });
    this.buildKeys();
    this.bind();
  }

  public start(): void {
    this.route(true);
    this.link.start();
    window.setInterval(() => this.draw(), 1000);
  }

  private receive(message: FromLaptop): void {
    switch (message.type) {
      case "state":
        this.workspaces = message.workspaces;
        this.newTab.update(message.workspaces);
        this.forgetOldDrafts();
        this.seeIfClosed();
        this.draw();
        break;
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
      case "created":
      case "folder":
      case "no_folder":
        this.newTab.answered(message);
        break;
      default:
        if (message.type === "failed" && this.newTab.answered(message)) break;
        this.outbox.answered(message);
    }
  }

  // ---- Where the user is -------------------------------------------------

  private bind(): void {
    window.addEventListener("hashchange", () => this.route());
    document.addEventListener("visibilitychange", () => {
      if (document.hidden) {
        this.link.send({ type: "away" });
        return;
      }
      this.link.wake();
      // The user is back, so the terminal gets the phone's width again.
      if (this.openId) {
        this.holds = true;
        this.ask(this.openId);
      }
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
    const { tab, ws } = button.dataset;
    if (tab) this.goTo(tab);
    else if (ws) this.toggleWorkspace(ws);
    else if (button.classList.contains("back")) this.goBack();
    else if (button.classList.contains("again")) this.link.askAgain();
  }

  private goTo(tabId: string): void {
    this.openMenu(null);
    if (this.openId === null) history.pushState("from home", "", `#tab=${tabId}`);
    // From one tab to another, "Back" still leads to the overview.
    else history.replaceState(history.state, "", `#tab=${tabId}`);
    this.route();
  }

  private goBack(): void {
    // The phone's own back button does the same.
    if (history.state === "from home") history.back();
    else location.hash = "";
  }

  /** Opens the sheet for a new tab. "Back" closes it, so it has an address too. */
  private askForTab(): void {
    this.openMenu(null);
    location.hash = this.openId ? `tab=${this.openId}&new` : "new";
  }

  private route(first = false): void {
    const [, tabId = null, flag] = /^#(?:tab=([\w-]+))?&?(new)?$/.exec(location.hash) ?? [];
    // On a page that was loaded again, "Back" would leave it instead of closing the sheet.
    const isNew = flag !== undefined && !first;
    if (flag && first) history.replaceState(null, "", tabId ? `#tab=${tabId}` : "#");
    if (isNew && !this.newTab.isOpen) this.newTab.open(this.place()?.ws.id ?? null);
    else if (!isNew && this.newTab.isOpen) {
      this.newTab.hide();
      this.settle();
      const next = this.nextId;
      this.nextId = null;
      if (next) {
        this.goTo(next);
        return;
      }
    }
    if (tabId !== this.openId) {
      if (this.openId === null && !first) history.replaceState("from home", "");
      this.openId = tabId;
      this.menuShows = null;
      this.closing = null;
      this.closedReason = null;
      this.screen.clear();
      this.box.blur();
      if (tabId) {
        this.holds = true;
        this.loading = true;
        this.terminal.classList.add("settling");
        this.loadDraft();
        this.ask(tabId);
      } else {
        this.holds = false;
        this.link.send({ type: "leave" });
      }
    }
    this.draw();
    if (tabId) this.fitBox();
  }

  /** To the workspace beside this one, in the order of the overview. */
  private swipe(moved: number, speed: number, done: boolean): void {
    const all = (this.workspaces ?? []).filter((ws) => ws.tabs.length > 0);
    const at = all.findIndex((ws) => ws.tabs.some((tab) => tab.id === this.openId));
    const next = at < 0 ? undefined : all[at + (moved < 0 ? 1 : -1)];
    const goes = next !== undefined && swipedTo(moved, speed) !== 0;
    this.terminal.classList.toggle("swiping", !done);
    this.terminal.style.transform = done ? "" : `translateX(${next ? moved : moved / 4}px)`;
    this.ahead.hidden = done;
    this.ahead.className = `ahead ${moved < 0 ? "right" : "left"}${goes ? " enough" : ""}`;
    this.ahead.textContent = next?.name ?? "No more workspaces";
    if (!done || !goes) return;
    const last = this.lastTabs.get(next.id);
    this.goTo((next.tabs.find((tab) => tab.id === last) ?? next.tabs[0]!).id);
  }

  private closeTab(tabId: string): void {
    this.openMenu(null);
    if (tabId !== this.openId || !this.link.send({ type: "close", tab_id: tabId })) return;
    this.closing = "asked";
    this.draw();
  }

  private seeIfClosed(): void {
    if (this.closing !== "asked" && this.closing !== "unsure") return;
    if (!this.place()) {
      this.closing = "left";
      this.goBack();
    } else if (this.closing === "unsure") this.closing = null;
  }

  private ask(tabId: string): void {
    this.link.send({ type: "open", tab_id: tabId });
  }

  private place(id = this.openId): Place | null {
    for (const ws of this.workspaces ?? []) {
      const tab = ws.tabs.find((t) => t.id === id);
      if (tab) return { ws, tab };
    }
    return null;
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
    this.link.send({ type: "hold", ...size });
  }

  /** Fits everything into what the phone's keyboard leaves free. */
  private settle(): void {
    const view = window.visualViewport;
    if (view) {
      this.root.style.height = `${view.height}px`;
      this.root.style.transform = `translateY(${view.offsetTop}px)`;
    }
    // The keyboard belongs to the sheet, and the terminal below it stays as it is.
    if (this.newTab.isOpen) {
      this.newTab.settle();
      return;
    }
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
    if (this.outbox.submit(this.openId, data, true)) this.hold();
  }

  private submit(): void {
    const text = this.box.value.trim();
    if (!this.openId || !text) return;
    this.notes.delete(this.openId);
    if (this.outbox.submit(this.openId, text)) {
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
    for (const key of Object.keys(localStorage)) {
      if (key.startsWith("draft:") && !this.place(key.slice(6))) localStorage.removeItem(key);
    }
  }

  // ---- Drawing --------------------------------------------------------------

  private draw(): void {
    const { state } = this.status;
    const asking = state === "compare" || state === "refused";
    this.gate.hidden = !asking;
    this.home.hidden = asking || this.openId !== null;
    this.tabView.hidden = asking || this.openId === null;
    this.plus.hidden = this.home.hidden || !this.workspaces;
    this.drawBanner();
    if (asking) this.drawGate();
    else if (this.openId) this.drawTab();
    else this.drawHome();
    const needs = this.count("needs");
    document.title = needs > 0 ? `(${needs}) tabmux` : "tabmux";
  }

  private count(mark: Mark, except: string | null = null): number {
    const tabs = (this.workspaces ?? []).flatMap((ws) => ws.tabs);
    return tabs.filter((t) => t.id !== except && markOf(t) === mark).length;
  }

  private drawBanner(): void {
    const laptop = this.laptop || "your laptop";
    let text = "";
    if (this.status.state === "lost") {
      const lostFor = performance.now() - this.status.since;
      if (this.status.reason) text = this.status.reason;
      else if (lostFor > PROBABLY_ASLEEP_MS) {
        text = `No answer from ${laptop}. It may be asleep. This page connects again by itself.`;
      } else if (lostFor > MENTION_LOSS_MS) text = "Connecting…";
    }
    if (this.banner.textContent === text) return;
    this.banner.textContent = text;
    this.banner.hidden = !text;
  }

  private drawGate(): void {
    const { status } = this;
    const key = JSON.stringify(status);
    if (this.gate.dataset.shows === key) return;
    this.gate.dataset.shows = key;
    if (status.state === "compare") {
      this.gate.replaceChildren(
        h("h1", {}, `Allow this phone on ${status.laptop || "your laptop"}`),
        h("p", {}, "Check that the laptop shows the same number, then choose Allow there. You only do this once."),
        h("div", { class: "code" }, status.code),
        h("p", {}, "Only devices signed in to your own Tailscale can get this far."),
      );
    } else {
      this.gate.replaceChildren(
        h("h1", {}, "This phone was not allowed"),
        h("p", {}, "Somebody chose Refuse on the laptop, or nobody answered."),
        h("button", { class: "go again" }, "Ask again"),
      );
    }
  }

  private drawHome(): void {
    const lost = this.status.state !== "open";
    const minute = Math.floor(Date.now() / 60_000);
    const key = JSON.stringify([this.workspaces, this.closedWorkspaces(), this.laptop, lost, minute]);
    if (this.home.dataset.shows === key) return;
    this.homeOutdated = this.pressed;
    if (this.pressed) return;
    this.home.dataset.shows = key;
    const top = h(
      "div",
      { class: "top" },
      "tabmux",
      this.laptop && h("small", {}, h("i", { class: lost ? "dot" : "dot up" }), this.laptop),
    );
    if (!this.workspaces) {
      this.home.replaceChildren(top);
      return;
    }
    const places = this.workspaces.flatMap((ws) => ws.tabs.map((tab): Place => ({ ws, tab })));
    const needs = places.filter((p) => markOf(p.tab) === "needs");
    const done = places.filter((p) => markOf(p.tab) === "done");
    const closed = this.closedWorkspaces();
    this.home.replaceChildren(
      top,
      h("h2", {}, needs.length > 0 ? "Needs you" : "Nothing needs you right now"),
      ...needs.map((p) => this.item(p, "ask")),
      ...(done.length > 0 ? [h("h2", {}, "Finished"), ...done.map((p) => this.item(p, "row"))] : []),
      h("h2", {}, "Workspaces"),
      ...this.workspaces.map((ws) => this.workspace(ws, !closed.includes(ws.id))),
    );
    this.home.classList.toggle("stale", lost);
  }

  private item({ ws, tab }: Place, kind: "ask" | "row"): HTMLElement {
    const attention = tab.attention!;
    return h(
      "button",
      { class: kind, "data-tab": tab.id },
      h(
        "span",
        { class: "r" },
        this.logo(tab),
        h("b", {}, tab.name),
        h("time", {}, ageText(attention.since_ms, Date.now())),
        h("span", { class: "where" }, ws.name),
        h(
          "span",
          { class: "why" },
          h("em", { class: markOf(tab)! }, reasonText(attention.reason)),
          attention.message && ` · ${attention.message}`,
        ),
      ),
    );
  }

  private workspace(ws: PhoneWorkspace, open: boolean): HTMLElement {
    const head = h(
      "button",
      { class: open ? "ws open" : "ws", "data-ws": ws.id, "aria-expanded": String(open) },
      icon("chevron", 3),
      h("b", {}, ws.name),
      h("span", {}, open ? "" : ws.tabs.length === 1 ? "1 tab" : `${ws.tabs.length} tabs`),
      ...this.numbers(ws),
    );
    return h("div", { class: "group" }, head, open && this.tabs(ws));
  }

  private tabs(ws: PhoneWorkspace): HTMLElement {
    const rows = ws.tabs.map((tab) =>
      h(
        "button",
        { class: "row", "data-tab": tab.id, "aria-current": tab.id === this.openId && "true" },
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
    const gone = this.workspaces !== null && !place;
    if (place) {
      const { tab, ws } = place;
      this.lastTabs.set(ws.id, tab.id);
      const name = h("span", { class: "names" }, h("b", {}, tab.name), h("span", {}, [this.laptop, ws.name].filter(Boolean).join(" · ")));
      const key = JSON.stringify([tab.name, tab.agent, tab.working, tab.ended, tab.attention, ws.name, this.laptop]);
      if (this.title.dataset.shows !== key) {
        this.title.dataset.shows = key;
        this.title.replaceChildren(this.logo(tab), name, this.state(tab) ?? "", icon("chevron", 3));
      }
      // Claude Code moves the chat to the background with the left one, which is too
      // easily pressed. That is in the menu instead.
      for (const key of this.sideways) key.hidden = tab.agent === "claude";
      const agent = tab.agent ? AGENTS[tab.agent]?.name : undefined;
      this.box.placeholder = agent ? `Message ${agent}` : "Type a command";
      this.box.enterKeyHint = agent ? "enter" : "send";
    }
    let over = "";
    if (this.closing) over = "loading";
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

  private openMenu(menu: PhoneApp["menuShows"]): void {
    this.menuShows = menu === this.menuShows ? null : menu;
    this.menuSince = performance.now();
    this.pressed = false;
    if (this.menuShows) this.box.blur();
    this.drawMenu();
    this.menu.scrollTop = 0;
    this.menu.querySelector("[aria-current]")?.scrollIntoView({ block: "nearest" });
  }

  private drawMenu(): void {
    const place = this.place();
    if (!place) this.menuShows = null;
    this.menu.hidden = this.shade.hidden = this.menuShows === null;
    this.title.setAttribute("aria-expanded", String(this.menuShows === "tabs"));
    this.more.setAttribute("aria-expanded", String(this.menuShows === "more" || this.menuShows === "close"));
    if (!place || !this.menuShows) {
      delete this.menu.dataset.shows;
      return;
    }
    const key = JSON.stringify([this.menuShows, this.openId, this.workspaces, this.link.isOpen]);
    if (this.menu.dataset.shows === key || this.pressed) return;
    this.menu.dataset.shows = key;
    const { scrollTop } = this.menu;
    this.menu.replaceChildren(
      ...(this.menuShows === "tabs" ? this.allTabs()
        : this.menuShows === "more" ? this.rareActions(place.tab)
          : [this.closeQuestion(place)]),
    );
    this.menu.scrollTop = scrollTop;
  }

  private allTabs(): HTMLElement[] {
    const workspaces = this.workspaces!.filter((ws) => ws.tabs.length > 0);
    const add = h("button", { class: "add" }, icon("plus", 2.4), "New tab");
    add.addEventListener("click", () => this.askForTab());
    return [...workspaces.flatMap((ws) => [h("h2", {}, ws.name), this.tabs(ws)]), add];
  }

  private rareActions(tab: PhoneTab): HTMLElement[] {
    const action = (name: string, about: string, run: () => void) => {
      const button = h("button", { class: "action" }, h("b", {}, name), about && h("span", {}, about));
      button.addEventListener("click", () => {
        this.openMenu(null);
        run();
      });
      return button;
    };
    const actions = [action("Jump to the top", "", () => this.screen.jump("top"))];
    if (tab.agent === "claude") {
      const about = "Shows Claude’s list of chats. This one keeps running, and Enter opens it again.";
      actions.push(action("Move to the background", about, () => this.press(this.screen.arrow("D"))));
    }
    const close = action("Close tab", "", () => this.openMenu("close"));
    close.classList.add("stop");
    return [...actions, close];
  }

  private closeQuestion({ ws, tab }: Place): HTMLElement {
    const agent = tab.agent ? AGENTS[tab.agent]?.name : undefined;
    let about = agent ? `${agent} stops.` : "Whatever runs in it stops.";
    if (tab.ended) about = "Its program has ended already.";
    else if (tab.working) about = `${agent ?? "Its program"} is still working and would stop.`;
    if (tab.closes_workspace) about += ` The workspace “${ws.name}” closes too, because this is its only tab.`;
    if (!this.link.isOpen) about = "That needs a connection to the laptop. It comes back by itself.";
    const keep = h("button", { class: "keep" }, "Keep it");
    const close = h("button", { class: "close-it" }, "Close tab");
    close.disabled = !this.link.isOpen;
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
    const waiting = this.outbox.waiting(this.openId).filter((p) => !p.keys);
    const note = this.notes.get(this.openId);
    const text = waiting.length > 0 ? `Sending “${waiting[0]!.text}”` : (note ?? "");
    this.note.textContent = text;
    this.note.classList.toggle("problem", waiting.length === 0 && !!note);
    this.note.hidden = !text;
    const usable = this.link?.isOpen && !this.closedReason && !this.place()?.tab.ended;
    this.sendButton.disabled = !usable || this.box.value.trim() === "";
  }

  private fitBox(): void {
    this.box.style.height = "auto";
    this.box.style.height = `${this.box.scrollHeight + 2}px`;
  }
}
