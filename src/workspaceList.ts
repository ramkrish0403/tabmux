import { numbers } from "./agentState";
import { rowText, telling } from "./attention";
import { h, icon } from "./dom";
import { renameField } from "./renameField";
import { getActiveWorkspace, isAwayFrom } from "./state";
import type { LaptopDto, StateSnapshot, TabDto, WorkspaceDto } from "./types";

export interface WorkspaceListHooks {
  tabIcon: (tab: TabDto, place: string) => Element | null;
  select: (ws: WorkspaceDto) => void;
  startRename: (ws: WorkspaceDto) => void;
  renamed: (ws: WorkspaceDto, name: string | null) => void;
  /** Opens its menu, under a button or at the mouse. */
  menu: (ws: WorkspaceDto, at: HTMLElement | MouseEvent) => void;
  laptopMenu: (laptop: LaptopDto, at: MouseEvent) => void;
  /** On this computer if none is given. */
  newWorkspace: (laptop: LaptopDto | null) => void;
  connect: (laptop: LaptopDto) => void;
  fold: (laptop: LaptopDto) => void;
}

export interface WorkspaceListView {
  folded: ReadonlySet<string>;
  /** The workspace whose name is being typed. */
  renaming: string | null;
  /** The one whose menu is open. */
  menuOf: string | null;
}

/** The workspaces under the names of their computers. */
export function workspaceList(state: StateSnapshot, view: WorkspaceListView, hooks: WorkspaceListHooks): HTMLElement[] {
  const own = heading(null, state.computer ?? "This laptop", addButton(state.computer ?? "this laptop", () => hooks.newWorkspace(null)));
  const rows = (laptop: LaptopDto | null) =>
    (laptop ?? state).workspaces.map((ws) => workspaceRow(state, ws, laptop, view, hooks));
  const others = (state.laptops ?? []).flatMap((laptop) => {
    if (["found", "asking", "too_old"].includes(laptop.status)) return [laptopToConnect(laptop, hooks)];
    return [laptopHeading(state, laptop, view, hooks), ...(view.folded.has(laptop.id) ? [] : rows(laptop))];
  });
  return [own, ...rows(null), ...others];
}

/** `laptop` is null for this one. */
function heading(laptop: LaptopDto | null, name: string, ...more: (Node | null | false)[]): HTMLElement {
  return h("div", { class: "computer" }, computerIcon(laptop), h("b", {}, name), ...more);
}

/** The sign of a computer: a server has no window. */
export function computerIcon(laptop: LaptopDto | null): SVGElement {
  return icon(laptop?.server ? "server" : "laptop", 2);
}

function addButton(name: string, action: () => void): HTMLElement {
  const label = `New workspace on ${name}`;
  const button = h("button", { class: "square", title: label, "aria-label": label }, icon("plus", 2));
  button.addEventListener("click", (ev) => {
    ev.stopPropagation();
    action();
  });
  return button;
}

function laptopHeading(state: StateSnapshot, laptop: LaptopDto, view: WorkspaceListView, hooks: WorkspaceListHooks): HTMLElement {
  const isFolded = view.folded.has(laptop.id);
  const isAway = isAwayFrom(laptop);
  const status = laptop.server
    ? { asleep: "no answer", closed: "stopped", connecting: "connecting…" }[laptop.status as string]
    : { asleep: "asleep", closed: "closed", connecting: "connecting…" }[laptop.status as string];
  const activeId = getActiveWorkspace(state)?.id;
  const row = heading(laptop, laptop.name,
    status ? h("small", {}, status) : null,
    isFolded && numbers(laptop.workspaces.flatMap((ws) => telling(state, ws))),
    !isAway && addButton(laptop.name, () => hooks.newWorkspace(laptop)),
  );
  row.classList.add("laptop");
  row.classList.toggle("folded", isFolded);
  row.classList.toggle("away", isAway);
  row.classList.toggle("active", isFolded && laptop.workspaces.some((ws) => ws.id === activeId));
  row.dataset.laptop = laptop.id;
  row.title = `${isFolded ? "Show" : "Hide"} the workspaces on ${laptop.name}`;
  row.prepend(icon("chevron", 2.4));
  row.addEventListener("click", () => hooks.fold(laptop));
  row.addEventListener("contextmenu", (ev) => {
    ev.preventDefault();
    hooks.laptopMenu(laptop, ev);
  });
  return row;
}

function laptopToConnect(laptop: LaptopDto, hooks: WorkspaceListHooks): HTMLElement {
  const text = {
    found: `Connect ${laptop.name}`,
    asking: `Waiting for ${laptop.name}…`,
    too_old: `Update tabmux on ${laptop.name}`,
  }[laptop.status as "found" | "asking" | "too_old"];
  const row = h("button", { class: "laptop-connect", "data-laptop": laptop.id }, computerIcon(laptop), h("span", {}, text));
  row.addEventListener("click", () => hooks.connect(laptop));
  return row;
}

/** `laptop` is the one it is on, if that is another one. */
function workspaceRow(
  state: StateSnapshot,
  ws: WorkspaceDto,
  laptop: LaptopDto | null,
  view: WorkspaceListView,
  hooks: WorkspaceListHooks,
): HTMLElement {
  const isAway = laptop !== null && isAwayFrom(laptop);
  const isActive = getActiveWorkspace(state)?.id === ws.id;
  const row = h("div", { class: `ws-item${isActive ? " active" : ""}${isAway ? " away" : ""}` });
  if (view.renaming === ws.id) {
    row.append(renameField(ws.name, (name) => hooks.renamed(ws, name)));
    return row;
  }

  row.dataset.peek = ws.id;
  const says = rowText(state, ws);
  const label = `More for ${ws.name}`;
  const more = h("button", { class: `square more${view.menuOf === ws.id ? " open" : ""}`, "aria-label": label }, icon("more", 3.2));
  row.append(
    h("div", { class: "ws-content" },
      h("b", { class: "ws-title" }, ws.name),
      h("small", { class: "ws-subtitle" },
        says.tab && hooks.tabIcon(says.tab, "sidebar"),
        h("span", { class: says.state ? `says-${says.state}` : "" }, says.text)),
    ),
  );
  const count = numbers(telling(state, ws));
  if (count) row.append(count);

  row.addEventListener("click", () => hooks.select(ws));
  if (isAway) return row;
  row.append(more);
  more.addEventListener("click", (ev) => {
    ev.stopPropagation();
    hooks.menu(ws, more);
  });
  more.addEventListener("dblclick", (ev) => ev.stopPropagation());
  row.addEventListener("contextmenu", (ev) => {
    ev.preventDefault();
    hooks.menu(ws, ev);
  });
  row.addEventListener("dblclick", () => hooks.startRename(ws));
  return row;
}
